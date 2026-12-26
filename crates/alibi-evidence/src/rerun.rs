//! Runs a check again, in the same kind of shell the agent used.

use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::process::Stdio;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::{Result, quiet, redact};

#[cfg(windows)]
pub(crate) const NO_WINDOW: u32 = windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// Half is kept from the start of the output and half from its end.
const CAP: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RerunResult {
    /// `None` when the command ran out of time.
    pub exit_code: Option<i32>,
    pub output: String,
    pub duration_ms: i64,
    pub timed_out: bool,
}

#[derive(Default)]
struct Capture {
    head: Vec<u8>,
    tail: VecDeque<u8>,
    cut: usize,
}

impl Capture {
    fn push(&mut self, bytes: &[u8]) {
        let room = (CAP / 2 - self.head.len()).min(bytes.len());
        self.head.extend_from_slice(&bytes[..room]);
        self.tail.extend(&bytes[room..]);
        let extra = self.tail.len().saturating_sub(CAP / 2);
        self.tail.drain(..extra);
        self.cut += extra;
    }

    fn text(&self) -> String {
        let mut bytes = self.head.clone();
        if self.cut > 0 {
            bytes.extend(format!("\n... [{} bytes cut] ...\n", self.cut).bytes());
        }
        bytes.extend(&self.tail);
        redact(&String::from_utf8_lossy(&bytes))
    }
}

/// Git Bash, found next to the installed git. Never a bare `bash`, which may be WSL.
pub fn git_bash() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    // git.exe lives in `Git\cmd` or `Git\mingw64\bin`.
    let beside_git = std::env::split_paths(&path)
        .filter(|folder| folder.join("git.exe").is_file())
        .flat_map(|folder| {
            let above: Vec<PathBuf> = folder
                .ancestors()
                .skip(1)
                .take(2)
                .map(Path::to_path_buf)
                .collect();
            above
        });
    let usual = ["ProgramFiles", "ProgramW6432", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .flat_map(|base| {
            let base = PathBuf::from(base);
            [base.join("Git"), base.join("Programs").join("Git")]
        });
    beside_git
        .chain(usual)
        .map(|root| root.join("bin").join("bash.exe"))
        .find(|bash| bash.is_file())
}

/// The command travels in a variable, so no quoting rule can change it on the way.
fn shell(command: &str) -> Command {
    const BASH: &str = r#"c=$ALIBI_CMD; unset ALIBI_CMD; eval "$c""#;
    const POWERSHELL: &str = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
        $c=$env:ALIBI_CMD; $env:ALIBI_CMD=$null; $global:LASTEXITCODE=$null; \
        Invoke-Expression $c; $ok=$?; \
        if ($null -ne $LASTEXITCODE) { exit $LASTEXITCODE }; if (-not $ok) { exit 1 }";
    let bash = if cfg!(windows) {
        git_bash()
    } else {
        Some("bash".into())
    };
    let mut shell = match bash {
        Some(bash) => {
            let mut shell = quiet(bash);
            shell.args(["-c", BASH]);
            shell
        }
        None => {
            let modern = quiet("pwsh")
                .args(["-NoProfile", "-Command", "exit 0"])
                .output()
                .is_ok();
            let mut shell = quiet(if modern { "pwsh" } else { "powershell" });
            shell.args(["-NoProfile", "-NonInteractive", "-Command", POWERSHELL]);
            shell
        }
    };
    shell.env("ALIBI_CMD", command);
    shell
}

/// The output comes back redacted, with standard output and errors in the order written.
pub fn rerun(command: &str, cwd: &Path, timeout: Duration) -> Result<RerunResult> {
    let started = Instant::now();
    let (mut reader, writer) = std::io::pipe()?;
    let mut process = shell(command);
    process
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer);
    let (mut child, tree) = Tree::spawn(&mut process)?;
    // It still holds the writing ends of the pipe.
    drop(process);

    let capture = Arc::new(Mutex::new(Capture::default()));
    let shared = Arc::clone(&capture);
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = [0; 8192];
        while let Ok(n @ 1..) = reader.read(&mut buffer) {
            if let Ok(mut capture) = shared.lock() {
                capture.push(&buffer[..n]);
            }
        }
        let _ = done.send(());
    });

    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if started.elapsed() >= timeout {
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let duration_ms = started.elapsed().as_millis() as i64;
    // Also after a normal end: nothing the check started may stay behind.
    tree.kill();
    if status.is_none() {
        let _ = child.kill();
        child.wait()?;
    }
    let _ = finished.recv_timeout(Duration::from_secs(2));
    let output = capture.lock().map(|c| c.text()).unwrap_or_default();
    Ok(RerunResult {
        exit_code: status.and_then(|s| s.code()),
        output,
        duration_ms,
        timed_out: status.is_none(),
    })
}

#[cfg(windows)]
pub(crate) use job::Tree;

#[cfg(windows)]
mod job {
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::Threading::*;

    use super::NO_WINDOW;

    /// A job object holding the shell and everything it starts. Closing it kills them all,
    /// also if Alibi itself dies.
    pub struct Tree(OwnedHandle);

    impl Tree {
        pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
            // SAFETY: no name and no security attributes; the handle is owned at once.
            let job = unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return Err(io::Error::last_os_error());
                }
                OwnedHandle::from_raw_handle(handle)
            };
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: the pointer and size describe `limits`, alive during the call.
            let set = unsafe {
                SetInformationJobObject(
                    job.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of_val(&limits) as u32,
                )
            };
            if set == 0 {
                return Err(io::Error::last_os_error());
            }
            // Suspended until it is in the job, so no child can be born outside it.
            let mut child = command
                .creation_flags(NO_WINDOW | CREATE_SUSPENDED)
                .spawn()?;
            // SAFETY: both handles are valid for the whole call.
            let joined =
                unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) };
            let started = if joined == 0 {
                Err(io::Error::last_os_error())
            } else {
                resume(child.id())
            };
            if let Err(error) = started {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
            Ok((child, Self(job)))
        }

        pub fn kill(self) {
            // SAFETY: the job handle is valid until `self` is dropped.
            unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
        }
    }

    /// The standard library keeps no thread handle, so find the thread of the new process.
    fn resume(process: u32) -> io::Result<()> {
        // SAFETY: every handle is checked and owned; `entry` has its size set as required.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let snapshot = OwnedHandle::from_raw_handle(snapshot);
            let mut entry = THREADENTRY32 {
                dwSize: size_of::<THREADENTRY32>() as u32,
                ..Default::default()
            };
            let mut more = Thread32First(snapshot.as_raw_handle(), &mut entry);
            let mut resumed = false;
            while more != 0 {
                if entry.th32OwnerProcessID == process {
                    let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                    if !thread.is_null() {
                        let thread = OwnedHandle::from_raw_handle(thread);
                        resumed |= ResumeThread(thread.as_raw_handle()) != u32::MAX;
                    }
                }
                more = Thread32Next(snapshot.as_raw_handle(), &mut entry);
            }
            if resumed {
                Ok(())
            } else {
                Err(io::Error::other("the new process could not be started"))
            }
        }
    }
}

/// Elsewhere only the shell itself is stopped; Alibi ships for Windows.
#[cfg(not(windows))]
struct Tree;

#[cfg(not(windows))]
impl Tree {
    fn spawn(command: &mut Command) -> std::io::Result<(std::process::Child, Self)> {
        Ok((command.spawn()?, Self))
    }

    fn kill(self) {}
}
