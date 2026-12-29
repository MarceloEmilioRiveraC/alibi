//! How Alibi gets its own proof: what the files look like now, which commands check
//! something, and running them again.

pub mod browser;
pub mod checkpoint;
mod command;
mod commit;
mod files;
mod redact;
mod rerun;
mod walk;

pub use command::{
    Check, all_tests_passed, can_rerun, check_of, checks_of, some_test_passed, summarise,
    usual_claim,
};
pub use commit::{Ready, commit, to_commit};
pub use files::{Fingerprinter, fingerprint, home, is_private, may_copy, place};
pub use redact::redact;
pub use rerun::{RerunResult, git_bash, rerun};
pub use walk::{Act, Film, Walked, is_local, walk};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}: {1}")]
    File(std::path::PathBuf, std::io::Error),
    #[error("could not run the command: {0}")]
    Run(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// A helper program that never flashes a console window.
fn quiet(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, rerun::NO_WINDOW);
    command
}
