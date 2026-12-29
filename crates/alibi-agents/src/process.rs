//! The few Windows process calls Alibi needs: the job that owns a session and the process tree.

use std::collections::{HashMap, HashSet};
use std::os::windows::io::RawHandle;
use std::os::windows::process::CommandExt;
use std::process::Command;

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
    PROCESS_TERMINATE,
};

const NO_WINDOW: u32 = 0x0800_0000;

/// A program that opens no window of its own.
pub(crate) fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command.creation_flags(NO_WINDOW);
    command
}

/// Every process put in here, and everything it starts, dies when this is dropped.
pub struct Job(HANDLE);

// A job handle may be used from any thread.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    pub fn new() -> Result<Self, String> {
        let err = |e: windows::core::Error| format!("could not create a job object: {e}");
        unsafe {
            let job = Job(CreateJobObjectW(None, None).map_err(err)?);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            )
            .map_err(err)?;
            Ok(job)
        }
    }

    /// Takes a process we just started, plus anything it managed to start before this call.
    pub fn take(&self, process: RawHandle, pid: u32) -> Result<(), String> {
        unsafe {
            AssignProcessToJobObject(self.0, HANDLE(process))
                .map_err(|e| format!("could not take ownership of the process: {e}"))?;
            for child in tree(&[pid]).into_keys().filter(|p| *p != pid) {
                let access = PROCESS_SET_QUOTA | PROCESS_TERMINATE;
                if let Ok(handle) = OpenProcess(access, false, child) {
                    let _ = AssignProcessToJobObject(self.0, handle);
                    let _ = CloseHandle(handle);
                }
            }
        }
        Ok(())
    }

    pub fn process_ids(&self) -> Vec<u32> {
        const ROOM: usize = 1024;
        // The list is a header followed by the ids; a usize buffer keeps it aligned.
        let mut buffer = [0usize; ROOM + 1];
        let list = buffer
            .as_mut_ptr()
            .cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
        unsafe {
            if QueryInformationJobObject(
                Some(self.0),
                JobObjectBasicProcessIdList,
                list.cast(),
                size_of_val(&buffer) as u32,
                None,
            )
            .is_err()
            {
                return Vec::new();
            }
            let count = ((*list).NumberOfProcessIdsInList as usize).min(ROOM - 1);
            let first = (&raw const (*list).ProcessIdList).cast::<usize>();
            (0..count).map(|i| *first.add(i) as u32).collect()
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateJobObject(self.0, 1);
            let _ = CloseHandle(self.0);
        }
    }
}

/// The given processes and all their descendants, as pid to executable name.
pub fn tree(roots: &[u32]) -> HashMap<u32, String> {
    let mut all = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return HashMap::new();
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            all.push((
                entry.th32ProcessID,
                entry.th32ParentProcessID,
                String::from_utf16_lossy(&entry.szExeFile[..len]),
            ));
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }

    let mut wanted: HashSet<u32> = roots.iter().copied().filter(|p| *p != 0).collect();
    loop {
        let before = wanted.len();
        for (pid, parent, _) in &all {
            if wanted.contains(parent) && !wanted.contains(pid) && born_after(*pid, *parent) {
                wanted.insert(*pid);
            }
        }
        if wanted.len() == before {
            break;
        }
    }
    all.into_iter()
        .filter(|(pid, ..)| wanted.contains(pid))
        .map(|(pid, _, name)| (pid, name))
        .collect()
}

/// Windows reuses process ids, so a "child" older than its parent belongs to someone else.
fn born_after(child: u32, parent: u32) -> bool {
    match (started(child), started(parent)) {
        (Some(c), Some(p)) => c >= p,
        _ => false,
    }
}

fn started(pid: u32) -> Option<u64> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut times = [FILETIME::default(); 4];
        let [created, exited, kernel, user] = &mut times;
        let ok = GetProcessTimes(handle, created, exited, kernel, user).is_ok();
        let _ = CloseHandle(handle);
        ok.then(|| (u64::from(times[0].dwHighDateTime) << 32) | u64::from(times[0].dwLowDateTime))
    }
}
