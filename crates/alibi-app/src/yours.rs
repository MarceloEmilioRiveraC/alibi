//! "Make it yours": how the window looks, how big it is and what is behind it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::Alibi;
use crate::motion::allow;
use crate::overlay::Overlay;
use crate::settings::Behind;
use crate::theme::px;
use crate::theme::*;
use crate::ui::*;
use crate::weave::sample;

const SIZES: [(&str, f32); 4] = [
    ("90 %", 0.9),
    ("100 %", 1.),
    ("115 %", 1.15),
    ("130 %", 1.3),
];
const ROOMS: [(&str, f32); 3] = [("Tight", 0.6), ("Normal", 1.), ("Wide", 1.5)];

/// A picture for the back of the window: small and soft, so words on it stay easy to read.
fn soften(path: &Path) -> Result<Arc<RenderImage>, String> {
    let picture = image::open(path).map_err(|e| e.to_string())?;
    let picture = picture.thumbnail(900, 900).into_rgba8();
    let picture = image::imageops::fast_blur(&picture, 4.);
    Ok(crate::player::ready(picture))
}

impl Alibi {
    pub fn open_yours(&mut self, cx: &mut Context<Self>) {
        self.overlay = Some(Overlay::Yours);
        cx.notify();
    }

    /// Puts what the user chose behind the window. High contrast is always solid.
    pub fn set_behind(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let behind = self.settings.behind;
        window.set_background_appearance(match behind {
            Behind::Wallpaper => WindowBackgroundAppearance::MicaBackdrop,
            _ => WindowBackgroundAppearance::Opaque,
        });
        let path = self.settings.picture.clone();
        let path = path.filter(|_| behind == Behind::Picture);
        if path.is_none() {
            if let Some((_, old)) = self.backdrop.take() {
                cx.drop_image(old, Some(window));
            }
            return cx.notify();
        }
        let Some(path) = path.filter(|p| self.backdrop.as_ref().is_none_or(|(at, _)| at != p))
        else {
            return cx.notify();
        };
        cx.spawn_in(window, async move |this, cx| {
            let from = path.clone();
            let work = cx.background_executor().spawn(async move { soften(&from) });
            let picture = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match picture {
                    Ok(picture) => {
                        if let Some((_, old)) = this.backdrop.replace((path, picture)) {
                            cx.drop_image(old, Some(window));
                        }
                    }
                    Err(why) => {
                        this.settings.behind = Behind::Solid;
                        this.problem = Some(format!("Could not open {}: {why}", path.display()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// How much of the side and of the page covers what is behind them.
    pub fn veils(&self, p: &Palette) -> (f32, f32) {
        let clear = match self.settings.behind {
            Behind::Solid => false,
            Behind::Wallpaper => true,
            Behind::Picture => self.backdrop.is_some(),
        };
        if clear { veils(p) } else { (1., 1.) }
    }

    pub fn draw_backdrop(&self) -> Option<AnyElement> {
        let (_, picture) = self.backdrop.as_ref()?;
        let picture = img(picture.clone()).size_full();
        let picture = picture.object_fit(ObjectFit::Cover);
        Some(div().absolute().inset_0().child(picture).into_any_element())
    }

    /// Asks for one file or folder and hands it over.
    pub fn pick(
        &self,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let options = PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some("Choose".into()),
        };
        let paths = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                then(this, path, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn resize(&mut self, size: f32, room: f32, cx: &mut Context<Self>) {
        resize(size, room);
        self.change(|s| (s.size, s.room) = (size, room), cx);
        apply(palette(cx).name, &self.settings.colours, cx);
    }

    /// Reads the looks of the user again, after they may have edited one.
    pub fn look_at_looks(&mut self, cx: &mut Context<Self>) {
        let own = !is_built_in(palette(cx).name);
        let problem = find_looks(&self.data);
        if own || problem.is_some() {
            apply(&self.settings.theme, &self.settings.colours, cx);
        }
        if problem.is_some() {
            self.problem = problem;
        }
    }

    fn bring_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick(false, window, cx, |this, path, _, cx| {
            let brought = Look::read(&path).and_then(|look| {
                match names().any(|n| n.eq_ignore_ascii_case(look.name.trim())) {
                    true => Err(format!(
                        "There is already a look called {}. Change the name in the file.",
                        look.name.trim()
                    )),
                    false => keep_look(&this.data, &look).map(|_| look.name),
                }
            });
            match brought {
                Ok(name) => {
                    this.look_at_looks(cx);
                    this.set_theme(name.trim(), cx);
                }
                Err(why) => this.problem = Some(why),
            }
        });
    }

    fn edit_look(&mut self, cx: &mut Context<Self>) {
        let name = palette(cx).name;
        let own = name;
        let path = match is_built_in(name) {
            true => copy_look(&self.data, name),
            false => look_file(&self.data, own).ok_or("Its file is gone".to_string()),
        };
        match path {
            Ok(path) => {
                if let Ok(look) = Look::read(&path) {
                    self.look_at_looks(cx);
                    self.set_theme(&look.name, cx);
                }
                cx.reveal_path(&path);
            }
            Err(why) => self.problem = Some(why),
        }
        cx.notify();
    }

    pub fn draw_yours(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let s = &self.settings;
        let part = |title: &str, choices: Vec<AnyElement>| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_color(p.muted).child(title.to_string()))
                .child(div().flex().flex_wrap().gap(px(7.)).children(choices))
        };
        let looks = names().map(|name| {
            let look = Palette::named(name, &s.colours);
            let on = look.name == p.name;
            div()
                .id(name)
                .named(name, &p)
                .aria_selected(on)
                .flex()
                .flex_col()
                .gap(px(6.))
                .cursor_pointer()
                .child(
                    div()
                        .p(px(2.))
                        .rounded(px(11.))
                        .border_2()
                        .border_color(if on { p.text } else { p.text.opacity(0.) })
                        .when(!on, |d| d.hover(|s| s.border_color(p.muted)))
                        .child(
                            div()
                                .p(px(8.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(look.line)
                                .bg(look.side)
                                .child(
                                    div()
                                        .p(px(8.))
                                        .rounded(px(5.))
                                        .bg(look.ground)
                                        .child(sample(&look)),
                                ),
                        ),
                )
                .child(div().px(px(3.)).text_size(px(12.)).truncate().child(name))
                .on_click(cx.listener(move |this, _, _, cx| this.set_theme(name, cx)))
        });
        let looks: Vec<_> = looks.collect();

        let behind = [
            ("Solid", Behind::Solid),
            ("Your wallpaper", Behind::Wallpaper),
            ("A picture", Behind::Picture),
        ];
        let behind = behind.map(|(label, to)| {
            Self::chip(label, label, s.behind == to, &p)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if to != Behind::Picture {
                        this.change(|s| s.behind = to, cx);
                        return this.set_behind(window, cx);
                    }
                    this.pick(false, window, cx, move |this, path, window, cx| {
                        let picture = Some(path);
                        this.change(|s| (s.behind, s.picture) = (to, picture), cx);
                        this.set_behind(window, cx);
                    });
                }))
                .into_any_element()
        });
        let rooms = ROOMS.map(|(label, room)| {
            Self::chip(label, label, s.room == room, &p)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.resize(this.settings.size, room, cx);
                }))
                .into_any_element()
        });
        let sizes = SIZES.map(|(label, size)| {
            Self::chip(label, label, s.size == size, &p)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.resize(size, this.settings.room, cx);
                }))
                .into_any_element()
        });
        let states = colour_names().map(|name| {
            let look = Palette::named(p.name, name);
            let dots = [look.good, look.warn, look.bad, look.info];
            Self::chip(name, name, s.colours == name, &p)
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(9.))
                .child(
                    div()
                        .flex()
                        .gap(px(2.))
                        .children(dots.map(|c| div().size(px(6.)).rounded_full().bg(c))),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    apply(palette(cx).name, name, cx);
                    this.change(|s| s.colours = name.into(), cx);
                }))
                .into_any_element()
        });
        let states: Vec<_> = states.collect();
        let motion = [("On", true), ("Off", false)].map(|(label, on)| {
            Self::chip(label, label, s.motion == on, &p)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change(|s| s.motion = on, cx);
                    allow(on, cx);
                }))
                .into_any_element()
        });
        let open = self
            .work
            .or(self.agent)
            .and_then(|id| self.world.agents.get(&id));
        let project = match open {
            Some(a) => self.world.projects.get(&a.project_id),
            None => self.world.projects.values().next(),
        };
        let badges = project.map(|project| {
            let chosen = self.project_colour(project) % BADGES.len();
            let (path, name) = (project.path.clone(), project.name.clone());
            let all = (0..BADGES.len()).map(|colour| {
                let path = path.clone();
                self.colour_choice(&name, colour, colour == chosen, &p)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let path = path.clone();
                        this.change(
                            |s| {
                                s.arranged.colours.insert(path, colour);
                            },
                            cx,
                        );
                    }))
                    .into_any_element()
            });
            part(&format!("Colour of {name}"), all.collect())
        });
        let built_in = is_built_in(p.name);

        div().size_full().child(
            div()
                .flex()
                .flex_col()
                .size_full()
                .gap(px(20.))
                .p(px(26.))
                .child(Self::sheet_title("Make it yours"))
                .child(
                    div()
                        .grid()
                        .grid_cols(6)
                        .gap(px(6.))
                        .mx(px(-4.))
                        .children(looks),
                )
                .child(
                    div()
                        .grid()
                        .grid_cols(2)
                        .gap_x(px(28.))
                        .gap_y(px(20.))
                        .child(part("Behind the window", behind.into()))
                        .child(part("Room between rows", rooms.into()))
                        .child(part("Colours of the results", states))
                        .child(part("Size of everything", sizes.into()))
                        .children(badges)
                        .child(part("Motion", motion.into())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child("A look is one small file. Share it, or edit it by hand."),
                        )
                        .child(
                            button(
                                "edit",
                                "file",
                                if built_in {
                                    "Copy to edit"
                                } else {
                                    "Edit its file"
                                },
                                "",
                                false,
                                &p,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.is_demo() {
                                    this.edit_look(cx);
                                }
                            })),
                        )
                        .child(
                            button("bring", "plus", "Bring one in", "", false, &p).on_click(
                                cx.listener(|this, _, window, cx| {
                                    if !this.is_demo() {
                                        this.bring_look(window, cx);
                                    }
                                }),
                            ),
                        )
                        .child(button("done", "seal", "Done", "Esc", true, &p).on_click(
                            cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
                        )),
                )
                .overflow_y_scrollbar(),
        )
    }
}
