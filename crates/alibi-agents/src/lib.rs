//! Runs coding agents and listens to what they do. Windows only, no window code.

mod asks;
pub mod door;
pub mod elsewhere;
pub mod keys;
mod mcp;
mod place;
mod process;
pub mod programs;
pub mod pulls;
mod receiver;
pub mod servers;
mod session;
mod translate;

pub use alacritty_terminal;
pub use asks::{Choice, Reply, Request, Wants, visible};
pub use mcp::{Ask, Asked, Declared, McpServer, Role};
pub use place::{Place, place};
pub use programs::{Provider, Turn, Worker, local_model};
pub use receiver::{Gate, Receiver};
pub use session::{Session, Size, find};
pub use translate::{Edited, Observed, SAME_WORK, Translation, Translator, waits_for_subagents};
