//! A live terminal: the program's screen, its keys, its mouse selection and its clipboard.

use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use alibi_agents::alacritty_terminal::term::TermMode;
use alibi_agents::alacritty_terminal::term::cell::Flags;
use alibi_agents::alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb as TermRgb};
use alibi_agents::keys::{Mods, encode};
use alibi_agents::{Session, Size as Cells};
use gpui_kit::*;

use crate::theme::MONO;

/// Programs paint for a dark terminal, so it stays dark in every theme.
pub const GROUND: u32 = 0x101213;
const TEXT: u32 = 0xe8e6e1;
const MUTED: u32 = 0xa3a7a6;
const SELECTED: u32 = 0x34506e;

struct Run {
    row: usize,
    col: usize,
    cells: usize,
    text: String,
    fg: u32,
    bg: Option<u32>,
    bold: bool,
}

pub struct Terminal {
    session: Rc<Session>,
    pub focus: FocusHandle,
    font_size: f32,
    cell: Pixels,
    size: Cells,
    area: Bounds<Pixels>,
    drag: Option<(usize, usize)>,
    wheel: f32,
    /// Something typed that was not sent yet, and when the last key was pressed.
    draft: bool,
    pressed: Option<Instant>,
}

impl Terminal {
    pub fn new(session: Rc<Session>, size: Cells, font_size: f32, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if this.session.dirty.swap(false, Ordering::AcqRel) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            session,
            focus: cx.focus_handle(),
            font_size,
            cell: px(8.),
            size,
            area: Bounds::default(),
            drag: None,
            wheel: 0.,
            draft: false,
            pressed: None,
        };
        this.set_font_size(font_size, cx);
        this
    }

    pub fn set_font_size(&mut self, font_size: f32, cx: &mut Context<Self>) {
        self.font_size = font_size;
        let text = cx.text_system();
        let id = text.resolve_font(&font(MONO));
        self.cell = text
            .advance(id, px(font_size), 'm')
            .map_or(px(font_size * 0.6), |s| s.width);
        cx.notify();
    }

    fn line(&self) -> Pixels {
        px((self.font_size * 1.36).round())
    }

    fn runs(&self) -> (Vec<Run>, Option<(usize, usize)>) {
        let Ok(term) = self.session.term.lock() else {
            return Default::default();
        };
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let (cursor, selection) = (content.cursor.point, content.selection);
        let mut runs: Vec<Run> = Vec::new();
        for cell in content.display_iter {
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::HIDDEN)
            {
                continue;
            }
            let row = (cell.point.line.0 + offset) as usize;
            let col = cell.point.column.0;
            let (mut fg, mut bg) = (color(cell.fg, TEXT), background(cell.bg));
            if cell.flags.contains(Flags::INVERSE) {
                (fg, bg) = (bg.unwrap_or(GROUND), Some(fg));
            }
            if cell.flags.contains(Flags::DIM) {
                fg = MUTED;
            }
            if selection.is_some_and(|s| s.contains(cell.point)) {
                bg = Some(SELECTED);
            }
            let bold = cell.flags.contains(Flags::BOLD);
            let cells = if cell.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            if cell.c == ' ' && bg.is_none() {
                continue;
            }
            match runs.last_mut() {
                Some(r)
                    if cells == 1
                        && r.cells == r.text.chars().count()
                        && (r.row, r.col + r.cells) == (row, col)
                        && (r.fg, r.bg, r.bold) == (fg, bg, bold) =>
                {
                    r.text.push(cell.c);
                    r.cells += 1;
                }
                _ => runs.push(Run {
                    row,
                    col,
                    cells,
                    text: cell.c.into(),
                    fg,
                    bg,
                    bold,
                }),
            }
        }
        let visible = term.mode().contains(TermMode::SHOW_CURSOR);
        let cursor = visible.then_some(((cursor.line.0 + offset) as usize, cursor.column.0));
        (runs, cursor)
    }

    fn copy_selection(&self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.session.selection_text().filter(|t| !t.is_empty()) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.session.clear_selection();
        true
    }

    /// Whether the user is not in the middle of writing in it.
    pub fn is_free(&self) -> bool {
        let quiet = |at: Instant| at.elapsed() > Duration::from_secs(8);
        !self.draft && self.pressed.is_none_or(quiet)
    }

    fn touched(&mut self, draft: bool) {
        self.draft = draft;
        self.pressed = Some(Instant::now());
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        self.touched(true);
        match item.text().filter(|t| !t.is_empty()) {
            Some(text) => self.session.paste(&text),
            // Claude Code reads a copied picture itself when it gets Alt+V.
            None => self.session.write(b"\x1bv"),
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let m = stroke.modifiers;
        if m.control && !m.alt {
            let copied = stroke.key == "c" && self.copy_selection(cx);
            if stroke.key == "v" {
                self.paste_clipboard(cx);
            }
            if copied || stroke.key == "v" || (stroke.key == "c" && m.shift) {
                cx.stop_propagation();
                return;
            }
        }
        let mods = Mods {
            ctrl: m.control,
            alt: m.alt,
            shift: m.shift,
        };
        if let Some(bytes) = encode(&stroke.key, mods, self.session.mode()) {
            self.session.clear_selection();
            self.session.write(&bytes);
            // Enter sends what was written, and Ctrl C throws it away.
            let gone =
                stroke.key == "enter" && !m.shift && !m.alt || stroke.key == "c" && m.control;
            self.touched(self.draft && !gone);
            cx.stop_propagation();
        }
    }

    fn fit(&mut self, area: Bounds<Pixels>) {
        self.area = area;
        let size = Cells {
            cols: ((area.size.width / self.cell) as usize).max(20),
            rows: ((area.size.height / self.line()) as usize).max(5),
        };
        if size != self.size {
            self.size = size;
            self.session.resize(size);
        }
    }

    fn cell_at(&self, at: Point<Pixels>) -> (usize, usize) {
        let from = |a: Pixels, b: Pixels, unit: Pixels| ((a - b) / unit).max(0.) as usize;
        (
            from(at.x, self.area.left(), self.cell),
            from(at.y, self.area.top(), self.line()),
        )
    }
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Terminal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (runs, cursor) = self.runs();
        let (cell, line, text) = (self.cell, self.line(), px(self.font_size));
        let (focus, entity) = (self.focus.clone(), cx.entity());
        let measure = entity.clone();
        div()
            .id("terminal")
            .key_context("Terminal")
            .size_full()
            .p(px(14.))
            .bg(rgb(GROUND))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    this.session.clear_selection();
                    this.drag = Some(this.cell_at(e.position));
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, _| {
                if let (Some(from), Some(MouseButton::Left)) = (this.drag, e.pressed_button) {
                    let to = this.cell_at(e.position);
                    if to != from {
                        this.session.select(from, to);
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag = None),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    if !this.copy_selection(cx) {
                        this.paste_clipboard(cx);
                    }
                }),
            )
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, _| {
                let line = this.line();
                this.wheel += e.delta.pixel_delta(line).y / line;
                let lines = this.wheel.trunc();
                this.wheel -= lines;
                if lines != 0. {
                    this.session.scroll(lines as i32);
                }
            }))
            .child(
                canvas(
                    move |area, _, cx| measure.update(cx, |this, _| this.fit(area)),
                    move |area, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(area, entity), cx);
                        let solid = focus.is_focused(window);
                        paint(&runs, cursor, area, (cell, line, text, solid), window, cx);
                    },
                )
                .size_full(),
            )
    }
}

