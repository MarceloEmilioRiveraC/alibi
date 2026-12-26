//! The icon beside the clock: a word when somebody needs the user, a short menu, and a way back to
//! the window when it is closed and the agents go on. Windows talks to it in a thread of its own.

use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender, channel};

use alibi_core::Id;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_NOSOUND, NIIF_USER, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, HICON, IDI_APPLICATION, LoadIconW, MF_SEPARATOR, MF_STRING, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU,
    WM_LBUTTONUP, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

/// What the user did beside the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pressed {
    Open,
    Next,
    Leave,
    /// The notice about this agent.
    Notice(Option<Id>),
}

enum Say {
    Notice {
        title: String,
        text: String,
        about: Option<Id>,
        sound: bool,
    },
    Tip(String),
    Gone,
}

/// From the icon itself, and from the window that owns it.
const FROM_ICON: u32 = WM_APP + 1;
const FROM_APP: u32 = WM_APP + 2;
/// Sent when the user presses a notice, and when they press the icon with the keyboard.
const NOTICE_PRESSED: u32 = 0x405;
const ICON_CHOSEN: u32 = 0x400;
const ICON_KEY: u32 = 0x401;

struct Here {
    tell: Sender<Pressed>,
    said: Receiver<Say>,
    about: Option<Id>,
    tip: String,
    /// Windows says this when the taskbar starts again, and every icon has to be added again.
    taskbar: u32,
}

thread_local! {
    static HERE: RefCell<Option<Here>> = const { RefCell::new(None) };
}

pub struct Tray {
    window: isize,
    say: Sender<Say>,
    pub pressed: Receiver<Pressed>,
    tip: String,
}

impl Tray {
    /// Puts the icon there. `None` when Windows does not let it.
    pub fn new() -> Option<Self> {
        let (tell, pressed) = channel();
        let (say, said) = channel();
        let (ready, started) = channel();
        std::thread::Builder::new()
            .name("tray".into())
            .stack_size(128 << 10)
            .spawn(move || run(tell, said, ready))
            .ok()?;
        let window = started.recv().ok().flatten()?;
        Some(Self {
            window,
            say,
            pressed,
            tip: String::new(),
        })
    }

    fn send(&self, say: Say) {
        let _ = self.say.send(say);
        // SAFETY: only wakes the thread of the icon, which may be gone.
        unsafe {
            let window = Some(HWND(self.window as *mut _));
            let _ = PostMessageW(window, FROM_APP, WPARAM(0), LPARAM(0));
        }
    }

    pub fn notice(&self, title: String, text: String, about: Option<Id>, sound: bool) {
        self.send(Say::Notice {
            title,
            text,
            about,
            sound,
        });
    }

