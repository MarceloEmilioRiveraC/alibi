//! Which ports the processes Alibi started are listening on, and whether they answer.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use windows::Wdk::System::Threading::{NtQueryInformationProcess, PROCESSINFOCLASS};
use windows::Win32::Foundation::{CloseHandle, UNICODE_STRING};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP_STATE_ESTAB, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_TCPTABLE_OWNER_PID, TCP_TABLE_CLASS, TCP_TABLE_OWNER_PID_CONNECTIONS,
    TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::process::tree;

#[derive(Clone, Debug, PartialEq)]
pub struct Listening {
    pub port: u16,
    pub pid: u32,
    pub process_name: String,
    pub command_line: Option<String>,
}

/// Listening ports of the given processes and their descendants, one entry per port.
pub fn scan(root_pids: &[u32]) -> Vec<Listening> {
    let processes = tree(root_pids);
    let mut found: Vec<Listening> = listeners()
        .into_iter()
        .filter_map(|(port, pid)| {
            Some(Listening {
                port,
                pid,
                process_name: processes.get(&pid)?.clone(),
                command_line: command_line(pid),
            })
        })
        .collect();
    found.sort_by_key(|l| (l.port, l.pid));
    found.dedup_by_key(|l| l.port);
    found
}

/// What answered a `GET /`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply {
    pub latency_ms: u32,
    /// Something a person can look at, and not only data for a program.
    pub page: bool,
}

/// `GET /` on localhost, or `None` if nothing speaks HTTP in 1 s.
pub fn probe(port: u16) -> Option<Reply> {
    let start = Instant::now();
    let left = || {
        Duration::from_secs(1)
            .checked_sub(start.elapsed())
            .filter(|d| !d.is_zero())
    };
    let addresses = [
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
    ];
    // Some dev servers listen on ::1 only. A refused connection on Windows retries for
    // seconds, so the first try gets half the time.
    let mut stream = TcpStream::connect_timeout(&addresses[0], Duration::from_millis(500))
        .or_else(|_| TcpStream::connect_timeout(&addresses[1], left().unwrap_or_default()))
        .ok()?;
    stream.set_write_timeout(Some(left()?)).ok()?;
    let request = format!("GET / HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let mut head = [0u8; 5];
    let mut got = 0;
    while got < head.len() {
        stream.set_read_timeout(Some(left()?)).ok()?;
        match stream.read(&mut head[got..]) {
            Ok(0) | Err(_) => return None,
            Ok(n) => got += n,
        }
    }
    if &head != b"HTTP/" {
        return None;
    }
    let latency_ms = start.elapsed().as_millis() as u32;
    let (mut rest, mut chunk) = (Vec::new(), [0u8; 1024]);
    while rest.len() < 16 * 1024 && !rest.windows(4).any(|w| w == b"\r\n\r\n") {
        let Some(wait) = left() else { break };
        let _ = stream.set_read_timeout(Some(wait));
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => rest.extend_from_slice(&chunk[..n]),
        }
    }
    let page = is_page(&String::from_utf8_lossy(&rest));
    Some(Reply { latency_ms, page })
}

/// `head` starts at the version, right after `HTTP/`. An error is no page, and going to
/// another address usually is one.
fn is_page(head: &str) -> bool {
    let mut lines = head.lines().take_while(|l| !l.is_empty());
    let status = lines.next().and_then(|l| l.split(' ').nth(1)).unwrap_or("");
    let html = lines.any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("content-type:") && l.contains("text/html")
    });
    status.starts_with('3') && status != "304" || status.starts_with('2') && html
}

