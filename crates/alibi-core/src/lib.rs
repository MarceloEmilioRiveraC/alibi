//! What Alibi knows: projects, agents, tasks, claims and the evidence behind them.
//! No window, disk or process code here, so every rule can be tested on its own.

mod model;
mod standing;
mod verdict;
mod world;

pub use model::*;
pub use standing::Standing;
pub use verdict::{claim_verdict, verdict};
pub use world::{Change, Counts, World};