    /// What it says when the pointer rests on the icon.
    pub fn tip(&mut self, tip: String) {
        if tip != self.tip {
            self.tip.clone_from(&tip);
            self.send(Say::Tip(tip));
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.send(Say::Gone);
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// As much of a text as fits, whole characters only, and always closed.
fn fit<const N: usize>(text: &str) -> [u16; N] {
    let mut out = [0; N];
    let mut at = 0;
    for c in text.chars().filter(|c| !c.is_control() || *c == '\n') {
        let mut two = [0; 2];
        let units = c.encode_utf16(&mut two);
        if at + units.len() >= N {
            break;
        }
        out[at..at + units.len()].copy_from_slice(units);
        at += units.len();
    }
    out
}

fn icon() -> HICON {
    // SAFETY: plain lookups of the program's own icon, or the one every program has.
    unsafe {
        let own = GetModuleHandleW(None).unwrap_or_default();
        // The number the build gives the icon of the program.
        LoadIconW(Some(own.into()), PCWSTR(std::ptr::without_provenance(1)))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default()
    }
}

fn data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        ..Default::default()
    }
}

fn add(window: HWND, tip: &str) -> bool {
    let mut data = data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = FROM_ICON;
    data.hIcon = icon();
    data.szTip = fit(tip);
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    // SAFETY: the struct is whole and outlives both calls.
    unsafe {
        let added = Shell_NotifyIconW(NIM_ADD, &data).as_bool();
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        added
    }
}

fn run(tell: Sender<Pressed>, said: Receiver<Say>, ready: Sender<Option<isize>>) {
    // SAFETY: a hidden window and its loop, all in this thread, with a class of its own.
    unsafe {
        let own = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSW {
            lpfnWndProc: Some(hear),
            hInstance: own.into(),
            lpszClassName: w!("AlibiTray"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class.lpszClassName,
            w!("Alibi"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(own.into()),
            None,
        );
        let Ok(window) = window else {
            let _ = ready.send(None);
            return;
        };
        HERE.set(Some(Here {
            tell,
            said,
            about: None,
            tip: "Alibi".into(),
            taskbar: RegisterWindowMessageW(w!("TaskbarCreated")),
        }));
        // Without a taskbar yet, it is added when Windows says there is one.
        add(window, "Alibi");
        let _ = ready.send(Some(window.0 as isize));
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(window));
    }
}

fn tell(pressed: Pressed) {
    HERE.with_borrow(|here| {
        if let Some(here) = here {
            let _ = here.tell.send(pressed);
        }
    });
}

fn menu(window: HWND) {
    // SAFETY: a menu made, shown and freed here, over a window of this thread.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Open Alibi"));
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("Next one that needs you"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("Close Alibi"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Or the menu stays open when the user presses somewhere else.
        let _ = SetForegroundWindow(window);
        let ways = TPM_RETURNCMD | TPM_RIGHTBUTTON;
        let chosen = TrackPopupMenu(menu, ways, at.x, at.y, None, window, None);
        let _ = DestroyMenu(menu);
        match chosen.0 {
            1 => tell(Pressed::Open),
            2 => tell(Pressed::Next),
            3 => tell(Pressed::Leave),
            _ => {}
        }
    }
}

fn say(window: HWND, say: Say) {
    let mut data = data(window);
    match say {
        Say::Tip(tip) => {
            data.uFlags = NIF_TIP | NIF_SHOWTIP;
            data.szTip = fit(&tip);
            HERE.with_borrow_mut(|here| {
                if let Some(here) = here {
                    here.tip = tip;
                }
            });
        }
        Say::Notice {
            title,
            text,
            about,
            sound,
        } => {
            data.uFlags = NIF_INFO;
            data.szInfoTitle = fit(&title);
            data.szInfo = fit(&text);
            data.dwInfoFlags = if sound {
                NIIF_USER
            } else {
                NIIF_USER | NIIF_NOSOUND
            };
            HERE.with_borrow_mut(|here| {
                if let Some(here) = here {
                    here.about = about;
                }
            });
        }
        // SAFETY: ends the loop of this same thread.
        Say::Gone => return unsafe { PostQuitMessage(0) },
    }
    // SAFETY: the struct is whole and outlives the call.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

extern "system" fn hear(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        FROM_ICON => match l.0 as u32 & 0xffff {
            WM_CONTEXTMENU => menu(window),
            WM_LBUTTONUP | ICON_CHOSEN | ICON_KEY => tell(Pressed::Open),
            NOTICE_PRESSED => {
                let about = HERE.with_borrow(|here| here.as_ref().and_then(|h| h.about));
                tell(Pressed::Notice(about));
            }
            _ => {}
        },
        FROM_APP => {
            let next = || HERE.with_borrow(|here| here.as_ref()?.said.try_recv().ok());
            while let Some(said) = next() {
                say(window, said);
            }
        }
        _ => {
            let again = HERE.with_borrow(|here| {
                let here = here.as_ref().filter(|h| h.taskbar == message);
                here.map(|h| h.tip.clone())
            });
            match again {
                Some(tip) => {
                    add(window, &tip);
                }
                // SAFETY: everything else goes on as usual.
                None => return unsafe { DefWindowProcW(window, message, w, l) },
            }
        }
    }
    LRESULT(0)
}

/// Whether Alibi starts with Windows, for this user only.
pub mod with_windows {
    use super::wide;
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    };
    use windows::core::{PCWSTR, w};

    const PLACE: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const NAME: PCWSTR = w!("Alibi");

    /// This very program, wherever it is, starting beside the clock.
    fn command() -> Option<String> {
        let own = std::env::current_exe().ok()?;
        Some(format!("\"{}\" --quiet 1", own.display()))
    }

    pub fn is_on() -> bool {
        let mut text = [0_u16; 1024];
        let mut size = size_of_val(&text) as u32;
        // SAFETY: writes at most `size` bytes in `text`, which outlives the call.
        let found = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PLACE,
                NAME,
                RRF_RT_REG_SZ,
                None,
                Some(text.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        let end = text.iter().position(|c| *c == 0).unwrap_or(0);
        // An Alibi that was somewhere else is not this one.
        found.is_ok() && command().as_deref() == Some(&*String::from_utf16_lossy(&text[..end]))
    }

    pub fn set(on: bool) -> Result<(), String> {
        // SAFETY: writes or removes one text of its own, whose bytes outlive the call.
        let done = unsafe {
            if on {
                let text = wide(&command().ok_or("Alibi could not find its own program.")?);
                let bytes = size_of_val(&text[..]) as u32;
                let text = Some(text.as_ptr().cast());
                RegSetKeyValueW(HKEY_CURRENT_USER, PLACE, NAME, REG_SZ.0, text, bytes)
            } else {
                RegDeleteKeyValueW(HKEY_CURRENT_USER, PLACE, NAME)
            }
        };
        done.ok().map_err(|e| e.message())
    }
}

#[cfg(test)]
mod tests {
    use super::fit;
    use core::prelude::v1::test;

    #[test]
    fn a_long_notice_is_cut_between_characters_and_closed() {
        let cut: [u16; 5] = fit("abcd efgh");
        assert_eq!(cut, [97, 98, 99, 100, 0]);
        // Two units that only make sense together.
        let cut: [u16; 5] = fit("abc\u{1F600}");
        assert_eq!(cut, [97, 98, 99, 0, 0]);
        let clean: [u16; 6] = fit("a\u{1b}\rb");
        assert_eq!(clean, [97, 98, 0, 0, 0, 0]);
    }
}
