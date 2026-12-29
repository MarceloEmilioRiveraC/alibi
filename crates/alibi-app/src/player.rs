//! Plays what Alibi filmed: the page being used, and beside it each step and how it went. Only
//! the picture on screen is unpacked, so a long recording takes no more memory than a short one.

use std::sync::Arc;
use std::time::Instant;

use alibi_core::*;
use alibi_recorder::Film;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Alibi;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;

pub struct Player {
    pub key: String,
    film: Arc<Film>,
    /// Where it is, in milliseconds, and since when it plays from there.
    at: u64,
    since: Option<Instant>,
    picture: Option<Arc<RenderImage>>,
    shown: Option<usize>,
    unpacking: bool,
}

impl Player {
    pub fn new(key: &str, film: Film, playing: bool) -> Self {
        Self {
            key: key.into(),
            film: film.into(),
            at: 0,
            since: playing.then(Instant::now),
            picture: None,
            shown: None,
            unpacking: false,
        }
    }

    fn length(&self) -> u64 {
        // The last picture stays a moment.
        self.film.frames.last().map_or(0, |(at, _)| at + 600)
    }

    fn now(&self) -> u64 {
        let run = self.since.map_or(0, |s| s.elapsed().as_millis() as u64);
        (self.at + run).min(self.length())
    }

    fn frame(&self) -> usize {
        let now = self.now();
        let after = self.film.frames.partition_point(|(at, _)| *at <= now);
        after.saturating_sub(1)
    }

    /// The step on show: the first whose last picture has not passed.
    fn step(&self) -> usize {
        let frame = self.frame();
        let steps = self.film.steps.iter();
        steps.take_while(|s| s.frame < frame).count()
    }

    fn toggle(&mut self) {
        if self.since.is_some() {
            self.at = self.now();
            self.since = None;
        } else {
            if self.now() >= self.length() {
                self.at = 0;
            }
            self.since = Some(Instant::now());
        }
    }

    /// Stops on the picture that shows how a step ended.
    fn look_at(&mut self, step: usize) {
        let frame = self.film.steps.get(step).map_or(0, |s| s.frame);
        self.at = self.film.frames.get(frame).map_or(0, |(at, _)| *at);
        self.since = None;
    }
}

pub fn unpack(jpeg: &[u8]) -> Option<Arc<RenderImage>> {
    let picture = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).ok()?;
    Some(ready(picture.into_rgba8()))
}

/// Turns a picture into one the window can draw at once.
pub fn ready(mut picture: image::RgbaImage) -> Arc<RenderImage> {
    // The window wants blue first.
    for pixel in picture.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let frames = smallvec::SmallVec::from_elem(image::Frame::new(picture), 1);
    Arc::new(RenderImage::new(frames))
}

