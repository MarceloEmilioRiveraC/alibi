//! The fingerprint of a folder, and which of its files may be copied.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::{Error, Result, quiet};

const MAX_COPY: u64 = 1024 * 1024;

/// Secrets by name. Such a file is never opened.
pub fn is_private(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    let name = name.to_string_lossy().to_lowercase();
    // Windows opens `key.pem. ` and `key.pem::$DATA` as `key.pem`.
    let name = name.split(':').next().unwrap_or_default();
    let name = name.trim_end_matches(['.', ' ']);
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let data = matches!(
        extension,
        "" | "json" | "yml" | "yaml" | "toml" | "ini" | "xml"
    );

    name.starts_with(".env")
        || name.starts_with(".dev.vars")
        || matches!(
            extension,
            "env"
                | "pem"
                | "key"
                | "pfx"
                | "p12"
                | "ppk"
                | "jks"
                | "keystore"
                | "tfvars"
                | "tfstate"
        )
        || (extension != "pub"
            && ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"]
                .iter()
                .any(|key| name.starts_with(key)))
        || matches!(
            name,
            ".netrc"
                | "_netrc"
                | ".npmrc"
                | ".pypirc"
                | ".git-credentials"
                | ".pgpass"
                | ".htpasswd"
                | "kubeconfig"
        )
        || (data
            && [
                "credentials",
                "secrets",
                "service-account",
                "service_account",
            ]
            .iter()
            .any(|word| stem.trim_start_matches('.').contains(word)))
}

/// Whether Alibi may keep a copy: a small, ordinary file of this folder that is neither
/// secret nor ignored by git. `path` is absolute or relative to `dir`.
pub fn may_copy(dir: &Path, path: &Path) -> bool {
    // Canonical paths, so a link cannot smuggle in a secret or a file from elsewhere.
    let (Ok(root), Ok(file)) = (dir.canonicalize(), dir.join(path).canonicalize()) else {
        return false;
    };
    let Ok(inside) = file.strip_prefix(&root) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    meta.is_file()
        && meta.len() <= MAX_COPY
        && !is_private(path)
        && !is_private(inside)
        && !inside.iter().any(|part| part.eq_ignore_ascii_case(".git"))
        && !is_ignored(dir, &root, inside)
}

/// The folder whose files an agent works on: the session's, or the git worktree it was given.
pub fn home(root: &str, cwd: &str) -> String {
    let worktree = |path: &str| {
        let top = Path::new(path)
            .ancestors()
            .find(|a| a.join(".git").exists())?;
        // A worktree has a file there, the main folder a directory.
        top.join(".git").is_file().then(|| top.to_path_buf())
    };
    match worktree(cwd) {
        Some(top) if worktree(root).as_ref() != Some(&top) => top.display().to_string(),
        _ => root.into(),
    }
}

/// `/c/dev` as Git Bash writes it. `None` when only the shell knows where it leads.
fn written(path: &str) -> Option<PathBuf> {
    let path = path.trim_matches(['"', '\'']);
    if path.is_empty() || path == "-" || path.contains(['$', '`', '~', '%']) {
        return None;
    }
    let mut chars = path.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some('/'), Some(drive), None | Some('/')) if drive.is_ascii_alphabetic() => {
            Some(format!("{drive}:/{}", path.get(3..).unwrap_or_default()).into())
        }
        (Some('/'), ..) if cfg!(windows) => None,
        _ => Some(path.into()),
    }
}

/// Whether an argument leads out of `top`, or somewhere only the shell knows.
fn leads_out(top: &Path, at: &Path, arg: &str) -> bool {
    let arg = arg.trim_matches(['"', '\'']);
    let path = match arg.split_once('=') {
        Some((_, value)) => value.trim_matches(['"', '\'']),
        None => arg,
    };
    if path.contains(['$', '`']) || path.starts_with('~') {
        return true;
    }
    let climbs = path.split(['/', '\\']).any(|part| part == "..");
    if path.contains("://") || !(climbs || path.contains(['/', '\\'])) {
        return false;
    }
    match written(path).map(|p| at.join(p)) {
        Some(full) => match full.canonicalize() {
            Ok(real) => !real.starts_with(top),
            // A pattern such as `src/**/*.test.js`, unless it starts elsewhere.
            Err(_) => climbs || !full.starts_with(at),
        },
        // `/nologo` is an option of Windows programs; `/tmp/x` is a place.
        None => path.matches('/').count() > 1 || !path.starts_with('/'),
    }
}

/// The folder inside `root` where the check ran, with `/` and empty for `root` itself. `None`
/// when it ran elsewhere, in an ignored folder or on files outside: then the fingerprint of
/// `root` does not speak for it.
pub fn place(root: &Path, cwd: &Path, check: &crate::Check) -> Option<String> {
    let top = root.canonicalize().ok()?;
    let mut at = cwd.to_path_buf();
    for folder in &check.folders {
        at.push(written(folder)?);
    }
    let at = at.canonicalize().ok()?;
    let inside = at.strip_prefix(&top).ok()?;
    if !inside.as_os_str().is_empty() && is_ignored(root, &top, inside) {
        return None;
    }
    if check.args.iter().any(|arg| leads_out(&top, &at, arg)) {
        return None;
    }
    Some(inside.to_string_lossy().replace('\\', "/"))
}

