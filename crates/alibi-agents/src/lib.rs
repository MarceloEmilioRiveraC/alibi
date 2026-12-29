//! Runs coding agents and listens to what they do. Windows only, no window code.

mod asks;
pub mod door;
pub mod elsewhere;
pub mod keys;
pub mod launch;
pub mod limits;
pub mod line;
mod mcp;
mod process;
pub mod pulls;
mod receiver;
pub mod servers;
mod session;
mod translate;
mod worker;

pub use alacritty_terminal;
pub use asks::{Choice, Reply, Request, Wants, visible};
pub use mcp::{Ask, Asked, Declared, McpServer, Role};
pub use receiver::{Gate, Receiver};
pub use session::{Session, Size, find};
pub use translate::{Edited, Observed, SAME_WORK, Translation, Translator, waits_for_subagents};
pub use worker::{Place, Provider, Turn, Worker, local_model, place};
