//! How things move. Every motion answers something that happened: a press, a choice, a verdict,
//! a step an agent took. At rest nothing moves, so an idle window costs nothing.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use alibi_core::Millis;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::px;
use crate::ui::icon;

/// A key under a finger: quick, with a small bounce when let go.
const KEY: SpringConfig = SpringConfig::new(900., 30., 1.);
/// A highlight that travels to what was picked.
const GLIDE: SpringConfig = SpringConfig::new(420., 31., 1.);

/// Windows can be told to show no animations, and so can Alibi.
pub fn allow(wanted: bool, cx: &mut App) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut on = windows::core::BOOL(1);
    // SAFETY: the call writes one BOOL into the variable it is given.
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    cx.set_reduce_motion(!wanted || (asked.is_ok() && !on.as_bool()));
}

/// Goes a little too far and comes back.
fn overshoot(t: f32) -> f32 {
    let t = t - 1.;
    1. + 2.9 * t * t * t + 1.9 * t * t
}

/// Waits for its turn in a list, then runs.
fn staggered(index: usize, ms: u64, easing: fn(f32) -> f32) -> Animation {
    let wait = 34 * index.min(8) as u64;
    let total = (wait + ms) as f32;
    let start = wait as f32 / total;
    Animation::new(Duration::from_millis(wait + ms))
        .with_easing(move |t| easing(((t - start) / (1. - start)).clamp(0., 1.)))
}

fn settle(t: f32) -> f32 {
    1. - (1. - t).powi(4)
}

/// New content comes from where the eye was going. A new `id` plays it again.
pub fn arrive<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    index: usize,
    from: Point<Pixels>,
) -> AnimationElement<E> {
    element.with_animation(id, staggered(index, 260, settle), move |e, t| {
        e.opacity((1.6 * t).min(1.))
            .left(from.x * (1. - t))
            .top(from.y * (1. - t))
    })
}

/// A verdict lands like a stamp. It lands again when it changes.
pub fn land(icon: Svg, id: impl Into<ElementId>, index: usize) -> AnimationElement<Svg> {
    icon.with_animation(id, staggered(index, 420, overshoot), |icon, t| {
        let size = 0.3 + 0.7 * t;
        icon.with_transformation(
            Transformation::scale(size_of(size))
                .with_rotation(radians(-0.5 * (1. - t)))
                .with_alpha(t.clamp(0., 1.)),
        )
    })
}

fn size_of(scale: f32) -> Size<f32> {
    size(scale, scale)
}

/// Asks for attention three times and then waits quietly.
pub fn knock(icon: Svg, id: impl Into<ElementId>) -> AnimationElement<Svg> {
    let beat = Animation::new(Duration::from_millis(1300)).with_easing(heartbeat);
    icon.with_animations(id, vec![beat.clone(), beat.clone(), beat], |icon, _, t| {
        icon.with_transformation(Transformation::scale(size_of(1. + 0.32 * t)))
    })
}

/// Paints many small shapes as one: the window gives them one place among the rest instead of
/// looking for one for each. Out of sight, nothing is painted.
pub fn together(area: Bounds<Pixels>, window: &mut Window, paint: impl FnOnce(&mut Window)) {
    if window.content_mask().bounds.intersects(&area) {
        window.paint_layer(paint);
    }
}

/// How long the dot of an agent shows that it took a step.
pub const FRESH: Millis = 1_000;

/// The dot of a working agent. It gives off a ring while its last step is `fresh`. The graphics
/// card moves the ring, so the window is not drawn again for it, however many agents work.
pub fn pulse(fresh: bool, rest: Hsla, color: Hsla) -> impl IntoElement {
    let ring = TimedTransformation::new(Duration::from_millis(700))
        .from(Transformation::scale(size_of(0.44)).with_alpha(0.9))
        .to(Transformation::default().with_alpha(0.))
        .with_scale_easing(Easing::EaseOutQuint)
        .with_max_fps(20.);
    div()
        .size(px(14.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .when(fresh, |d| {
            let ring = icon("pulse", 16., color).with_timed_transformation(ring);
            d.child(ring.absolute().top(px(-1.)).left(px(-1.)))
        })
        .child(div().size(px(7.)).rounded_full().bg(rest))
}

/// Where the rows of each list were drawn last, so a highlight can travel between them.
#[derive(Clone, Default)]
pub struct Places(Rc<RefCell<HashMap<&'static str, Rows>>>);

type Rows = Vec<Bounds<Pixels>>;

/// The place something left, while what is under it moves up.
pub fn close_gap(id: impl Into<ElementId>, height: Pixels) -> impl IntoElement {
    let close = Animation::new(Duration::from_millis(320)).with_easing(settle);
    div()
        .flex_none()
        .with_animation(id, close, move |d, t| d.h(height * (1. - t)))
}

impl Places {
    /// How tall a row of a list was drawn. The first place is the highlight's.
    pub fn height(&self, name: &str, row: usize) -> Option<Pixels> {
        Some(self.0.borrow().get(name)?.get(row + 1)?.size.height)
    }

    /// Puts a highlight behind the children of `list` that glides to the one that is `on`.
    /// `look` draws it, in the bounds of that child.
    pub fn glide(
        &self,
        name: &'static str,
        list: Div,
        on: Option<usize>,
        look: impl Fn(Div, Bounds<Pixels>) -> Div,
        rows: impl IntoIterator<Item = AnyElement>,
    ) -> Div {
        let known = self.0.borrow();
        let known = known.get(name).map_or(&[][..], |rows| &rows[..]);
        let slab = on.and_then(|on| known.get(on + 1)).zip(known.first());
        let slab = slab.map(|(row, first)| {
            let at = Bounds::new(row.origin - first.origin, row.size);
            let glide = |to: Pixels| SpringAnimation::new(GLIDE).with_epsilon(0.2).to(to);
            look(div().absolute(), at)
                .with_spring("x", glide(at.left()), |d, x| d.left(x))
                .with_spring("y", glide(at.top()), |d, y| d.map_element(|d| d.top(y)))
                .into_any_element()
        });
        let places = self.0.clone();
        // The first child holds the highlight, and is what the rows are measured from.
        list.relative()
            .child(div().absolute().top_0().left_0().children(slab))
            .children(rows)
            .on_children_prepainted(move |drawn, window, _| {
                let mut places = places.borrow_mut();
                let known = places.entry(name).or_default();
                if *known != drawn {
                    *known = drawn;
                    window.on_next_frame(|window, _| window.refresh());
                }
            })
    }
}

/// The button a keyboard shortcut stands for, while it goes down.
#[derive(Default)]
pub struct Tapped(Option<ElementId>);

impl Global for Tapped {}

/// Shows the press of a button that was used from the keyboard.
pub fn tap(id: &'static str, cx: &mut App) {
    cx.set_global(Tapped(Some(id.into())));
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(90))
            .await;
        cx.update(|cx| {
            cx.set_global(Tapped(None));
            cx.refresh_windows();
        });
    })
    .detach();
}

