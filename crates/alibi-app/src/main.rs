#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod agents;
mod app;
mod asks;
mod assets;
mod back;
mod calls;
mod chrome;
mod commit;
mod crew;
mod elsewhere;
mod how;
mod kept;
mod keys;
mod lessons;
mod limits;
mod live;
mod menu;
mod motion;
mod others;
mod overlay;
mod parts;
mod player;
mod prefs;
mod proof;
mod pulls;
mod remarks;
mod report;
mod review;
mod schedule;
mod settings;
mod share;
mod shelf;
mod sidebar;
mod strip;
mod syntax;
mod terminal;
mod theme;
mod timeline;
mod trail;
mod tray;
mod tree;
mod ui;
mod weave;
mod web;
mod work;
mod yours;

use gpui_kit::*;

/// Options for the demo and for taking pictures of a given screen.
#[derive(Clone)]
pub struct Options {
    pub demo: usize,
    pub theme: String,
    pub view: app::View,
    pub task: usize,
    /// Which session's work to open, counting from 1.
    pub work: usize,
    pub claim: usize,
    pub size: (f32, f32),
    pub settings: settings::Settings,
    pub data: std::path::PathBuf,
    /// Start a session in this folder at once.
    pub open: Option<std::path::PathBuf>,
    pub prompt: Option<String>,
    pub model: Option<String>,
    pub sheet: String,
    /// What is wrong with a look of the user, if something is.
    pub problem: Option<String>,
    /// Open outside the screen without taking the keyboard, for pictures and tests.
    pub away: bool,
    /// Extra arguments for Claude Code, after `--`.
    pub extra: Vec<String>,
    /// Whether there is an icon beside the clock.
    pub tray: bool,
    /// Started with Windows: only the icon, until the user wants the window.
    pub quiet: bool,
}

/// `%LOCALAPPDATA%\Alibi`, never inside a project.
pub fn data_folder() -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, Into::into);
    std::path::Path::new(&base).join("Alibi")
}

fn options() -> Options {
    let mut o = Options {
        demo: 0,
        theme: String::new(),
        view: app::View::Work,
        task: 0,
        work: 0,
        claim: 0,
        size: (1320., 840.),
        settings: settings::Settings::default(),
        data: data_folder(),
        open: None,
        prompt: None,
        model: None,
        sheet: String::new(),
        problem: None,
        away: false,
        extra: Vec::new(),
        tray: true,
        quiet: false,
    };
    let mut tray = None;
    let mut view = None;
    let mut colours = String::new();
    let mut looks: Vec<(String, String)> = Vec::new();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(at) = args.iter().position(|a| a == "--") {
        o.extra = args.split_off(at).split_off(1);
    }
    for pair in args.chunks(2) {
        let [name, value] = pair else { continue };
        let number = value.parse().unwrap_or(0);
        match name.as_str() {
            "--demo" => o.demo = number,
            "--theme" => o.theme = value.clone(),
            "--colours" => colours = value.clone(),
            "--size" | "--room" | "--behind" => looks.push((name.clone(), value.clone())),
            "--task" => o.task = number,
            "--claim" => o.claim = number,
            "--width" => o.size.0 = number as f32,
            "--height" => o.size.1 = number as f32,
            "--data" => o.data = std::path::Path::new(value).components().collect(),
            "--open" => o.open = Some(std::path::Path::new(value).components().collect()),
            "--prompt" => o.prompt = Some(value.clone()),
            "--model" => o.model = Some(value.clone()),
            "--away" => o.away = number > 0,
            "--tray" => tray = Some(number > 0),
            "--quiet" => o.quiet = number > 0,
            "--work" => o.work = number,
            "--sheet" => o.sheet = value.clone(),
            "--view" => view = Some(app::View::named(value)),
            _ => {}
        }
    }
    if o.demo == 0 {
        let (settings, wrong) = settings::Settings::load(&o.data);
        o.settings = settings;
        let all: Vec<_> = wrong
            .into_iter()
            .chain(theme::find_looks(&o.data))
            .collect();
        o.problem = (!all.is_empty()).then(|| all.join(". "));
    }
    for (name, value) in looks {
        let part = value.parse().unwrap_or(100.) / 100.;
        match name.as_str() {
            "--size" => o.settings.size = part,
            "--room" => o.settings.room = part,
            _ if value == "wallpaper" => o.settings.behind = settings::Behind::Wallpaper,
            _ => {
                o.settings.behind = settings::Behind::Picture;
                o.settings.picture = Some(value.into());
            }
        }
    }
    o.view = view.unwrap_or(o.settings.opens);
    o.tray = tray.unwrap_or(o.demo == 0 && !o.away);
    o.quiet &= o.tray;
    if !colours.is_empty() {
        o.settings.colours = colours;
    }
    if o.theme.is_empty() {
        o.theme = o.settings.theme.clone();
    }
    o
}

/// Two Alibis on one history would not see each other's changes, so the second one shows the
/// first instead. The lock goes away with the process, however it ends.
fn only_one(data: &std::path::Path) -> Option<std::fs::File> {
    let _ = std::fs::create_dir_all(data);
    let Ok(file) = std::fs::File::create(data.join("alibi.lock")) else {
        return None;
    };
    if matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock)) {
        show_the_other();
        std::process::exit(0);
    }
    Some(file)
}

