//! The sessions that are open on this computer and that Alibi did not start. Alibi only looks: their
//! hooks do not report here.

use alibi_core::Millis;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Doing {
    Works,
    /// What it waits for, in the words of its program.
    Waits(String),
    Idle,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Elsewhere {
    /// Its id for its program, the same that `Agent::external_id` has.
    pub session: String,
    pub name: String,
    pub folder: String,
    pub doing: Doing,
    pub since: Millis,
}
