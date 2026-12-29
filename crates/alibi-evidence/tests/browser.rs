//! The browser of the user against a page of this computer: what is typed and pressed gets there,
//! and what the page opens is on show until it closes.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use alibi_evidence::browser::{Browser, Do, Seen, key};

const PAGE: &str = "<title>first</title><body style='margin:0'>\
    <input id=i style='position:absolute;left:0;top:0;width:200px;height:40px' \
      onkeydown=\"if(event.key=='Enter')document.title='typed '+this.value\">\
    <button style='position:absolute;left:0;top:100px;width:200px;height:40px' \
      onclick=\"window.open('/second')\">open</button>\
    <button style='position:absolute;left:0;top:200px;width:200px;height:40px' \
      onclick=\"document.title=confirm('Sure?')?'yes':'no'\">ask</button>\
    <button style='position:absolute;left:0;top:300px;width:200px;height:40px' \
      onclick=\"window.open('/second');setTimeout(()=>\
        document.title=confirm('Under?')?'yes':'no',1500)\">both</button>";

fn serve() -> u16 {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut asked = [0; 4096];
                let n = stream.read(&mut asked).unwrap_or(0);
                let second = asked[..n].starts_with(b"GET /second");
                let page = match second {
                    true => "<title>second</title><body onclick='window.close()'>two",
                    false => PAGE,
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
                    page.len()
                );
            });
        }
    });
    port
}

fn until<T>(browser: &Browser, mut want: impl FnMut(Seen) -> Option<T>) -> T {
    let start = Instant::now();
    let mut last = String::new();
    while start.elapsed() < Duration::from_secs(15) {
        let Ok(seen) = browser.seen().recv_timeout(Duration::from_millis(200)) else {
            continue;
        };
        if !matches!(seen, Seen::Frame(_)) {
            last = format!("{seen:?}");
        }
        if let Some(found) = want(seen) {
            return found;
        }
    }
    panic!("it never came, the last was {last}");
}

fn titled(browser: &Browser, name: &str) {
    until(browser, |s| {
        matches!(s, Seen::At { title, .. } if title == name).then_some(())
    });
}

/// How wide a JPEG is, as its header says.
fn wide(jpeg: &[u8]) -> u16 {
    let at = jpeg.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
    u16::from_be_bytes([jpeg[at + 7], jpeg[at + 8]])
}

fn click(browser: &Browser, x: f64, y: f64) {
    for down in [true, false] {
        browser.order(Do::Press {
            at: (x, y),
            button: "left",
            down,
            times: 1,
            keys: 0,
        });
    }
}

#[test]
fn a_page_is_seen_used_and_left() {
    let profile = tempfile::tempdir().unwrap();
    let place = format!("localhost:{}/", serve());
    let browser = Browser::start(profile.path().into(), 1.5);
    browser.order(Do::Size(640, 400));
    browser.order(Do::Go(place.clone()));
    titled(&browser, "first");
    // Asked again, it draws again, though nothing moved.
    browser.order(Do::Size(640, 400));
    let frame = until(&browser, |s| match s {
        Seen::Frame(frame) if wide(&frame) == 960 => Some(frame),
        _ => None,
    });
    assert!(frame.starts_with(&[0xff, 0xd8]));

    click(&browser, 20., 20.);
    browser.order(Do::Text("a".into()));
    browser.order(Do::Text("ñ é".into()));
    browser.order(Do::Key(key("backspace").unwrap(), 0));
    browser.order(Do::Key(key("enter").unwrap(), 0));
    titled(&browser, "typed añ");
    browser.order(Do::All);
    browser.order(Do::Copy { cut: true });
    let copied = until(&browser, |s| match s {
        Seen::Copied(text) => Some(text),
        _ => None,
    });
    assert_eq!(copied, "añ ");

    // It asks, and only the user answers.
    click(&browser, 20., 220.);
    let asked = until(&browser, |s| match s {
        Seen::Asks { text, choice } => Some((text, choice)),
        _ => None,
    });
    assert_eq!(asked, ("Sure?".into(), true));
    browser.order(Do::Reply(false));
    titled(&browser, "no");

    click(&browser, 20., 120.);
    titled(&browser, "second");
    click(&browser, 20., 20.);
    titled(&browser, "no");

    // The page that asks is under the one it opened, and gets the answer.
    click(&browser, 20., 320.);
    titled(&browser, "second");
    until(&browser, |s| matches!(s, Seen::Asks { .. }).then_some(()));
    browser.order(Do::Reply(true));
    std::thread::sleep(Duration::from_millis(500));
    click(&browser, 20., 20.);
    titled(&browser, "yes");

    browser.order(Do::Go(format!("{place}second")));
    titled(&browser, "second");
    browser.order(Do::Back);
    until(&browser, |s| {
        matches!(s, Seen::At { url, .. } if url.ends_with('/')).then_some(())
    });
    drop(browser);
}
