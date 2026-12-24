//! The server doesn't need to be root. The launcher starts as root (Docker's
//! default), makes sure the files are reachable, and then goes on as the
//! ordinary user Unraid's shares belong to (nobody:users, 99:100; PUID and
//! PGID choose another, PUID=0 stays root).
//!
//! The first time, everything is looked at before anything changes: files
//! this container made as root are handed over, and when a folder would be
//! out of reach the server stays root and says why, rather than failing.

use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sqlx::Connection;

use crate::Config;

/// Set for the server when it had to stay root: the reason.
pub const WHY_ROOT: &str = "PALANTIRI_WHY_ROOT";

/// Who the files were handed over to, in <data>/rights.json.
#[derive(Serialize, Deserialize, PartialEq, Clone, Copy, Debug)]
struct Who {
    uid: u32,
    gid: u32,
}

const READ: u32 = 4;
const WRITE: u32 = 2;
const ENTER: u32 = 1;

/// May `who` (also in `groups`) do `want` with something of this owner and mode?
fn may(who: Who, groups: &BTreeSet<u32>, owner: Who, mode: u32, want: u32) -> bool {
    let bits = if owner.uid == who.uid {
        mode >> 6
    } else if owner.gid == who.gid || groups.contains(&owner.gid) {
        mode >> 3
    } else {
        mode
    };
    bits & want == want
}

#[derive(Default)]
struct Look {
    /// Belongs to root: made by this container (or by hand).
    roots: Vec<PathBuf>,
    /// Out of reach for the ordinary user, with whose it is.
    blocked: Vec<(PathBuf, u32)>,
}

/// Looks through a media folder. Root's things count as reachable: they
/// are handed over.
fn look(dir: &Path, who: Who, groups: &BTreeSet<u32>, deep: bool, out: &mut Look) {
    let walk = walkdir::WalkDir::new(dir).max_depth(if deep { usize::MAX } else { 0 });
    for e in walk.into_iter().filter_map(Result::ok) {
        let Ok(m) = e.metadata() else { continue };
        let owner = Who { uid: m.uid(), gid: m.gid() };
        let want = if m.is_dir() {
            READ | WRITE | ENTER
        } else if m.is_file() {
            READ
        } else {
            continue;
        };
        if owner.uid == 0 {
            // Reachable already (a mount's own top folder, say): leave it.
            if !may(who, groups, owner, m.mode(), want) || (deep && e.depth() > 0) {
                out.roots.push(e.into_path());
            }
        } else if !may(who, groups, owner, m.mode(), want) {
            out.blocked.push((e.into_path(), owner.uid));
        }
    }
}

/// A folder mounted read-only (or not there) needs no write access.
fn writable_for_root(p: &Path) -> bool {
    std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0)
}

/// Where the server changes files besides its own folder.
async fn media(config: &Config) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = config.movie_dirs.iter().chain(&config.show_dirs).cloned().collect();
    if let Some(bin) = &config.recycle_dir {
        // Made when it is first needed, so the folder it goes in counts.
        dirs.extend(if bin.exists() { Some(bin.clone()) } else { bin.parent().map(Path::to_path_buf) });
    }
    let db = config.data_dir.join("palantiri.db");
    if db.exists() {
        let opts = sqlx::sqlite::SqliteConnectOptions::new().filename(&db).busy_timeout(std::time::Duration::from_secs(10));
        if let Ok(mut c) = sqlx::SqliteConnection::connect_with(&opts).await {
            let more: Vec<(String,)> = sqlx::query_as("SELECT path FROM libraries WHERE enabled = 1").fetch_all(&mut c).await.unwrap_or_default();
            dirs.extend(more.into_iter().map(|r| PathBuf::from(r.0)));
            let _ = c.close().await;
        }
    }
    dirs.sort();
    dirs.dedup();
    // Not a folder inside one that is looked through anyway.
    let all = dirs.clone();
    dirs.retain(|d| !all.iter().any(|o| o != d && d.starts_with(o)) && writable_for_root(d));
    dirs
}

/// The groups the graphics card belongs to.
fn card_groups(dir: &Path) -> BTreeSet<u32> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| !m.is_dir() && may(Who { uid: u32::MAX, gid: u32::MAX }, &BTreeSet::from([m.gid()]), Who { uid: m.uid(), gid: m.gid() }, m.mode(), READ | WRITE))
        .map(|m| m.gid())
        .collect()
}

fn wanted() -> Who {
    let n = |k: &str, d| std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d);
    Who { uid: n("PUID", 99), gid: n("PGID", 100) }
}

