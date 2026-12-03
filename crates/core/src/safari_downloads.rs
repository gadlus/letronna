//! Conservative observation of a shared Safari download directory.
//!
//! Safari's normal download directory is shared with the user's own activity.
//! A new file, its URL, or even a Safari quarantine agent does not establish
//! which browser action caused it. Until the driver exposes an authoritative
//! per-action download identity, this module reports candidates but never
//! moves them. It neither changes Safari settings nor creates a destination.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Names present before an action. Capture immediately before that action.
#[derive(Debug)]
pub struct Snapshot {
    directory: PathBuf,
    names: HashSet<OsString>,
}

/// New directory entries, none of which can be attributed to the action.
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub unverified: Vec<PathBuf>,
    pub reason: &'static str,
}

impl Snapshot {
    /// Record every existing entry; failure to enumerate is an error, not an
    /// empty snapshot, because that would falsely classify old files as new.
    pub fn capture(directory: &Path) -> io::Result<Self> {
        Ok(Self {
            directory: directory.to_path_buf(),
            names: names(directory)?,
        })
    }

    /// Report newly named entries since capture. This is only a candidate list:
    /// it does not prove Safari origin, completion, or action ownership. No
    /// entries are moved, including when a destination has been requested.
    pub fn report(&self) -> io::Result<Report> {
        let mut unverified: Vec<_> = names(&self.directory)?
            .difference(&self.names)
            .map(|name| self.directory.join(name))
            .collect();
        unverified.sort();
        Ok(Report {
            unverified,
            reason: "Cannot establish which action created these entries; no files were moved.",
        })
    }
}

fn names(directory: &Path) -> io::Result<HashSet<OsString>> {
    fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "safari-downloads-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    #[test]
    fn reports_new_entries_without_moving_any() {
        let dir = Temp::new();
        fs::write(dir.0.join("old"), b"old").unwrap();
        let before = Snapshot::capture(&dir.0).unwrap();
        fs::write(dir.0.join("agent-maybe.pdf"), b"one").unwrap();
        fs::write(dir.0.join("user.pdf"), b"two").unwrap();
        let report = before.report().unwrap();
        assert_eq!(report.unverified, vec![dir.0.join("agent-maybe.pdf"), dir.0.join("user.pdf")]);
        assert!(report.reason.contains("no files were moved"));
        assert_eq!(fs::read(dir.0.join("user.pdf")).unwrap(), b"two");
    }

    #[test]
    fn enumeration_errors_are_not_treated_as_empty() {
        let dir = Temp::new();
        assert!(Snapshot::capture(&dir.0.join("missing")).is_err());
        let before = Snapshot::capture(&dir.0).unwrap();
        fs::remove_dir(&dir.0).unwrap();
        assert!(before.report().is_err());
    }

    #[test]
    fn existing_name_is_not_a_new_entry() {
        let dir = Temp::new();
        fs::write(dir.0.join("existing"), b"before").unwrap();
        let before = Snapshot::capture(&dir.0).unwrap();
        fs::write(dir.0.join("existing"), b"after").unwrap();
        assert!(before.report().unwrap().unverified.is_empty());
    }
}
