//! ZIP unpacking to the user's cache directory (not the temp dir, which is often RAM on Linux).

use std::fs::{self, File, TryLockError};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Bigger archives are unpacked only after the user confirms.
pub const ASK_ABOVE: u64 = 300 * 1024 * 1024;

/// An unpacked archive; the files are removed when this is dropped.
pub struct Unpacked {
    dir: PathBuf,
    /// Held while in use, so another instance does not clean the directory away.
    lock: Option<File>,
    pub root: PathBuf,
}

impl Drop for Unpacked {
    fn drop(&mut self) {
        // Windows cannot delete an open file.
        self.lock = None;
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub fn cache_dir() -> PathBuf {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Caches"))
    } else {
        var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("servercraft")
}

/// The bigger of the ZIP file itself and what it declares to unpack to.
pub fn size(path: &Path) -> Result<u64, String> {
    let mut archive = open(path)?;
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i).map_err(|e| format!("vadný ZIP: {e}"))?;
        total = total.saturating_add(entry.size());
    }
    Ok(total.max(fs::metadata(path).map_err(|e| e.to_string())?.len()))
}

fn open(path: &Path) -> Result<zip::ZipArchive<File>, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    zip::ZipArchive::new(file).map_err(|e| format!("vadný ZIP: {e}"))
}

pub fn unpack(path: &Path, cache: &Path) -> Result<Unpacked, String> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let mut archive = open(path)?;
    let io_err = |e: io::Error| format!("rozbalení selhalo: {e}");
    let dir = cache.join(format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let site = dir.join("site");
    fs::create_dir_all(&site).map_err(io_err)?;
    // Built first, so every error below removes what was written.
    let mut out = Unpacked { dir: dir.clone(), lock: None, root: site.clone() };
    let lock = File::create(dir.join("lock")).map_err(io_err)?;
    lock.lock().map_err(io_err)?;
    out.lock = Some(lock);

    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| format!("vadný ZIP: {e}"))?;
        let Some(name) = entry.enclosed_name() else { return Err("ZIP obsahuje nebezpečnou cestu.".into()) };
        // Symlinks could point anywhere on the disk.
        if entry.is_symlink() {
            continue;
        }
        let target = site.join(name);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(io_err)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(io_err)?;
        }
        // Never write more than the archive declared (the user agreed to that size).
        let declared = entry.size();
        let written = io::copy(&mut entry.take(declared.saturating_add(1)), &mut File::create(&target).map_err(io_err)?).map_err(io_err)?;
        if written > declared {
            return Err("vadný ZIP: soubor je větší, než uvádí".into());
        }
    }

    // A ZIP holding a single top-level folder is served from inside that folder.
    let top: Vec<_> = fs::read_dir(&site).map_err(io_err)?.filter_map(Result::ok).map(|e| e.path()).collect();
    if let [only] = top.as_slice()
        && only.is_dir()
    {
        out.root = only.clone();
    }
    Ok(out)
}

/// Removes leftovers of instances that were killed.
pub fn clean(cache: &Path) {
    for entry in fs::read_dir(cache).into_iter().flatten().flatten() {
        let Ok(lock) = File::open(entry.path().join("lock")) else { continue };
        match lock.try_lock() {
            Ok(()) => {
                drop(lock);
                let _ = fs::remove_dir_all(entry.path());
            }
            Err(TryLockError::WouldBlock | TryLockError::Error(_)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make(name: &str, entries: &[(&str, &str)]) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("servercraft-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.zip");
        let mut w = zip::ZipWriter::new(File::create(&path).unwrap());
        for (name, body) in entries {
            w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(body.as_bytes()).unwrap();
        }
        w.finish().unwrap();
        (dir, path)
    }

    #[test]
    fn unpacks_strips_top_folder_and_cleans_up() {
        let (dir, path) = make("ok", &[("web/index.html", "HOME"), ("web/images/a.txt", "A")]);
        let cache = dir.join("cache");
        let site = unpack(&path, &cache).unwrap();
        assert_eq!(fs::read_to_string(site.root.join("index.html")).unwrap(), "HOME");
        assert!(site.root.ends_with("web"));
        clean(&cache);
        assert!(site.root.exists(), "a locked directory must survive");
        let kept = site.root.clone();
        drop(site);
        assert!(!kept.exists());
        assert!(size(&path).unwrap() >= 5);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refuses_paths_leaving_the_directory() {
        let (dir, path) = make("slip", &[("../evil.txt", "x")]);
        let cache = dir.join("cache");
        assert!(unpack(&path, &cache).is_err());
        assert!(!cache.join("evil.txt").exists());
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }
}
