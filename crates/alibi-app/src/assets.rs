use std::borrow::Cow;

use gpui_kit::*;

macro_rules! icons {
    ($($name:literal),+ $(,)?) => {
        fn own(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("alibi/", $name, ".svg") => Some(include_bytes!(concat!("../assets/icons/", $name, ".svg"))),)+
                _ => None,
            }
        }
    };
}

icons!(
    "proven", "seal", "ring", "outdated", "unproven", "failed", "question", "search", "again",
    "back", "open", "terminal", "file", "image", "server", "note", "plus", "min", "max", "close",
    "chip", "mark", "play", "pause", "gear", "left", "right", "down", "more", "pin", "pulse",
    "bell", "keys", "window", "folder", "copy", "side", "commit"
);

/// Alibi draws only its own icons, so the ones of the component library are not packed.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(own(path).map(Cow::Borrowed))
    }

    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}
