//! A page of the web inside Alibi. The browser is the Edge or Chrome of this computer, hidden and
//! with a profile of its own, and here is what it shows.

use std::ops::Range;
use std::sync::Arc;

use alibi_evidence::browser::{ALT, Browser, CTRL, Do, SHIFT, Seen, address, key};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Alibi, View};
use crate::theme::{palette, px};
use crate::ui::*;

pub struct Web {
    /// `None` when it is gone, and then `problem` says why.
    browser: Option<Browser>,
    profile: std::path::PathBuf,
    pub focus: FocusHandle,
    place: Entity<InputState>,
    url: String,
    title: String,
    picture: Option<Arc<RenderImage>>,
    /// The newest picture that nobody unpacked yet.
    next: Option<Vec<u8>>,
    unpacking: bool,
    area: Bounds<Pixels>,
    size: (u32, u32),
    shown: bool,
    held: bool,
    /// What the page asks, and whether there is a choice.
    asks: Option<(String, bool)>,
    problem: Option<String>,
    _heard: Subscription,
}

fn keys(m: &Modifiers) -> u8 {
    [(m.alt, ALT), (m.control, CTRL), (m.shift, SHIFT)]
        .into_iter()
        .filter_map(|(on, key)| on.then_some(key))
        .sum()
}

