use std::{
    collections::HashSet,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Covers,
    Albums,
    Lyrics,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub covers: u64,
    pub albums: u64,
    pub lyrics: u64,
    pub audio: u64,
    pub removed: u64,
    pub errors: usize,
}

#[derive(Debug)]
pub enum Action {
    Measure,
    Clear(Option<Kind>),
    Prune(Duration, HashSet<String>),
}

impl Kind {
    fn owns(self, name: &str) -> bool {
        let key = match self {
            Self::Covers if matches!(name.len(), 40 | 64) => name,
            Self::Albums | Self::Lyrics if name.len() == 37 => {
                let Some(id) = name.strip_suffix(".json") else {
                    return false;
                };
                id
            }
            _ => return false,
        };
        key.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

impl Action {
    fn remove(
        &self,
        kind: Kind,
        name: &str,
        meta: &fs::Metadata,
        now: SystemTime,
    ) -> io::Result<bool> {
        Ok(match self {
            Self::Measure => false,
            Self::Clear(target) => target.is_none_or(|k| k == kind),
            Self::Prune(age, keep) => {
                if kind != Kind::Lyrics && keep.contains(name) {
                    return Ok(false);
                }
                let last_use = meta.modified()?.max(meta.accessed()?);
                now.duration_since(last_use)
                    .is_ok_and(|elapsed| elapsed > *age)
            }
        })
    }
}

// Checking only the leaf with symlink_metadata would still follow a linked parent.
fn directory(path: &Path) -> io::Result<Option<fs::ReadDir>> {
    let mut prefix = PathBuf::new();
    for part in path.components() {
        prefix.push(part);
        if prefix.symlink_metadata()?.is_symlink() {
            return Ok(None);
        }
    }
    fs::read_dir(path).map(Some)
}

#[derive(Default)]
struct Scanner {
    usage: Usage,
    first_error: Option<io::Error>,
}

impl Scanner {
    fn failed(&mut self, error: io::Error) {
        // Caches may not exist yet, or an entry may disappear during a scan.
        if error.kind() != io::ErrorKind::NotFound {
            self.usage.errors += 1;
            self.first_error.get_or_insert(error);
        }
    }

    fn visit(&mut self, dir: &Path, mut f: impl FnMut(&mut Self, fs::DirEntry) -> io::Result<()>) {
        let entries = match directory(dir) {
            Ok(Some(entries)) => entries,
            Ok(None) => return,
            Err(error) => return self.failed(error),
        };
        for entry in entries {
            if let Err(error) = entry.and_then(|entry| f(self, entry)) {
                self.failed(error);
            }
        }
    }

    fn audio(&mut self, cache: &Path, clear: bool) {
        let lower_hex = |key: &str| key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        self.visit(&cache.join("cache"), |scan, bucket| {
            let name = bucket.file_name();
            let Some(prefix) = name.to_str().filter(|s| s.len() == 2 && lower_hex(s)) else {
                return Ok(());
            };
            if !bucket.file_type()?.is_dir() {
                return Ok(());
            }
            scan.visit(&bucket.path(), |scan, entry| {
                let name = entry.file_name();
                let Some(key) = name.to_str().and_then(|s| s.strip_suffix(".file")) else {
                    return Ok(());
                };
                if key.len() != 40 || !key.starts_with(prefix) || !lower_hex(key) {
                    return Ok(());
                }
                let meta = entry.metadata()?;
                if meta.is_file() && meta.nlink() == 1 {
                    if clear {
                        fs::remove_file(entry.path())?;
                    } else {
                        scan.usage.audio += meta.blocks() * 512;
                    }
                }
                Ok(())
            });
            Ok(())
        });
    }
}

pub fn scan(data: &Path, cache: &Path, action: Action) -> Usage {
    let mut scan = Scanner::default();
    let now = SystemTime::now();
    for (kind, dir) in [
        (Kind::Covers, cache.join("Covers")),
        (Kind::Albums, data.join("albums")),
        (Kind::Lyrics, cache.join("Lyrics")),
    ] {
        scan.visit(&dir, |scan, entry| {
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|s| kind.owns(s)) else {
                return Ok(());
            };
            // DirEntry::metadata does not follow symlinks. Leave shared inodes alone too.
            let meta = entry.metadata()?;
            if !meta.is_file() || meta.nlink() != 1 {
                return Ok(());
            }
            let bytes = meta.blocks() * 512;
            let remaining = match kind {
                Kind::Covers => &mut scan.usage.covers,
                Kind::Albums => &mut scan.usage.albums,
                Kind::Lyrics => &mut scan.usage.lyrics,
            };
            *remaining += bytes;
            if action.remove(kind, name, &meta, now)? {
                match fs::remove_file(entry.path()) {
                    Ok(()) => scan.usage.removed += bytes,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
                *remaining -= bytes;
            }
            Ok(())
        });
    }
    scan.audio(cache, false);
    scan.usage
}

/// Only call before starting the receiver, while it has no audio files open.
pub fn clear_audio(cache: &Path) -> io::Result<()> {
    let mut scan = Scanner::default();
    scan.audio(cache, true);
    scan.first_error.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::unix::fs::symlink,
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
                "b-side-storage-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(dir: &Path, name: &str) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, [42u8; 8192]).unwrap();
        path
    }

    #[test]
    fn prune_checks_both_dates_and_protects_preloads_but_not_lyrics() {
        let root = Temp::new();
        let cache = root.0.join("cache");
        let covers = cache.join("Covers");
        let recent = write(&covers, &"a".repeat(40));
        let modified = write(&covers, &"b".repeat(40));
        let old = write(&covers, &"c".repeat(64));
        let keep = "d".repeat(40);
        let pinned = write(&covers, &keep);
        let name = format!("{}.json", "1".repeat(32));
        let album = write(&root.0.join("albums"), &name);
        let lyrics = write(&cache.join("Lyrics"), &name);
        let now = SystemTime::now();
        let then = now - Duration::from_secs(7200);
        for path in [&old, &pinned, &album, &lyrics, &recent, &modified] {
            let times = fs::FileTimes::new()
                .set_accessed(if path == &recent { now } else { then })
                .set_modified(if path == &modified { now } else { then });
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(times)
                .unwrap();
        }
        let before = scan(&root.0, &cache, Action::Measure);
        let action = Action::Prune(Duration::from_secs(3600), HashSet::from([name, keep]));
        let after = scan(&root.0, &cache, action);
        assert_eq!(after.errors, 0);
        assert_eq!(after.removed, before.covers - after.covers + before.lyrics);
        assert!(recent.exists() && modified.exists() && pinned.exists() && album.exists());
        assert!(!old.exists() && !lyrics.exists());
    }

    #[test]
    fn targeted_clear_preserves_unknown_files_and_does_not_traverse_links() {
        let root = Temp::new();
        let cache = root.0.join("cache");
        let covers = cache.join("Covers");
        let name = format!("{}.json", "c".repeat(32));
        let cover = write(&covers, &"a".repeat(40));
        let bytes = cover.metadata().unwrap().blocks() * 512;
        let lyrics = write(&cache.join("Lyrics"), &name);
        let outside = write(&root.0.join("elsewhere"), &name);
        let invalid = write(&covers, &"g".repeat(40));
        let library = write(&root.0, "library.json");
        let link = covers.join("b".repeat(64));
        symlink(&outside, &link).unwrap();
        symlink(root.0.join("elsewhere"), root.0.join("albums")).unwrap();
        let alias = root.0.join("alias");
        symlink(&cache, &alias).unwrap();
        assert_eq!(scan(&root.0, &alias, Action::Clear(None)), Usage::default());
        assert!(cover.exists() && lyrics.exists());
        let usage = scan(&root.0, &cache, Action::Clear(Some(Kind::Covers)));
        assert_eq!(usage.removed, bytes);
        assert_eq!(usage.covers, 0);
        assert!(!cover.exists() && lyrics.exists());
        scan(&root.0, &cache, Action::Clear(None));
        assert!(!lyrics.exists() && outside.exists() && link.is_symlink());
        assert!(invalid.exists() && library.exists());
    }

    #[test]
    fn only_explicit_audio_clear_removes_matching_receiver_files() {
        let root = Temp::new();
        let cache = root.0.join("cache");
        clear_audio(&cache).unwrap();
        let bucket = cache.join("cache/ab");
        let audio = write(&bucket, &format!("ab{}.file", "1".repeat(38)));
        let wrong_bucket = write(&bucket, &format!("cd{}.file", "2".repeat(38)));
        let uppercase = write(&bucket, &format!("ab{}.file", "A".repeat(38)));
        let link = bucket.join(format!("ab{}.file", "3".repeat(38)));
        symlink(&wrong_bucket, &link).unwrap();
        let usage = scan(&root.0, &cache, Action::Clear(None));
        assert_eq!(usage.audio, audio.metadata().unwrap().blocks() * 512);
        assert_eq!(usage.removed, 0);
        clear_audio(&cache).unwrap();
        assert!(!audio.exists());
        assert!(wrong_bucket.exists() && uppercase.exists() && link.is_symlink());
    }
}
