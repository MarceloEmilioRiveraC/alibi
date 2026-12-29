//! What Alibi knows: projects, agents, tasks, claims and the evidence behind them.
//! No window, disk or process code here, so every rule can be tested on its own.

mod blocks;
mod model;
mod standing;
mod verdict;
mod world;

pub use blocks::{
    Block, What, against_command, against_file, against_text, as_words, read_blocks, stopped_by,
    written,
};
pub use model::*;
pub use standing::Standing;
pub use verdict::{claim_verdict, verdict};
pub use world::{Change, Counts, World};