impl Web {
    fn new(profile: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let place = cx.new(|cx| InputState::new(window, cx).placeholder("localhost:3000"));
        let heard = cx.subscribe_in(&place, window, |this, place, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let to = place.read(cx).value().to_string();
                this.go(&to, window, cx);
            }
        });
        // Faster than the rest of the window, or what moves in a page would jump.
        cx.spawn_in(window, async move |this, cx| {
            let mut wait = 16;
            loop {
                let nap = std::time::Duration::from_millis(wait);
                cx.background_executor().timer(nap).await;
                let alive = this.update_in(cx, |this, window, cx| {
                    this.hear(window, cx);
                    wait = if this.shown { 16 } else { 250 };
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            browser: None,
            profile,
            focus: cx.focus_handle(),
            place,
            url: String::new(),
            title: String::new(),
            picture: None,
            next: None,
            unpacking: false,
            area: Bounds::default(),
            size: (0, 0),
            shown: true,
            held: false,
            asks: None,
            problem: None,
            _heard: heard,
        }
    }

    pub fn go(&mut self, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Some(url) = address(to) else {
            self.problem = Some("That is not the address of a page.".into());
            return;
        };
        self.problem = None;
        if self.browser.is_none() {
            let scale = f64::from(window.scale_factor());
            self.browser = Some(Browser::start(self.profile.clone(), scale));
            self.size = (0, 0);
        }
        self.order(Do::Go(url.clone()));
        self.url = url;
        self.focus.focus(window, cx);
        self.write_place(window, cx);
    }

    fn write_place(&self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url.clone();
        // Not over what somebody is writing.
        if !self.place.focus_handle(cx).is_focused(window) {
            self.place
                .update(cx, |place, cx| place.set_value(url, window, cx));
        }
    }

    fn order(&self, what: Do) {
        if let Some(browser) = &self.browser {
            browser.order(what);
        }
    }

    /// Nobody looks at it, so it does not work.
    fn show(&mut self, shown: bool) {
        if std::mem::replace(&mut self.shown, shown) != shown {
            self.order(Do::Shown(shown));
        }
    }

    /// Takes in what the browser says.
    fn hear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = &self.browser else {
            return;
        };
        let news: Vec<Seen> = browser.seen().try_iter().collect();
        for seen in news {
            match seen {
                Seen::Frame(frame) => self.next = Some(frame),
                Seen::At { url, title } => {
                    if url != "about:blank" && !url.is_empty() {
                        (self.url, self.title) = (url, title);
                        self.write_place(window, cx);
                        cx.notify();
                    }
                }
                Seen::Copied(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                Seen::Asks { text, choice } => {
                    self.asks = Some((text, choice));
                    cx.notify();
                }
                Seen::Ended(why) => {
                    (self.browser, self.asks, self.next) = (None, None, None);
                    self.problem = Some(why);
                    cx.notify();
                }
            }
        }
        if self.unpacking {
            return;
        }
        if let Some(frame) = self.next.take() {
            self.unpacking = true;
            cx.spawn_in(window, async move |this, cx| {
                let work = async move { crate::player::unpack(&frame) };
                let picture = cx.background_executor().spawn(work).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.unpacking = false;
                    if picture.is_some()
                        && let Some(old) = std::mem::replace(&mut this.picture, picture)
                    {
                        cx.drop_image(old, Some(window));
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn fit(&mut self, area: Bounds<Pixels>) {
        self.area = area;
        let size = (
            f32::from(area.size.width) as u32,
            f32::from(area.size.height) as u32,
        );
        if size != self.size && size.0 > 0 && size.1 > 0 && self.browser.is_some() {
            self.size = size;
            self.order(Do::Size(size.0, size.1));
        }
    }

    fn at(&self, at: Point<Pixels>) -> (f64, f64) {
        let from = |a: Pixels, b: Pixels| f64::from(f32::from(a - b));
        (from(at.x, self.area.left()), from(at.y, self.area.top()))
    }

    fn press(
        &self,
        at: Point<Pixels>,
        button: MouseButton,
        down: bool,
        times: usize,
        m: &Modifiers,
    ) {
        self.order(Do::Press {
            at: self.at(at),
            button: if button == MouseButton::Right {
                "right"
            } else {
                "left"
            },
            down,
            times,
            keys: keys(m),
        });
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let m = &stroke.modifiers;
        let mut done = true;
        match (&*stroke.key, m.control && !m.alt) {
            ("c", true) => self.order(Do::Copy { cut: false }),
            ("x", true) => self.order(Do::Copy { cut: true }),
            ("v", true) => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.order(Do::Text(text));
                }
            }
            ("a", true) => self.order(Do::All),
            ("r", true) | ("f5", false) => self.order(Do::Reload),
            ("left", false) if m.alt => self.order(Do::Back),
            ("right", false) if m.alt => self.order(Do::Forward),
            (name, _) => match key(name) {
                Some(key) => self.order(Do::Key(key, keys(m))),
                None => done = false,
            },
        }
        if done {
            cx.stop_propagation();
        }
    }

    fn answer(&mut self, yes: bool, cx: &mut Context<Self>) {
        self.asks = None;
        self.order(Do::Reply(yes));
        cx.notify();
    }

    fn bar(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let way =
            |id: &'static str, picture: &str, name: &str, what: Do, cx: &mut Context<Self>| {
                icon_button(id, picture, name, &p)
                    .on_click(cx.listener(move |this, _, _, _| this.order(what.clone())))
            };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(p.line)
            .child(way("page-back", "left", "The page before", Do::Back, cx))
            .child(way(
                "page-forward",
                "right",
                "The page after",
                Do::Forward,
                cx,
            ))
            .child(way("page-again", "again", "Load it again", Do::Reload, cx))
            .child(div().flex_1().min_w_0().child(Input::new(&self.place)))
            .child(
                icon_button("page-out", "open", "Open it in your own browser", &p).on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(url) = address(&this.url) {
                            cx.open_url(&url);
                        }
                    }),
                ),
            )
    }
}

impl Focusable for Web {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Web {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let (focus, entity) = (self.focus.clone(), cx.entity());
        let measure = entity.clone();
        let picture = self.picture.clone().filter(|_| self.browser.is_some());
        let blank = picture.is_none();
        let page = div()
            .id("web")
            .named(format!("Page {}", self.title), &p)
            .key_context("Terminal")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    this.held = true;
                    this.press(e.position, e.button, true, e.click_count, &e.modifiers);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, _, _| {
                    this.press(e.position, e.button, true, 1, &e.modifiers);
                    this.press(e.position, e.button, false, 1, &e.modifiers);
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, _| {
                let held = this.held && e.pressed_button == Some(MouseButton::Left);
                this.order(Do::Move {
                    at: this.at(e.position),
                    held,
                });
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, _, _| {
                    this.held = false;
                    this.press(e.position, e.button, false, e.click_count, &e.modifiers);
                }),
            )
            // Let go outside, it is let go too.
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, _, _| {
                    if std::mem::take(&mut this.held) {
                        this.press(e.position, e.button, false, 1, &e.modifiers);
                    }
                }),
            )
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, _| {
                let by = e.delta.pixel_delta(px(40.));
                this.order(Do::Wheel {
                    at: this.at(e.position),
                    by: (-f64::from(f32::from(by.x)), -f64::from(f32::from(by.y))),
                    keys: keys(&e.modifiers),
                });
            }))
            .children(picture.map(|picture| {
                img(ImageSource::Render(picture))
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Fill)
            }))
            .child(
                canvas(
                    move |area, _, cx| measure.update(cx, |this, _| this.fit(area)),
                    move |area, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(area, entity), cx);
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
            .when(blank, |d| {
                let text = match (&self.problem, self.browser.is_some()) {
                    (Some(why), _) => why.clone(),
                    (_, true) => "Opening the page".into(),
                    _ => "Write the address of a page above.".into(),
                };
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .text_color(p.muted)
                        .child(text)
                        .child(div().text_size(px(12.)).child(
                            "It has a profile of its own: your sessions and passwords are not in it.",
                        )),
                )
            });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.bar(cx))
            .children(
                self.problem
                    .clone()
                    .filter(|_| !blank)
                    .map(|why| div().px(px(16.)).py(px(8.)).text_color(p.warn).child(why)),
            )
            .children(self.asks.clone().map(|(text, choice)| {
                let yes = button("page-yes", "seal", "OK", "", true, &p)
                    .on_click(cx.listener(|this, _, _, cx| this.answer(true, cx)));
                let no = button("page-no", "close", "Cancel", "", false, &p)
                    .on_click(cx.listener(|this, _, _, cx| this.answer(false, cx)));
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(p.line)
                    .child(icon("question", 14., p.warn))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(format!("The page says: {}", alibi_agents::visible(&text))),
                    )
                    .child(yes)
                    .children(choice.then_some(no))
            }))
            .child(page)
    }
}