fn paint(
    runs: &[Run],
    cursor: Option<(usize, usize)>,
    area: Bounds<Pixels>,
    (cell, line, text, solid): (Pixels, Pixels, Pixels, bool),
    window: &mut Window,
    cx: &mut App,
) {
    let at = |row: usize, col: usize| {
        point(
            area.origin.x + cell * col as f32,
            area.origin.y + line * row as f32,
        )
    };
    for run in runs {
        let origin = at(run.row, run.col);
        if let Some(bg) = run.bg {
            window.paint_quad(fill(
                Bounds::new(origin, size(cell * run.cells as f32, line)),
                rgb(bg),
            ));
        }
        let mut face = font(MONO);
        if run.bold {
            face.weight = FontWeight::BOLD;
        }
        let style = TextRun {
            len: run.text.len(),
            font: face,
            color: rgb(run.fg).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let width = (run.cells == run.text.chars().count()).then_some(cell);
        let shaped =
            window
                .text_system()
                .shape_line(run.text.clone().into(), text, &[style], width);
        let _ = shaped.paint(origin, line, TextAlign::Left, None, window, cx);
    }
    if let Some((row, col)) = cursor {
        let color: Hsla = rgb(TEXT).into();
        let color = if solid { color } else { color.opacity(0.35) };
        window.paint_quad(fill(Bounds::new(at(row, col), size(px(2.), line)), color));
    }
}

/// Typed text: letters, accents, dead keys and AltGr symbols, already resolved by Windows.
impl EntityInputHandler for Terminal {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        self.session.clear_selection();
        self.session.write(text.as_bytes());
        self.touched(true);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        area: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(area)
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

fn background(c: Color) -> Option<u32> {
    match c {
        Color::Named(NamedColor::Background) => None,
        other => Some(color(other, GROUND)),
    }
}

fn color(c: Color, default: u32) -> u32 {
    const BASE: [u32; 16] = [
        0x2a2e30, 0xf47c64, 0x63c2a0, 0xf2b34c, 0x86aee3, 0xc792d6, 0x67bfc9, 0xd6d4cf, 0x7d8584,
        0xff927c, 0x84dcbb, 0xffcb74, 0xa6c8f7, 0xdeb0ea, 0x8ad9e2, 0xffffff,
    ];
    match c {
        Color::Spec(TermRgb { r, g, b }) => (r as u32) << 16 | (g as u32) << 8 | b as u32,
        Color::Named(n) if (n as usize) < 16 => BASE[n as usize],
        Color::Named(_) => default,
        Color::Indexed(i) if i < 16 => BASE[i as usize],
        Color::Indexed(i) if i >= 232 => (8 + 10 * (i as u32 - 232)) * 0x010101,
        Color::Indexed(i) => {
            let i = i as u32 - 16;
            let level = |v: u32| if v == 0 { 0 } else { 55 + 40 * v };
            level(i / 36) << 16 | level(i / 6 % 6) << 8 | level(i % 6)
        }
    }
}