/// A key with an edge: it sinks when pressed and springs back.
#[derive(IntoElement)]
pub struct Key {
    id: ElementId,
    face: Stateful<Div>,
    edge: Hsla,
}

impl Key {
    pub fn new(id: impl Into<ElementId>, edge: Hsla) -> Self {
        let id = id.into();
        Self {
            face: div().id(id.clone()),
            id,
            edge,
        }
    }
}

impl Styled for Key {
    fn style(&mut self) -> &mut StyleRefinement {
        self.face.style()
    }
}

impl InteractiveElement for Key {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.face.interactivity()
    }
}

impl StatefulInteractiveElement for Key {}

impl ParentElement for Key {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.face.extend(elements);
    }
}

impl RenderOnce for Key {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let name = |part: &'static str| ElementId::from((self.id.clone(), part));
        let held = window.use_keyed_state(name("held"), cx, |_, _| false);
        let tapped = cx
            .try_global::<Tapped>()
            .is_some_and(|t| t.0.as_ref() == Some(&self.id));
        let down = *held.read(cx) || tapped;
        let (press, let_go, leave) = (held.clone(), held.clone(), held);
        let edge = self.edge;
        let face = self
            .face
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                press.update(cx, |held, cx| {
                    *held = true;
                    cx.notify();
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                let_go.update(cx, |held, cx| {
                    *held = false;
                    cx.notify();
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                leave.update(cx, |held, cx| {
                    if *held {
                        *held = false;
                        cx.notify();
                    }
                });
            });
        crate::ui::in_sight(face).with_spring(
            name("press"),
            SpringAnimation::new(KEY).with_epsilon(0.02).to(down),
            move |mut face, phase| {
                let up = (2. * (1. - phase.0)).clamp(0., 3.);
                let pressed = StyleRefinement::default()
                    .top(px(2. * phase.0))
                    .shadow(vec![BoxShadow::new(px(0.), px(up), edge)]);
                face.interactivity().base_style.refine(&pressed);
                face
            },
        )
    }
}

/// What was just accepted, stamped over the page while the next one comes in: it falls, hits,
/// stays a moment and fades.
pub fn stamp(id: u64, color: Hsla, ground: Hsla) -> impl IntoElement {
    let run = Animation::new(Duration::from_millis(900));
    let middle = || {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
    };
    middle().with_animation(("stamp", id), run, move |page, t| {
        let fall = overshoot((t / 0.34).min(1.));
        let hit = settle(((t - 0.2) / 0.5).clamp(0., 1.));
        let gone = ((t - 0.68) / 0.32).clamp(0., 1.);
        let ring = div()
            .size(px(110. + 90. * hit))
            .rounded_full()
            .border_2()
            .border_color(color.opacity(if hit > 0. { 0.6 * (1. - hit) } else { 0. }));
        let disc = div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(116.))
            .rounded_full()
            .bg(ground)
            .child(
                crate::ui::icon("proven", 84., color).with_transformation(
                    Transformation::scale(size_of(2.3 - 1.3 * fall))
                        .with_rotation(radians(-0.35 * (1. - fall))),
                ),
            );
        page.opacity((1. - gone) * (t / 0.12).min(1.))
            .child(middle().child(ring))
            .child(disc)
    })
}

/// How tall a bar stands while the strip draws itself from left to right.
pub fn rise(t: f32, x: f32) -> f32 {
    overshoot((t * 2.2 - x * 1.2).clamp(0., 1.))
}

pub fn draw_strip() -> Animation {
    Animation::new(Duration::from_millis(620))
}

/// A sheet drops into place.
pub fn drop_in<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
) -> AnimationElement<E> {
    let fall = Animation::new(Duration::from_millis(280)).with_easing(overshoot);
    element.with_animation(id, fall, |e, t| {
        e.opacity(t.clamp(0., 1.)).top(px(-26. * (1. - t)))
    })
}

/// The knob of a switch, thrown from one side to the other.
pub fn throw(knob: Div, id: impl Into<ElementId>, on: bool, way: Pixels) -> impl IntoElement {
    let spring = SpringAnimation::new(KEY).with_epsilon(0.01).to(on);
    knob.with_spring(id, spring, move |knob, phase| knob.ml(way * phase.0))
}
