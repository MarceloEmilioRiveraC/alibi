//! Work drawn as time: one bar per step. Used small beside an agent and large in the timeline.

use std::rc::Rc;

use alibi_core::*;
use gpui_kit::*;

use crate::motion::{rise, together};
use crate::theme::px;
use crate::theme::*;

#[derive(Clone, Copy)]
pub struct Bar {
    pub at: Millis,
    pub until: Millis,
    pub kind: EventKind,
}

pub fn bars(events: &[Event], from: Millis, to: Millis, now: Millis) -> Rc<[Bar]> {
    let first = events.partition_point(|e| e.at < from);
    let first = first.saturating_sub(1);
    let events = &events[first..];
    events
        .iter()
        .enumerate()
        .take_while(|(_, e)| e.at <= to)
        .map(|(i, e)| {
            // Waiting lasts until the next step. Any other step without an end was refused or
            // cut short, unless it is the last one: that one is still going on.
            let next = match events.get(i + 1) {
                Some(n) if e.kind == EventKind::Waiting => n.at,
                Some(_) => e.at,
                None => now,
            };
            let instant = matches!(
                e.kind,
                EventKind::Done | EventKind::Error | EventKind::Prompt
            );
            let until = match e.duration_ms {
                0 if instant => e.at,
                0 => next,
                ms => e.at + ms,
            };
            Bar {
                at: e.at,
                until,
                kind: e.kind,
            }
        })
        .filter(|b| b.until >= from)
        .collect()
}

/// Reads sit low, edits and commands fill the track: the shape shows the kind of work.
pub fn strip(bars: Rc<[Bar]>, from: Millis, to: Millis, p: Palette) -> Canvas<()> {
    rising_strip(bars, from, to, p, 1.)
}

/// The same while it draws itself: `drawn` goes from 0 to 1.
pub fn rising_strip(
    bars: Rc<[Bar]>,
    from: Millis,
    to: Millis,
    p: Palette,
    drawn: f32,
) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            let span = (to - from).max(1) as f32;
            let x = |t: Millis| area.size.width * ((t.clamp(from, to) - from) as f32 / span);
            together(area, window, |window| {
                window.paint_quad(fill(
                    Bounds::new(
                        point(area.left(), area.top() + area.size.height - px(1.)),
                        size(area.size.width, px(1.)),
                    ),
                    p.line,
                ));
                let mut painted = [px(-1.); 2];
                for bar in bars.iter() {
                    let low = bar.kind == EventKind::Read || bar.kind == EventKind::Prompt;
                    let (left, right) = (x(bar.at), x(bar.until).max(x(bar.at) + px(1.5)));
                    // Hundreds of steps can share a pixel: draw it once.
                    let lane = &mut painted[low as usize];
                    if right <= *lane {
                        continue;
                    }
                    let left = left.max(*lane);
                    *lane = right;
                    let height = if low {
                        area.size.height * 0.36
                    } else {
                        area.size.height
                    };
                    let height = height * rise(drawn, left / area.size.width);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(area.left() + left, area.top() + area.size.height - height),
                            size((right - left - px(0.5)).max(px(1.)), height),
                        ),
                        p.event(bar.kind),
                    ));
                }
            });
        },
    )
}

/// "41 files read, 12 edits, 7 commands"
pub fn tally(events: &[Event]) -> String {
    let n = |k: EventKind| events.iter().filter(|e| e.kind == k).count();
    let with = |tools: &[&str]| {
        let used = events.iter().filter(|e| tools.contains(&&*e.tool));
        used.count()
    };
    // Those that failed are commands too, and a question about one is not.
    let ran = |e: &&Event| matches!(e.kind, EventKind::Run | EventKind::Error);
    let shell = |e: &&Event| ["Bash", "PowerShell"].contains(&&*e.tool);
    let commands = events.iter().filter(ran).filter(shell).count();
    [
        (with(&["Read"]), "file read", "files read"),
        (with(&["Grep", "Glob", "WebSearch"]), "search", "searches"),
        (n(EventKind::Edit), "edit", "edits"),
        (commands, "command", "commands"),
    ]
    .into_iter()
    .filter(|(n, ..)| *n > 0)
    .map(|(n, one, many)| crate::ui::count(n, one, many))
    .collect::<Vec<_>>()
    .join(", ")
}