/// `(port, pid)` of every listening TCP socket on the machine.
fn listeners() -> Vec<(u16, u32)> {
    let port = |raw: u32| u16::from_be(raw as u16);
    let mut out = Vec::new();
    unsafe {
        if let Some(buffer) = table(u32::from(AF_INET.0), TCP_TABLE_OWNER_PID_LISTENER) {
            let table = buffer.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
            let first = (&raw const (*table).table).cast();
            let rows = std::slice::from_raw_parts(first, (*table).dwNumEntries as usize);
            out.extend(rows.iter().map(
                |r: &windows::Win32::NetworkManagement::IpHelper::MIB_TCPROW_OWNER_PID| {
                    (port(r.dwLocalPort), r.dwOwningPid)
                },
            ));
        }
        if let Some(buffer) = table(u32::from(AF_INET6.0), TCP_TABLE_OWNER_PID_LISTENER) {
            let table = buffer.as_ptr().cast::<MIB_TCP6TABLE_OWNER_PID>();
            let first = (&raw const (*table).table).cast();
            let rows = std::slice::from_raw_parts(first, (*table).dwNumEntries as usize);
            out.extend(rows.iter().map(
                |r: &windows::Win32::NetworkManagement::IpHelper::MIB_TCP6ROW_OWNER_PID| {
                    (port(r.dwLocalPort), r.dwOwningPid)
                },
            ));
        }
    }
    out
}

/// Whether the program at the port `peer` of this computer hung up on our `port`, though we did
/// not. If Windows does not tell, it did not.
pub(crate) fn hung_up(port: u16, peer: u16) -> bool {
    let Some(buffer) = table(u32::from(AF_INET.0), TCP_TABLE_OWNER_PID_CONNECTIONS) else {
        return false;
    };
    let read = |raw: u32| u16::from_be(raw as u16);
    let rows = unsafe {
        let table = buffer.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
        let first = (&raw const (*table).table).cast::<MIB_TCPROW_OWNER_PID>();
        std::slice::from_raw_parts(first, (*table).dwNumEntries as usize)
    };
    let mut ours = rows
        .iter()
        .filter(|r| (read(r.dwLocalPort), read(r.dwRemotePort)) == (port, peer));
    !ours.any(|r| r.dwState == MIB_TCP_STATE_ESTAB.0 as u32)
}

/// The raw table; `u32` elements keep it aligned.
fn table(family: u32, which: TCP_TABLE_CLASS) -> Option<Vec<u32>> {
    let mut size = 0u32;
    let mut buffer: Vec<u32> = Vec::new();
    // The table can grow between the size query and the read, so try a few times.
    for _ in 0..4 {
        let pointer = (!buffer.is_empty()).then(|| buffer.as_mut_ptr().cast());
        let result = unsafe { GetExtendedTcpTable(pointer, &mut size, false, family, which, 0) };
        if result == 0 && !buffer.is_empty() {
            return Some(buffer);
        }
        buffer = vec![0; (size as usize).div_ceil(4) + 64];
        size = (buffer.len() * 4) as u32;
    }
    None
}

fn command_line(pid: u32) -> Option<String> {
    // ProcessCommandLineInformation: a UNICODE_STRING followed by its text.
    const COMMAND_LINE: PROCESSINFOCLASS = PROCESSINFOCLASS(60);
    let mut buffer = vec![0u64; 8 * 1024];
    let mut used = 0u32;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let status = NtQueryInformationProcess(
            handle,
            COMMAND_LINE,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 8) as u32,
            &mut used,
        );
        let _ = CloseHandle(handle);
        if status.is_err() {
            return None;
        }
        let text = &*buffer.as_ptr().cast::<UNICODE_STRING>();
        if text.Buffer.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(text.Buffer.0, usize::from(text.Length) / 2);
        Some(String::from_utf16_lossy(units))
    }
}

#[cfg(test)]
mod tests {
    use super::is_page;

    #[test]
    fn a_page_is_not_data_nor_an_error() {
        let head = |status: &str, kind: &str| format!("1.1 {status}\r\nContent-Type: {kind}\r\n");
        assert!(is_page(&head("200 OK", "text/html; charset=utf-8")));
        assert!(is_page("1.1 302 Found\r\nLocation: /login\r\n"));
        assert!(!is_page(&head("200 OK", "application/json")));
        assert!(!is_page(&head("404 Not Found", "text/html")));
        assert!(!is_page("1.1 200 OK\r\n\r\ncontent-type: text/html"));
    }
}
