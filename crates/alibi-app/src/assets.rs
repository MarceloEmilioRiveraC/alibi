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
    "back", "open", "terminal", "file", "image", "server", "note", "plus", "min", "max", "restore",
    "close", "chip", "mark", "play", "pause", "gear", "left", "right", "down", "up", "more", "pin",
    "pulse", "bell", "keys", "window", "folder", "copy", "side", "commit", "pull", "phone",
    "block"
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

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn every_icon_is_packed() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons");
        for file in std::fs::read_dir(folder).unwrap() {
            let name = file.unwrap().file_name().into_string().unwrap();
            let found = Assets.load(&format!("alibi/{name}")).unwrap();
            assert!(found.is_some(), "{name} would be drawn as nothing");
        }
    }
}