fn is_ignored(dir: &Path, root: &Path, inside: &Path) -> bool {
    let answer = git(dir)
        .args(["check-ignore", "-q", "--"])
        .arg(inside)
        .status();
    match answer.ok().and_then(|status| status.code()) {
        Some(0) => true,
        Some(1) => false,
        // No git, or not a repository: read the ignore files, the nearest one first.
        _ => {
            let file = root.join(inside);
            let folders = file.ancestors().skip(1).take_while(|a| a.starts_with(root));
            for folder in folders {
                let mut builder = ignore::gitignore::GitignoreBuilder::new(folder);
                builder.add(folder.join(".gitignore"));
                builder.add(folder.join(".ignore"));
                let Ok(rules) = builder.build() else {
                    return true;
                };
                let found = rules.matched_path_or_any_parents(&file, false);
                if !found.is_none() {
                    return found.is_ignore();
                }
            }
            false
        }
    }
}

pub(crate) fn git(dir: &Path) -> Command {
    let mut command = quiet("git");
    // A repository's own settings must not make git start a program for us.
    command
        .args(["-c", "core.fsmonitor=false", "-C"])
        .arg(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// The files of `dir` as relative paths with `/`, in no particular order.
fn list(dir: &Path) -> Vec<String> {
    let output = git(dir)
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .stdout(Stdio::piped())
        .output();
    if let Ok(output) = output
        && output.status.success()
    {
        return output
            .stdout
            .split(|b| *b == 0)
            .filter(|name| !name.is_empty())
            .map(|name| {
                String::from_utf8_lossy(name)
                    .trim_end_matches('/')
                    .to_string()
            })
            .collect();
    }
    ignore::WalkBuilder::new(dir)
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_some_and(|kind| !kind.is_dir()))
        .filter_map(|entry| {
            let inside = entry.path().strip_prefix(dir).ok()?;
            Some(inside.to_string_lossy().replace('\\', "/"))
        })
        .collect()
}

type Stamp = (u64, SystemTime);
type Cache = HashMap<PathBuf, (Stamp, [u8; 32])>;

struct Seen {
    path: PathBuf,
    digest: [u8; 32],
    /// Set when the digest can be trusted as long as size and mtime stay.
    keep: Option<Stamp>,
}

/// Remembers the digest of every file, so only changed files are read again.
#[derive(Default)]
pub struct Fingerprinter {
    cache: Cache,
}

pub fn fingerprint(dir: &Path) -> Result<String> {
    Fingerprinter::default().fingerprint(dir)
}

impl Fingerprinter {
    pub fn fingerprint(&mut self, dir: &Path) -> Result<String> {
        fs::read_dir(dir).map_err(|e| Error::File(dir.into(), e))?;
        let mut names = list(dir);
        names.sort_unstable();
        names.dedup();

        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
        let share = names.len().div_ceil(threads).max(1);
        let cache = &self.cache;
        let parts: Vec<Vec<(&String, Seen)>> = std::thread::scope(|scope| {
            let workers: Vec<_> = names
                .chunks(share)
                .map(|chunk| {
                    scope.spawn(move || {
                        let mut seen = Vec::with_capacity(chunk.len());
                        for name in chunk {
                            if let Some(entry) = look(cache, dir.join(name)) {
                                seen.push((name, entry));
                            }
                        }
                        seen
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
                .collect()
        });

        let mut total = Sha256::new();
        for part in parts {
            for (name, seen) in part {
                total.update(name.as_bytes());
                total.update([0]);
                total.update(seen.digest);
                if let Some(stamp) = seen.keep {
                    self.cache.insert(seen.path, (stamp, seen.digest));
                }
            }
        }
        Ok(total
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect())
    }
}

/// `None` for a file that is listed but gone. One that cannot be read, such as a file named
/// `nul`, counts as such: it must not hide what happens to the others.
fn look(cache: &Cache, path: PathBuf) -> Option<Seen> {
    let unreadable = || Sha256::digest("unreadable").into();
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => {
            return Some(Seen {
                path,
                digest: unreadable(),
                keep: None,
            });
        }
    };
    let modified = meta.modified().unwrap_or(UNIX_EPOCH);
    let stamp = (meta.len(), modified);
    let mut keep = None;
    let digest: [u8; 32] = if meta.is_symlink() {
        fs::read_link(&path).map_or_else(
            |_| unreadable(),
            |target| Sha256::digest(target.to_string_lossy().as_bytes()).into(),
        )
    } else if meta.is_dir() {
        // A submodule or a nested repository.
        fingerprint(&path).map_or_else(
            |_| unreadable(),
            |inner| Sha256::digest(inner.as_bytes()).into(),
        )
    } else if is_private(&path) {
        by_stamp(stamp)
    } else if let Some((_, digest)) = cache.get(&path).filter(|(known, _)| *known == stamp) {
        *digest
    } else {
        let mut hasher = Sha256::new();
        match File::open(&path).and_then(|mut file| io::copy(&mut file, &mut hasher)) {
            Ok(_) => {
                // A file written this instant could change again without a new mtime.
                let settled = modified
                    .elapsed()
                    .is_ok_and(|age| age > Duration::from_millis(50));
                keep = settled.then_some(stamp);
                hasher.finalize().into()
            }
            // Held open exclusively by another program.
            Err(_) => by_stamp(stamp),
        }
    };
    Some(Seen { path, digest, keep })
}

fn by_stamp((size, modified): Stamp) -> [u8; 32] {
    let nanos = modified
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    Sha256::digest(format!("stamp {size} {nanos}")).into()
}
