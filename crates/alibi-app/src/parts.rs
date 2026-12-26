//! The window in parts, so one that moves does not make the others be drawn again. A part is
//! drawn when anything in Alibi changed, or when something inside it moves; until then the
//! window uses the picture it already has. A part inside another gains nothing: it is drawn
//! again whenever the outer one is.

use std::collections::HashMap;
use std::ops::Range;

use gpui_kit::gpui::*;

use crate::app::Alibi;
use crate::theme::px;
use crate::ui::cover;

type Draw = fn(&mut Alibi, usize, &mut Window, &mut Context<Alibi>) -> AnyElement;

struct Part {
    alibi: WeakEntity<Alibi>,
    draw: Draw,
    /// Which one, of parts that are drawn alike.
    nth: usize,
}

impl Render for Part {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let drawn = self.alibi.update(cx, |alibi, cx| {
            cover(alibi.is_covered());
            let drawn = (self.draw)(alibi, self.nth, window, cx);
            // What is open over the window is drawn after this, and is not covered.
            cover(false);
            drawn
        });
        drawn.unwrap_or_else(|_| Empty.into_any_element())
    }
}

fn part(draw: Draw, nth: usize, cx: &mut Context<Alibi>) -> Entity<Part> {
    let alibi = cx.entity();
    cx.new(|cx| {
        cx.observe(&alibi, |_, _, cx| cx.notify()).detach();
        let alibi = alibi.downgrade();
        Part { alibi, draw, nth }
    })
}

fn place() -> StyleRefinement {
    StyleRefinement::default()
}

pub struct Parts {
    title: Entity<Part>,
    side: Entity<Part>,
    trail: Entity<Part>,
    page: Entity<Part>,
    about: Entity<Part>,
    /// The rows of the list of agents that are on the screen.
    rows: HashMap<usize, Entity<Part>>,
}

impl Parts {
    pub fn new(cx: &mut Context<Alibi>) -> Self {
        Self {
            title: part(|a, _, w, cx| a.title_bar(w, cx).into_any_element(), 0, cx),
            side: part(|a, _, _, cx| a.sidebar(cx).into_any_element(), 0, cx),
            trail: part(|a, _, _, cx| a.trail_bar(cx).into_any_element(), 0, cx),
            page: part(|a, _, w, cx| a.page(w, cx), 0, cx),
            about: part(|a, _, w, cx| a.about_agent(w, cx).into_any_element(), 0, cx),
            rows: HashMap::new(),
        }
    }

    pub fn title(&self) -> AnyElement {
        let place = place().flex_none().w_full().h(px(44.));
        self.title.clone().cached(place).into_any_element()
    }

    pub fn side(&self, width: f32) -> AnyElement {
        let place = place().flex_none().h_full().w(px(width));
        self.side.clone().cached(place).into_any_element()
    }

    pub fn trail(&self) -> AnyElement {
        let place = place().flex_none().w_full().h(px(36.));
        self.trail.clone().cached(place).into_any_element()
    }

    /// What the chosen tab shows, when it is not made of parts itself.
    pub fn page(&self) -> AnyElement {
        self.page
            .clone()
            .cached(place().size_full())
            .into_any_element()
    }

    /// The panel about one agent: beside the page and as wide as given, or under it.
    pub fn about(&self, wide: Option<f32>) -> AnyElement {
        let place = match wide {
            Some(width) => place().flex_none().w(px(width)).h_full(),
            None => place().flex_none().w_full().h(relative(0.45)),
        };
        self.about.clone().cached(place).into_any_element()
    }

    pub fn rows(&mut self, range: Range<usize>, cx: &mut Context<Alibi>) -> Vec<AnyElement> {
        // The list asks for one alone only to know how tall they are.
        if range.len() > 1 {
            self.rows.retain(|i, _| range.contains(i));
        }
        let height = px(crate::agents::ROW);
        range
            .map(|i| {
                let row = self.rows.entry(i);
                let row = row.or_insert_with(|| part(Alibi::agent_row, i, cx));
                let place = place().w_full().h(height);
                row.clone().cached(place).into_any_element()
            })
            .collect()
    }
}
