//! Reaching the user when they are not looking, and going on when they close the window.

use std::collections::HashMap;
use std::rc::Rc;

use alibi_core::*;
use gpui_kit::*;

use crate::app::Alibi;
use crate::overlay::Overlay;
use crate::settings::Closing;
use crate::sidebar::standing_word;
use crate::tray::{Pressed, Tray};

/// After a notice, what happens next waits this long, so that ten agents make one and not ten.
const APART: Millis = 6_000;

#[derive(Default)]
pub struct Calls {
    /// `None` for pictures and in the demo, or when Windows does not let it.
    pub tray: Option<Tray>,
    /// How everyone stood the last time.
    before: Option<Rc<HashMap<Id, Standing>>>,
    /// Who has something new for the user, not said yet.
    fresh: Vec<Id>,
    last: Millis,
    /// The window is out of sight and the agents go on.
    pub hidden: bool,
    /// The user already said what to do, so the window closes without asking again.
    pub leaving: bool,
}

impl Calls {
    pub fn new(tray: bool, hidden: bool) -> Self {
        Self {
            tray: tray.then(Tray::new).flatten(),
            hidden,
            ..Self::default()
        }
    }
}

impl Alibi {
    /// Whether closing now would stop somebody.
    pub fn has_company(&self) -> bool {
        !self.live.is_empty() || self.crew.works()
    }

    /// Who came to have something for the user since the last look: an agent that asks, whoever it
    /// is, or a session that ended. What its workers finish is for the one that leads.
    fn notice_changes(&mut self) {
        let standings = self.world.standings();
        let Some(before) = self.calls.before.replace(standings.clone()) else {
            return;
        };
        if Rc::ptr_eq(&before, &standings) {
            return;
        }
        let finished = self.settings.call_finished;
        let leads = |id: &Id| (self.world.agents.get(id)).is_some_and(|a| a.parent_id.is_none());
        let mut fresh: Vec<Id> = standings
            .iter()
            .filter(|(id, s)| s.waits() || finished && s.is_pending() && leads(id))
            .filter(|(id, s)| before.get(id) != Some(s))
            // Accepting or an old check that got old is not news.
            .filter(|(id, s)| s.waits() || before.get(id) == Some(&Standing::Working))
            .map(|(id, _)| *id)
            .collect();
        fresh.sort_unstable();
        self.calls.fresh.extend(fresh);
    }

    /// Says it beside the clock and on the taskbar, while the user is somewhere else.
    pub fn call_user(&mut self, window: &Window) {
        self.notice_changes();
        let standings = self.world.standings();
        let waiting = standings.values().filter(|s| s.waits()).count();
        let working = standings.values().filter(|s| **s == Standing::Working);
        let working = working.count();
        if let Some(tray) = &mut self.calls.tray {
            tray.tip(match (waiting, working) {
                (0, 0) => "Alibi".into(),
                (0, n) => format!("Alibi: {n} working"),
                (n, m) => format!("Alibi: {n} need you, {m} working"),
            });
        }
        if window.is_window_active() || !self.settings.call_me {
            self.calls.fresh.clear();
            return;
        }
        if self.calls.fresh.is_empty() || self.now - self.calls.last < APART {
            return;
        }
        let fresh = std::mem::take(&mut self.calls.fresh);
        // Somebody may have answered in the meantime.
        let fresh = fresh.iter().filter_map(|id| {
            let standing = *standings.get(id)?;
            Some((self.world.agents.get(id)?, standing))
        });
        let mut fresh: Vec<_> = fresh.filter(|(_, s)| s.is_pending()).collect();
        fresh.sort_by_key(|(_, s)| *s);
        let Some((first, standing)) = fresh.first() else {
            return;
        };
        let (title, text) = match fresh.len() {
            1 if standing.waits() => (first.name.clone(), self.doing_now(first)),
            1 => (
                first.name.clone(),
                format!("Finished: {}", standing_word(*standing)),
            ),
            n => {
                let asks = fresh.iter().filter(|(_, s)| s.waits()).count();
                let title = match asks {
                    0 => format!("{n} finished"),
                    asks if asks == n => format!("{n} need you"),
                    asks => format!("{asks} need you, {} finished", n - asks),
                };
                let names: Vec<&str> = fresh.iter().map(|(a, _)| a.name.as_str()).collect();
                (title, names.join("\n"))
            }
        };
        let about = first.id;
        self.calls.last = self.now;
        crate::live::flash(window);
        if let Some(tray) = &self.calls.tray {
            tray.notice(title, text, Some(about), self.settings.sound);
        }
    }

    /// A notice to see how they look, and whether Windows lets them through.
    pub fn try_notice(&mut self, cx: &mut Context<Self>) {
        match &self.calls.tray {
            Some(tray) => tray.notice(
                "Fix the cart total".into(),
                "This is how Alibi calls you.".into(),
                None,
                self.settings.sound,
            ),
            None => self.problem = Some("There is no icon beside the clock right now.".into()),
        }
        cx.notify();
    }

    /// What the user did beside the clock.
    pub fn hear_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(Ok(pressed)) = self.calls.tray.as_ref().map(|t| t.pressed.try_recv()) {
            self.come_back(window);
            match pressed {
                Pressed::Open | Pressed::Notice(None) => {}
                Pressed::Next => self.next_waiting(window, cx),
                Pressed::Notice(Some(id)) => self.open_agent(id, window, cx),
                Pressed::Leave => {
                    if self.may_close(true, cx) {
                        cx.quit();
                    }
                }
            }
            cx.notify();
        }
    }

    pub fn come_back(&mut self, window: &Window) {
        self.calls.hidden = false;
        crate::live::show(window, true);
        window.activate_window();
    }

    pub fn hide(&mut self, window: &Window) {
        self.calls.hidden = true;
        crate::live::show(window, false);
    }

    /// The user closes the window. Agents that work are not stopped without a word.
    pub fn closes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.keep_place(window);
        // Other programs come in through it too, so it stays for them.
        let needed = self.has_company() || self.others.is_on();
        if needed && self.calls.tray.is_some() && self.settings.closing == Closing::Stay {
            self.hide(window);
            return false;
        }
        self.may_close(false, cx)
    }

    /// Whether it can end now, or asks first. `for_good` is when the user said to end, and not
    /// only to close the window.
    fn may_close(&mut self, for_good: bool, cx: &mut Context<Self>) -> bool {
        if let Some(Overlay::Commit(_)) = &self.overlay
            && let Some(Overlay::Commit(commit)) = self.overlay.take()
        {
            self.keep_commit(&commit, cx);
        }
        if let Some(Overlay::New { .. }) = &self.overlay {
            self.kept_new.extend(self.overlay.take());
        }
        self.put_aside(cx);
        let sure = self.calls.leaving || !for_good && self.settings.closing == Closing::Leave;
        if sure || !self.has_company() {
            return true;
        }
        self.overlay = Some(Overlay::Leaving);
        cx.notify();
        false
    }

    /// Remembers where the window is, for the next time.
    fn keep_place(&mut self, window: &Window) {
        if self.is_demo() || self.calls.hidden {
            return;
        }
        let (bounds, maximized) = match window.window_bounds() {
            WindowBounds::Maximized(bounds) => (bounds, true),
            WindowBounds::Windowed(bounds) | WindowBounds::Fullscreen(bounds) => (bounds, false),
        };
        let (at, size) = (bounds.origin, bounds.size);
        self.settings.place = Some(crate::settings::Place {
            at: (at.x.into(), at.y.into()),
            size: (size.width.into(), size.height.into()),
            maximized,
        });
        self.settings.save(&self.data);
    }
}