/// Letters, accents and dead keys, already resolved by Windows.
impl EntityInputHandler for Web {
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
        self.order(Do::Text(text.into()));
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

impl Alibi {
    /// Opens the browser, at a page if there is one to go to.
    pub fn browse(&mut self, to: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let profile = self.data.join("browser");
        let web = self
            .web
            .get_or_insert_with(|| cx.new(|cx| Web::new(profile, window, cx)))
            .clone();
        self.show(View::Browser, cx);
        match to {
            Some(to) => web.update(cx, |web, cx| web.go(to, window, cx)),
            None => web
                .read(cx)
                .place
                .clone()
                .update(cx, |p, cx| p.focus(window, cx)),
        }
    }

    pub fn stop_browsing(&mut self, cx: &mut Context<Self>) {
        self.web = None;
        if self.view == View::Browser {
            self.show(View::Work, cx);
        }
        cx.notify();
    }

    /// Every turn of the window: a page that nobody sees rests.
    pub fn rest_web(&mut self, cx: &mut Context<Self>) {
        // The way back can lead to a page that was closed.
        if self.web.is_none() && self.view == View::Browser {
            self.show(View::Work, cx);
        }
        let shown = self.view == View::Browser;
        if let Some(web) = self.web.as_ref().filter(|w| w.read(cx).shown != shown) {
            web.update(cx, |web, _| web.show(shown));
        }
    }

    /// Where the keyboard goes when the page is on show.
    pub fn web_focus(&self, cx: &App) -> Option<FocusHandle> {
        let web = self.web.as_ref()?.read(cx);
        Some(match web.browser.is_some() {
            true => web.focus.clone(),
            false => web.place.focus_handle(cx),
        })
    }

    /// Forgets what it is signed in to, and closes it.
    pub fn forget_web(&mut self, cx: &mut Context<Self>) {
        self.stop_browsing(cx);
        let profile = self.data.join("browser");
        std::thread::spawn(move || {
            // It needs a moment to let go of its files.
            for _ in 0..60 {
                if std::fs::remove_dir_all(&profile).is_ok() || !profile.exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        });
    }
}
