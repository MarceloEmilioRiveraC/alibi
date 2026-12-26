//! Full outputs, images and file copies, stored once under the hash of their bytes.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use crate::{Error, Result, Store};

/// True for the only names a blob can have, so a name can never leave the folder.
pub(crate) fn is_hash(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl Store {
    pub(crate) fn blob_path(&self, hash: &str) -> Result<PathBuf> {
        if is_hash(hash) {
            Ok(self.blobs.join(hash))
        } else {
            Err(Error::Invalid("not a blob name".into()))
        }
    }

    pub fn put_blob(&self, bytes: &[u8]) -> Result<String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let hash: String = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let path = self.blob_path(&hash)?;
        if !path.is_file() {
            let temp = self.blobs.join(format!(
                ".tmp-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let written = (|| {
                let mut file = fs::File::create(&temp)?;
                file.write_all(bytes)?;
                file.sync_all()?;
                drop(file);
                fs::rename(&temp, &path)
            })();
            if let Err(error) = written {
                let _ = fs::remove_file(&temp);
                // Someone else may have written the same bytes first.
                if !path.is_file() {
                    return Err(error.into());
                }
            }
        }
        self.pending.borrow_mut().insert(hash.clone());
        Ok(hash)
    }

    pub fn blob(&self, hash: &str) -> Result<Vec<u8>> {
        Ok(fs::read(self.blob_path(hash)?)?)
    }
}
