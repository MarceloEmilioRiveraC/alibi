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
    "chip", "mark", "play", "pause", "gear", "left", "right", "down", "more", "pin"
);

/// Alibi's own icons first, then the ones the component library draws.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match own(path) {
            Some(bytes) => Ok(Some(Cow::Borrowed(bytes))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}