fn show_the_other() {
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, IsIconic, IsWindowVisible, SW_RESTORE, SW_SHOW, SetForegroundWindow,
        ShowWindow,
    };
    // SAFETY: plain calls on a window that may be gone, which they report and we ignore.
    unsafe {
        if let Ok(window) = FindWindowW(None, windows::core::w!("Alibi")) {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            } else if !IsWindowVisible(window).as_bool() {
                // Closed, with its agents going on.
                let _ = ShowWindow(window, SW_SHOW);
            }
            let _ = SetForegroundWindow(window);
        }
    }
}

/// Opens the window beside the screen, for pictures: a place outside every screen cannot be
/// asked for when it is created.
fn put_away(window: Option<windows::Win32::Foundation::HWND>, size: (f32, f32), scale: f32) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow,
    };
    let Some(handle) = window else {
        return;
    };
    let (width, height) = ((size.0 * scale) as i32, (size.1 * scale) as i32);
    let quietly = SWP_NOACTIVATE | SWP_NOZORDER;
    // SAFETY: plain calls on the window that is being opened.
    unsafe {
        let _ = SetWindowPos(handle, None, -9000, 0, width, height, quietly);
        let _ = ShowWindow(handle, SW_SHOWNOACTIVATE);
    }
}

/// A picture for a model to look at: smaller, and always the same kind of file.
fn shrink(file: Vec<u8>) -> Option<(Vec<u8>, &'static str)> {
    let picture = image::load_from_memory(&file).ok()?;
    let picture = match picture.width().max(picture.height()) > 1400 {
        true => picture.thumbnail(1400, 1400),
        false => picture,
    };
    let mut out = std::io::Cursor::new(Vec::new());
    let picture = picture.into_rgb8();
    picture.write_to(&mut out, image::ImageFormat::Jpeg).ok()?;
    Some((out.into_inner(), "image/jpeg"))
}

/// `alibi mcp` and `alibi status`, which open no window. Returns whether it was one of them.
fn without_window() -> bool {
    use alibi_agents::door::{Call, ask_once, offer_tools};
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    let args: Vec<String> = std::env::args().skip(1).collect();
    let what = args.first().map(String::as_str);
    if !matches!(what, Some("mcp" | "status")) {
        return false;
    }
    let place = args.iter().position(|a| a == "--data");
    let place = place.and_then(|at| args.get(at + 1));
    let data = place.map_or_else(data_folder, |p| {
        std::path::Path::new(p).components().collect()
    });
    let outcome = if what == Some("mcp") {
        offer_tools(&data, shrink)
    } else {
        // SAFETY: it only gives this process the console it was called from, if there is one.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        let call = match args.iter().any(|a| a == "--json") {
            true => Call::Status,
            false => Call::Overview,
        };
        ask_once(&data, "alibi status", call).map(|reply| println!("{}", reply.text))
    };
    if let Err(why) = outcome {
        eprintln!("{why}");
        std::process::exit(1);
    }
    true
}

/// Where the window was the last time, if a screen still shows that place. Else in the middle.
fn place(options: &Options, cx: &App) -> WindowBounds {
    let usual = Bounds::centered(None, size(px(options.size.0), px(options.size.1)), cx);
    let Some(last) = options.settings.place.filter(|_| !options.away) else {
        return WindowBounds::Windowed(usual);
    };
    let bounds = Bounds::new(
        point(px(last.at.0), px(last.at.1)),
        size(px(last.size.0.max(860.)), px(last.size.1.max(560.))),
    );
    // Enough of the bar on top to take hold of it.
    let bar = Bounds::new(bounds.origin, size(bounds.size.width, px(40.)));
    let seen = |d: &std::rc::Rc<dyn PlatformDisplay>| {
        let seen = d.bounds().intersect(&bar).size;
        seen.width > px(160.) && seen.height > px(20.)
    };
    let bounds = if cx.displays().iter().any(seen) {
        bounds
    } else {
        usual
    };
    match last.maximized {
        true => WindowBounds::Maximized(bounds),
        false => WindowBounds::Windowed(bounds),
    }
}

fn main() {
    if without_window() {
        return;
    }
    let options = options();
    let _lock = (options.demo == 0).then(|| only_one(&options.data));
    gpui_kit::application()
        .with_assets(assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::resize(options.settings.size, options.settings.room);
            theme::apply(&options.theme, &options.settings.colours, cx);
            motion::allow(options.settings.motion, cx);
            keys::bind(&options.settings.keys, cx);
            let bounds = place(&options, cx);
            let window = WindowOptions {
                window_bounds: Some(bounds),
                focus: !options.away,
                show: !options.away && !options.quiet,
                window_min_size: Some(size(px(860.), px(560.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Alibi".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..WindowOptions::default()
            };
            let away = options.away.then_some(options.size);
            let opened = gpui_kit::open_window(window, cx, move |window, cx| {
                let alibi = cx.new(|cx| app::Alibi::new(options, window, cx));
                let closes = alibi.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    let closes = closes.update(cx, |alibi, cx| alibi.closes(window, cx));
                    closes.unwrap_or(true)
                });
                alibi
            });
            cx.spawn(async move |cx| {
                let Ok((window, _)) = opened.await else {
                    return;
                };
                let Some(size) = away else { return };
                // Moving it calls back into the window, so not while it is borrowed.
                let found = window.update(cx, |_, window, _| {
                    (live::window_handle(window), window.scale_factor())
                });
                if let Ok((handle, scale)) = found {
                    put_away(handle, size, scale);
                }
            })
            .detach();
            cx.on_window_closed(|cx, _| cx.quit()).detach();
        });
}