/// Goes on without root. Err: why it has to stay root (nothing changed).
pub async fn step_down(config: &Config) -> Result<(), String> {
    if unsafe { libc::geteuid() } != 0 {
        return Ok(());
    }
    let who = wanted();
    if who.uid == 0 {
        return Err("PUID is 0".into());
    }
    let mark = config.data_dir.join("rights.json");
    let before: Option<Who> = crate::launcher::read(&mark);
    let groups = card_groups(Path::new("/dev/dri"));
    let mut found = Look::default();
    let dirs = media(config).await;
    for d in &dirs {
        look(d, who, &groups, before != Some(who), &mut found);
    }
    if let Some((p, owner)) = found.blocked.first() {
        return Err(format!(
            "{} file{} or folder{} (such as {}) belong to user {owner} and would be out of reach. Setting PUID to {owner} in the container's settings may help",
            found.blocked.len(),
            if found.blocked.len() == 1 { "" } else { "s" },
            if found.blocked.len() == 1 { "" } else { "s" },
            p.display()
        ));
    }
    let give = |p: &Path| std::os::unix::fs::lchown(p, Some(who.uid), Some(who.gid));
    for p in &found.roots {
        give(p).map_err(|e| format!("{} can't be handed over: {e}", p.display()))?;
    }
    // Its own folder: whatever root or the user before made there.
    std::fs::create_dir_all(&config.data_dir).map_err(|e| format!("{}: {e}", config.data_dir.display()))?;
    for e in walkdir::WalkDir::new(&config.data_dir).into_iter().filter_map(Result::ok) {
        let Ok(m) = e.metadata() else { continue };
        if m.uid() != who.uid && (m.uid() == 0 || before.is_some_and(|b| b.uid == m.uid())) {
            give(e.path()).map_err(|x| format!("{} can't be handed over: {x}", e.path().display()))?;
        }
    }
    let mut top = Look::default();
    look(&config.data_dir, who, &groups, false, &mut top);
    if !top.blocked.is_empty() || !top.roots.is_empty() {
        return Err(format!("the server's own folder {} would be out of reach", config.data_dir.display()));
    }
    if !found.roots.is_empty() {
        tracing::info!("{} files and folders made as root now belong to {}:{}", found.roots.len(), who.uid, who.gid);
    }
    crate::launcher::write(&mark, &who).map_err(|e| format!("{}: {e}", mark.display()))?;
    let _ = give(&mark);
    // Groups first: without root they can't be changed any more. (glibc
    // does this for every thread.)
    let list: Vec<libc::gid_t> = std::iter::once(who.gid).chain(groups).collect();
    unsafe {
        if libc::setgroups(list.len(), list.as_ptr()) != 0 || libc::setgid(who.gid) != 0 || libc::setuid(who.uid) != 0 {
            // Half done is worse than not started.
            if libc::geteuid() != 0 || libc::getegid() != 0 {
                panic!("could not become user {}: {}", who.uid, std::io::Error::last_os_error());
            }
            return Err(format!("could not become user {}: {}", who.uid, std::io::Error::last_os_error()));
        }
    }
    tracing::info!("running as user {} and group {}", who.uid, who.gid);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOBODY: Who = Who { uid: 99, gid: 100 };

    #[test]
    fn who_may_what() {
        let none = BTreeSet::new();
        let o = |uid, gid| Who { uid, gid };
        assert!(may(NOBODY, &none, o(99, 0), 0o700, READ | WRITE | ENTER));
        assert!(!may(NOBODY, &none, o(1000, 1000), 0o755, WRITE));
        assert!(may(NOBODY, &none, o(1000, 100), 0o775, WRITE));
        assert!(may(NOBODY, &none, o(1000, 1000), 0o777, WRITE));
        // The owner's own bits count, even when others may more.
        assert!(!may(NOBODY, &none, o(99, 100), 0o077, READ));
        assert!(may(NOBODY, &BTreeSet::from([18]), o(0, 18), 0o660, READ | WRITE));
    }

    #[test]
    fn finds_what_is_out_of_reach() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let film = tmp.path().join("Film (2020)");
        std::fs::create_dir(&film).unwrap();
        std::fs::write(film.join("a.mkv"), "x").unwrap();
        std::fs::set_permissions(&film, PermissionsExt::from_mode(0o755)).unwrap();
        let mine = std::fs::metadata(&film).unwrap().uid();
        let mut l = Look::default();
        look(tmp.path(), Who { uid: mine + 1, gid: 65_000 }, &BTreeSet::new(), true, &mut l);
        if mine == 0 {
            assert!(l.blocked.is_empty() && l.roots.len() == 3, "{:?}", l.roots);
        } else {
            assert!(l.roots.is_empty() && !l.blocked.is_empty());
        }
    }
}