impl Alibi {
    /// Keeps the player on the right recording and the right picture.
    fn wind(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.player.as_ref().is_none_or(|p| p.key != key) {
            let Some(film) = self.blobs.get(key).and_then(|b| Film::from_bytes(b)) else {
                return false;
            };
            let old = self
                .player
                .replace(Player::new(key, film, !cx.reduce_motion()));
            if let Some(picture) = old.and_then(|p| p.picture) {
                cx.drop_image(picture, Some(window));
            }
        }
        let Some(player) = &mut self.player else {
            return false;
        };
        if player.since.is_some() {
            if player.now() >= player.length() {
                player.at = player.length();
                player.since = None;
            } else {
                window.request_animation_frame();
            }
        }
        let frame = player.frame();
        if player.shown != Some(frame) && !player.unpacking {
            player.unpacking = true;
            let (film, key) = (player.film.clone(), key.to_string());
            cx.spawn_in(window, async move |this, cx| {
                let work = async move { film.frames.get(frame).and_then(|(_, f)| unpack(f)) };
                let picture = cx.background_executor().spawn(work).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let Some(player) = this.player.as_mut().filter(|p| p.key == key) else {
                        return;
                    };
                    player.unpacking = false;
                    player.shown = Some(frame);
                    if let Some(old) = std::mem::replace(&mut player.picture, picture) {
                        cx.drop_image(old, Some(window));
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        true
    }

    pub fn recording(
        &mut self,
        e: &Evidence,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let detail = format!("{}, {}", checked_by(e), ago(e.created_at, self.now));
        let head = self.heading("play", e.subject.clone(), detail, false, None, &p);
        let ready = e
            .blob
            .as_ref()
            .is_some_and(|key| self.wind(key, window, cx));
        let Some(player) = self.player.as_ref().filter(|_| ready) else {
            let why = match &e.blob {
                Some(_) => "Opening the recording".to_string(),
                None => format!("{}. The recording was deleted to save space.", e.summary),
            };
            return div()
                .child(head)
                .child(div().px(px(20.)).text_color(p.muted).child(why))
                .into_any_element();
        };
        let film = player.film.clone();
        let playing = player.since.is_some();
        let far = player.now() as f32 / player.length().max(1) as f32;
        let step = player.step();
        let long = player.length().max(1) as f32;
        let seconds = |ms: u64| format!("{}:{:02}", ms / 60_000, ms / 1000 % 60);
        let time = format!("{} / {}", seconds(player.now()), seconds(player.length()));

        let screen = div()
            .id("screen")
            .named(if playing { "Pause" } else { "Play" }, &p)
            .relative()
            .w_full()
            .aspect_ratio(16. / 10.)
            .rounded(px(8.))
            .overflow_hidden()
            .border_1()
            .border_color(p.line)
            .bg(p.ground)
            .cursor_pointer()
            .children(
                player
                    .picture
                    .clone()
                    .map(|picture| img(picture).size_full().rounded(px(7.))),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(player) = &mut this.player {
                    player.toggle();
                }
                cx.notify();
            }));
        // One mark where each step ends, so a click on a step and the bar agree.
        let marks = film.steps.iter().filter_map(|s| {
            let (at, _) = film.frames.get(s.frame)?;
            let color = if s.ok == Some(false) { p.bad } else { p.ground };
            let mark = div().absolute().top_0().w(px(2.)).h_full().bg(color);
            Some(mark.left(relative(*at as f32 / long)))
        });
        let bar = div()
            .relative()
            .flex_1()
            .h(px(5.))
            .rounded_full()
            .overflow_hidden()
            .bg(p.select)
            .child(div().h_full().w(relative(far)).bg(p.text))
            .children(marks);
        let controls = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .mt(px(10.))
            .child(
                div()
                    .id("play")
                    .named(if playing { "Pause" } else { "Play" }, &p)
                    .p(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(icon(if playing { "pause" } else { "play" }, 15., p.text))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(player) = &mut this.player {
                            player.toggle();
                        }
                        cx.notify();
                    })),
            )
            .child(bar)
            .child(div().text_size(px(12.)).text_color(p.muted).child(time));
        let steps = film.steps.iter().enumerate().map(|(i, s)| {
            let (name, color) = match s.ok {
                Some(true) => ("seal", p.muted),
                Some(false) => ("failed", p.bad),
                None => ("ring", p.muted.opacity(0.5)),
            };
            div()
                .id(("film-step", i))
                .named(s.label.clone(), &p)
                .aria_selected(i == step)
                .flex()
                .gap(px(10.))
                .px(px(8.))
                .py(px(5.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(i == step, |d| d.bg(p.select))
                .when(i != step, |d| d.hover(|h| h.bg(p.hover)))
                .child(div().pt(px(2.)).child(icon(name, 13., color)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(s.label.clone())
                        .when(!s.why.is_empty(), |d| {
                            d.child(div().text_color(p.bad).child(s.why.clone()))
                        }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(player) = &mut this.player {
                        player.look_at(i);
                    }
                    cx.notify();
                }))
        });
        let errors = film.errors.iter().map(|text| {
            div()
                .flex()
                .gap(px(10.))
                .px(px(8.))
                .py(px(5.))
                .child(div().pt(px(2.)).child(icon("unproven", 13., p.warn)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(format!("The page reported: {text}")),
                )
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(head)
            .child(
                div().flex_1().min_h_0().child(
                    div()
                        .flex()
                        .flex_col()
                        .size_full()
                        .px(px(20.))
                        .pb(px(16.))
                        .child(screen)
                        .child(controls)
                        .child(div().h(px(10.)))
                        .children(steps)
                        .children(errors)
                        .overflow_y_scrollbar(),
                ),
            )
            .into_any_element()
    }
}
