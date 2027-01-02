//! Sessions that begin by themselves at their time, while Alibi is open. Each one is a session
//! like any other: it asks before what it needs permission for, and its work waits for review.

use std::path::PathBuf;

use alibi_agents::programs;
use alibi_core::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::app::{Alibi, zone_minutes};
use crate::live::{Start, folder_name};
use crate::menu::Undo;
use crate::theme::{palette, px};
use crate::tree::Now;
use crate::ui::*;

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60;
/// One that Alibi was closed for still begins if it is not older than this.
const STILL_GOOD: i64 = 6 * 60;

pub const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
/// As the New session sheet offers them. The first one is not a schedule.
pub const TIMES: [&str; 5] = ["Now", "Every hour", "Every day", "Weekdays", "Every week"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Often {
    Hourly,
    Daily,
    Weekdays,
    /// 0 is Monday.
    Weekly(u8),
}

impl Often {
    /// From its place in `TIMES`.
    pub fn chosen(at: usize, day: usize) -> Option<Self> {
        Some(match at {
            1 => Self::Hourly,
            2 => Self::Daily,
            3 => Self::Weekdays,
            4 => Self::Weekly(day as u8),
            _ => return None,
        })
    }

    fn has(self, day: i64) -> bool {
        // The first of January of 1970 was a Thursday.
        let day = (day + 3).rem_euclid(7);
        match self {
            Self::Hourly | Self::Daily => true,
            Self::Weekdays => day < 5,
            Self::Weekly(only) => day == i64::from(only),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scheduled {
    pub id: Id,
    pub name: String,
    pub folder: PathBuf,
    /// The program that it opens. Empty for the first one, which was the only one before.
    #[serde(default)]
    pub program: String,
    pub task: String,
    pub model: String,
    pub effort: String,
    pub own_copy: bool,
    pub phone: bool,
    pub often: Often,
    /// Of the day, in the time of this computer.
    pub minute: i64,
    pub on: bool,
    /// Its times until then are dealt with.
    pub since: Millis,
    /// The last one of a day, in minutes of the local clock, so an hour that comes twice because
    /// the clocks go back does not begin it twice.
    #[serde(default)]
    pub slot: i64,
    /// The last one it began.
    #[serde(default)]
    pub session: Option<Id>,
    /// Why the last one did not begin.
    #[serde(default)]
    pub problem: Option<String>,
}

/// `9:30` or `09:30`, as minutes of the day.
pub fn read_time(text: &str) -> Option<i64> {
    let (hours, minutes) = text.trim().split_once(':')?;
    let digits = |t: &str| !t.is_empty() && t.len() <= 2 && t.bytes().all(|b| b.is_ascii_digit());
    if !digits(hours) || minutes.len() != 2 || !digits(minutes) {
        return None;
    }
    let (hours, minutes): (i64, i64) = (hours.parse().ok()?, minutes.parse().ok()?);
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

impl Scheduled {
    /// Its times around now, in minutes of the local clock.
    fn times(&self, local: i64) -> Vec<i64> {
        if self.often == Often::Hourly {
            let hour = local.div_euclid(60) * 60 + self.minute.rem_euclid(60);
            return vec![hour - 60, hour, hour + 60];
        }
        let today = local.div_euclid(DAY);
        (today - 7..=today + 7)
            .filter(|day| self.often.has(*day))
            .map(|day| day * DAY + self.minute)
            .collect()
    }

    /// The last of its times, if nothing was done about it yet.
    fn due(&self, now: Millis, zone: i64) -> Option<Millis> {
        let local = now.div_euclid(MINUTE) + zone;
        let last = self.times(local).into_iter().rfind(|t| *t <= local)?;
        if self.often != Often::Hourly && last <= self.slot {
            return None;
        }
        let last = (last - zone) * MINUTE;
        (self.on && last > self.since).then_some(last)
    }

    fn next(&self, now: Millis, zone: i64) -> Option<Millis> {
        let local = now.div_euclid(MINUTE) + zone;
        let next = self.times(local).into_iter().find(|t| *t > local)?;
        Some((next - zone) * MINUTE)
    }

    fn says(&self) -> String {
        let time = format!("{:02}:{:02}", self.minute / 60, self.minute % 60);
        match self.often {
            Often::Hourly => format!("Every hour at :{:02}", self.minute % 60),
            Often::Daily => format!("Every day at {time}"),
            Often::Weekdays => format!("Weekdays at {time}"),
            Often::Weekly(day) => {
                let day = DAYS.get(usize::from(day)).unwrap_or(&"Week");
                format!("{day} at {time}")
            }
        }
    }
}

fn made_up(now: Millis) -> Vec<Scheduled> {
    let one = |id, name: &str, folder: &str, often, minute, on| Scheduled {
        id,
        name: name.into(),
        folder: folder.into(),
        task: String::new(),
        program: String::new(),
        model: String::new(),
        effort: String::new(),
        own_copy: true,
        phone: false,
        often,
        minute,
        on,
        since: now,
        slot: 0,
        session: None,
        problem: None,
    };
    let mut all = vec![
        one(
            1,
            "Update the packages",
            "C:\\work\\storefront",
            Often::Weekly(0),
            540,
            true,
        ),
        one(
            2,
            "Read the new issues",
            "C:\\work\\mobile app",
            Often::Weekdays,
            510,
            true,
        ),
        one(
            3,
            "Look for dead links",
            "C:\\work\\handbook",
            Often::Daily,
            1200,
            false,
        ),
    ];
    all[1].problem = Some("The last one did not begin: the one before was still at it.".into());
    all
}

impl Alibi {
    /// Begins what is due. Looked at a few times a minute.
    pub fn keep_time(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_demo() || !self.loaded || self.settings.scheduled.is_empty() {
            return;
        }
        // The clock of the computer may have changed since the window opened.
        let (at, zone) = (now(), zone_minutes());
        let due = |s: &Scheduled| Some((s.id, s.due(at, zone)?));
        let due: Vec<_> = self.settings.scheduled.iter().filter_map(due).collect();
        for (id, slot) in due {
            // Dealt with before it begins, so nothing begins twice.
            let local = slot / MINUTE + zone;
            self.alter(id, |s| (s.since, s.slot) = (at, local), cx);
            if at - slot <= STILL_GOOD * MINUTE {
                self.begin_scheduled(id, window, cx);
            }
        }
    }

    /// The rows of the demo are made up, and a button that does nothing has to say so.
    fn only_shown(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_demo() {
            self.problem = Some("This is the demo, so nothing is scheduled here.".into());
            cx.notify();
        }
        self.is_demo()
    }

    fn alter(&mut self, id: Id, how: impl FnOnce(&mut Scheduled), cx: &mut Context<Self>) {
        if self.only_shown(cx) {
            return;
        }
        self.change(
            |s| {
                if let Some(s) = s.scheduled.iter_mut().find(|s| s.id == id) {
                    how(s);
                }
            },
            cx,
        );
    }

    fn begin_scheduled(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        if self.only_shown(cx) {
            return;
        }
        let all = &self.settings.scheduled;
        let Some(s) = all.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        if self.beginning.contains(&id) {
            return;
        }
        if let Some(before) = s.session.filter(|before| self.is_open(*before)) {
            // As it is now: what the window drew is old while it is hidden beside the clock.
            // Anybody in it, also when somebody else in it has something more urgent for the user.
            if Now::of(&self.world).is_at_it(before) {
                let why = "The last one did not begin: the one before was still at it.";
                return self.alter(id, |s| s.problem = Some(why.into()), cx);
            }
            // It can be opened again from Agents. Somebody who reads it keeps it.
            if self.terminal != Some(before) {
                self.end_session(before, cx);
            }
        }
        let start = Start {
            folder: s.folder.clone(),
            program: programs::of(&s.program).unwrap_or(programs::first()),
            name: s.name.clone(),
            model: Some(s.model.clone()).filter(|m| !m.is_empty()),
            prompt: Some(s.task.clone()),
            phone: s.phone,
            chrome: false,
            effort: s.effort.clone(),
            again: None,
        };
        if !s.own_copy {
            let began = self.try_start(&start, cx);
            return self.scheduled_began(id, began, cx);
        }
        self.beginning.insert(id);
        let worktrees = self.data.join("worktrees");
        let (from, name) = (s.folder, s.name);
        let copy =
            cx.background_spawn(async move { crate::crew::own_place(&from, &worktrees, &name) });
        cx.spawn_in(window, async move |this, cx| {
            let copy = copy.await;
            let _ = this.update(cx, |this, cx| {
                this.beginning.remove(&id);
                let folder = copy.map(|c| c.folder);
                let began =
                    folder.and_then(|folder| this.try_start(&Start { folder, ..start }, cx));
                this.scheduled_began(id, began, cx);
            });
        })
        .detach();
    }

    /// Never takes the user away from what they look at.
    fn scheduled_began(&mut self, id: Id, began: Result<Id, String>, cx: &mut Context<Self>) {
        let session = began.as_ref().ok().copied();
        let why = began.err();
        let name = (self.settings.scheduled.iter()).find(|s| s.id == id);
        let name = name.map(|s| s.name.clone()).unwrap_or_default();
        self.did(Undo::Said(match &why {
            None => format!("\u{201c}{name}\u{201d} began, as scheduled."),
            Some(_) => {
                format!("\u{201c}{name}\u{201d} could not begin. Settings, Scheduled says why.")
            }
        }));
        self.alter(
            id,
            |s| {
                s.session = session.or(s.session);
                s.problem = why.map(|why| format!("The last one did not begin: {why}"));
            },
            cx,
        );
    }

    pub fn draw_scheduled(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let all = match self.is_demo() {
            true => made_up(self.now),
            false => self.settings.scheduled.clone(),
        };
        let none = all.is_empty();
        let small = |text: String| div().text_size(px(12.)).text_color(p.muted).child(text);
        let rows: Vec<_> = all
            .into_iter()
            .map(|s| {
                let id = s.id;
                let next = s.next(self.now, self.zone_min).filter(|_| s.on);
                let next = next.map(|at| match (at - self.now) / (DAY * MINUTE) {
                    0 => format!(", next in {}", lasted(at - self.now)),
                    days => format!(", next in {}", count(days as usize, "day", "days")),
                });
                let when = format!("{}{}", s.says(), next.unwrap_or_default());
                let about = format!("{when}. {}", folder_name(&s.folder));
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        switch(("on", id as u64), &s.name, s.on, &p).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let at = now();
                                // What it missed while it was off stays missed.
                                this.alter(id, |s| (s.on, s.since) = (!s.on, at), cx);
                            },
                        )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .when(!s.on, |d| d.text_color(p.muted))
                                    .child(s.name.clone()),
                            )
                            .child(small(about))
                            .children(s.problem.map(|why| small(why).text_color(p.text))),
                    )
                    .child(
                        icon_button(
                            ("run", id as u64),
                            "play",
                            &format!("Run {} now", s.name),
                            &p,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.begin_scheduled(id, window, cx);
                            },
                        )),
                    )
                    .child(
                        icon_button(
                            ("drop", id as u64),
                            "close",
                            &format!("Remove {}", s.name),
                            &p,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.only_shown(cx) {
                                this.change(|s| s.scheduled.retain(|s| s.id != id), cx);
                            }
                        })),
                    )
            })
            .collect();
        div()
            .child(div().pb(px(6.)).text_color(p.muted).child(
                "Each one begins by itself while Alibi is open, also beside the clock. One it \
                     was closed for begins when you open it, if it is not older than 6 hours.",
            ))
            .children(rows)
            .when(none, |d| {
                d.child(div().py(px(12.)).child("Nothing is scheduled."))
            })
            .child(div().flex().mt(px(16.)).child(
                button("schedule", "plus", "Schedule a session", "", none, &p).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.new_session(window, cx);
                        this.with_a_terminal(2);
                        cx.notify();
                    }),
                ),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    /// Monday the 5th of January of 2026, at midnight in UTC.
    const MONDAY: i64 = 1_767_571_200_000;
    const HOUR: i64 = 60 * MINUTE;

    fn at(often: Often, minute: i64, since: Millis) -> Scheduled {
        let mut s = made_up(since).remove(0);
        (s.often, s.minute) = (often, minute);
        s
    }

    #[test]
    fn it_begins_once_at_its_time_here() {
        // Nine in the morning, five hours behind UTC.
        let zone = -300;
        let mut s = at(Often::Daily, 540, MONDAY);
        let nine = MONDAY + 14 * HOUR;
        assert_eq!(s.due(nine - 1, zone), None);
        assert_eq!(s.next(nine - 1, zone), Some(nine));
        assert_eq!(s.due(nine + 5_000, zone), Some(nine));
        s.since = nine + 5_000;
        assert_eq!(s.due(nine + 10 * HOUR, zone), None);
        assert_eq!(s.next(nine, zone), Some(nine + 24 * HOUR));
        assert_eq!(s.due(nine + 24 * HOUR, zone), Some(nine + 24 * HOUR));
        s.on = false;
        assert_eq!(s.due(nine + 24 * HOUR, zone), None);
    }

    #[test]
    fn an_hour_that_comes_twice_begins_it_once() {
        // The first of November of 2026 in New York: at two it is one again.
        let first = 1_793_511_000_000;
        let mut s = at(Often::Daily, 90, first - HOUR);
        assert_eq!(s.due(first, -240), Some(first));
        (s.since, s.slot) = (first, first / MINUTE - 240);
        assert_eq!(s.due(first + HOUR, -300), None);
        let next = first + 25 * HOUR;
        assert_eq!(s.due(next, -300), Some(next));
        // Every hour is every hour.
        s.often = Often::Hourly;
        assert_eq!(s.due(first + HOUR, -300), Some(first + HOUR));
    }

    #[test]
    fn the_days_are_the_right_ones() {
        let weekdays = at(Often::Weekdays, 0, 0);
        let friday = MONDAY + 4 * 24 * HOUR;
        assert_eq!(weekdays.next(friday, 0), Some(MONDAY + 7 * 24 * HOUR));
        assert_eq!(at(Often::Weekly(0), 0, 0).due(MONDAY, 0), Some(MONDAY));
        assert_eq!(
            at(Often::Weekly(6), 0, 0).next(MONDAY, 0),
            Some(MONDAY + 6 * 24 * HOUR)
        );
        let hourly = at(Often::Hourly, 545, 0);
        assert_eq!(hourly.next(MONDAY, 0), Some(MONDAY + 5 * MINUTE));
        assert_eq!(hourly.due(MONDAY, 0), Some(MONDAY - 55 * MINUTE));
    }

    #[test]
    fn a_time_is_read_or_refused() {
        assert_eq!(read_time(" 9:05 "), Some(545));
        assert_eq!(read_time("23:59"), Some(1439));
        for bad in ["24:00", "9", "9:5", "+9:00", "9:60", "", "09:00pm"] {
            assert_eq!(read_time(bad), None, "{bad}");
        }
    }
}
