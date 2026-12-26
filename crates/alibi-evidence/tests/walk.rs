//! The whole way with the browser of this computer. Without one there is nothing to check.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::time::{Duration, Instant};

use alibi_evidence::{Act, walk};

const PAGE: &str = r#"<!doctype html><title>Shop</title><style>body{font:18px system-ui;margin:60px}</style>
<h1>Cart</h1><ul id=l><li>Desk lamp, $40</li></ul>
<button onclick="l.innerHTML+='<li>Notebook, $60</li>';s=100;r()">Add notebook</button>
<label>Province <input id=p oninput="r()"></label><h2 id=t></h2>
<label>Clave <input type=password></label><a href="http://192.0.2.1/docs?u=1">Docs</a>
<a href="http://192.0.2.1/tab" target=_blank>New tab</a><a href="/?again" target=_blank>Again</a>
<script>let s=40;function r(){t.textContent='Total: $'+(s*(p.value=='ON'?1.13:1)).toFixed(2)}r()</script>"#;

fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let home = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            std::thread::spawn(move || {
                let mut request = [0; 2048];
                let _ = stream.read(&mut request);
                if request.starts_with(b"GET /away") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 302 Found\r\nLocation: http://192.0.2.1/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    return;
                }
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE}",
                    PAGE.len()
                );
            });
        }
    });
    home
}

/// Nothing of the browser stays behind, once Windows has ended it.
fn assert_nothing_stays(private: &Path) {
    let left = || std::fs::read_dir(private).unwrap().count();
    let start = Instant::now();
    while left() > 0 && start.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(left(), 0);
}

#[test]
fn a_page_is_used_filmed_and_checked() {
    let private = tempfile::tempdir().unwrap();
    let home = serve();
    let steps = "open /\nclick Add notebook\ntype ON into Province\nsee Total: $113.00\nsee $999\nclick Pay";
    let acts: Vec<Act> = steps.lines().filter_map(Act::parse).collect();
    // Left by an Alibi that is gone.
    std::fs::create_dir_all(private.path().join("browser-0-0/Default")).unwrap();
    let film = match walk(&acts, Some(&home), private.path()) {
        Err(why) if why.starts_with("No Edge") => return,
        film => film.unwrap(),
    };
    let ok: Vec<_> = film.steps.iter().map(|s| s.ok).collect();
    let yes = Some(true);
    assert_eq!(ok, [yes, yes, yes, yes, Some(false), Some(false)]);
    assert!(
        film.steps[5].why.contains("Add notebook"),
        "{:?}",
        film.steps[5]
    );
    assert!(!film.passed());
    assert!(film.frames.len() > 6);
    assert!(
        film.frames
            .iter()
            .all(|(_, f)| f.starts_with(&[0xff, 0xd8]))
    );
    assert_nothing_stays(private.path());
    if let Some(out) = std::env::var_os("ALIBI_FILM") {
        std::fs::write(out, film.to_bytes()).unwrap();
    }
}

#[test]
fn the_browser_stays_in_this_computer_and_keeps_passwords() {
    let private = tempfile::tempdir().unwrap();
    let home = serve();
    let walk = |steps: &str| {
        let acts: Vec<Act> = steps.lines().filter_map(Act::parse).collect();
        walk(&acts, Some(&home), private.path())
    };
    let film = match walk("open /\ntype hunter2 into Clave\nclick Again\nsee Cart\nclick Docs") {
        Err(why) if why.starts_with("No Edge") => return,
        film => film.unwrap(),
    };
    let ok: Vec<_> = film.steps.iter().map(|s| s.ok).collect();
    let yes = Some(true);
    assert_eq!(ok, [yes, yes, yes, yes, Some(false)], "{:?}", film.steps);
    let why = &film.steps[4].why;
    assert!(why.contains("192.0.2.1/docs,"), "{why}");
    let bytes = film.to_bytes();
    assert!(!bytes.windows(7).any(|w| w == b"hunter2"));

    for steps in ["open /away", "open /\nclick New tab"] {
        let film = walk(steps).unwrap();
        let last = film.steps.last().unwrap();
        assert!(last.why.contains("outside this computer"), "{last:?}");
    }
    assert_nothing_stays(private.path());
}
