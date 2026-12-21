//! Files that cross the privilege boundary.
//!
//! The elevated aria2c reopens our request list by name, so a guessable path in
//! the shared temp dir would let any local user plant a symlink there and pick
//! what root downloads. Every file here is created with `create_new` at a name
//! carrying the pid and a nanosecond stamp, which refuses a planted entry
//! instead of following it, and lives in a per-uid `0700` directory when one can
//! be had, so nobody else can read or replace it either.

use std::{
    env,
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, Write as _},
    os::unix::fs::{
        DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt,
    },
    path::{Path, PathBuf},
    process,
    time::{SystemTime, UNIX_EPOCH},
};

/// Attempts at an unused name before giving up.
const ATTEMPTS: usize = 8;

/// An empty file only our uid can reach, removed when dropped.
pub(crate) struct Scratch {
    file: File,
    path: PathBuf,
}

impl Scratch {
    pub(crate) fn create(prefix: &str, suffix: &str) -> io::Result<Self> {
        // The private directory is the better of the two homes, not the only
        // defence: create_new is what rejects a planted file.
        let dir = private_dir("nil-tmp").unwrap_or(env::temp_dir());
        for _ in 0..ATTEMPTS {
            let path = unique(&dir, prefix, suffix);
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                // umask only clears bits, and 0600 has none left to clear.
                .mode(0o600)
                .open(&path)
            {
                Ok(file) => return Ok(Self { file, path }),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "no free file name in the scratch directory",
        ))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn write(&mut self, text: &str) -> io::Result<()> {
        self.file.write_all(text.as_bytes())
    }

    pub(crate) fn try_clone(&self) -> io::Result<File> {
        self.file.try_clone()
    }

    /// What the child wrote, for the error report.
    pub(crate) fn contents(&self) -> String {
        fs::read_to_string(&self.path).unwrap_or_default()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// A directory in the shared temp dir that only our uid can enter or plant
/// anything in. Root ignores the mode, so the elevated child still reads what we
/// wrote. `None` when the name is taken by something we cannot trust, or left
/// loose by an earlier run.
pub(crate) fn private_dir(label: &str) -> Option<PathBuf> {
    let uid = unsafe { libc::geteuid() };
    let dir = env::temp_dir().join(format!("{label}-{uid}"));
    if DirBuilder::new().mode(0o700).create(&dir).is_err() {
        // Already there from an earlier run is fine; a symlink, a file, or
        // someone else's directory is not, and chmod follows symlinks.
        let meta = fs::symlink_metadata(&dir).ok()?;
        if !meta.file_type().is_dir() || meta.uid() != uid {
            return None;
        }
    }
    let mut meta = fs::symlink_metadata(&dir).ok()?;
    if meta.mode() & 0o777 != 0o700 {
        let _ = fs::set_permissions(&dir, Permissions::from_mode(0o700));
        meta = fs::symlink_metadata(&dir).ok()?;
    }
    (meta.mode() & 0o777 == 0o700).then_some(dir)
}

fn unique(dir: &Path, prefix: &str, suffix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    dir.join(format!("{prefix}-{:x}-{nanos:x}{suffix}", process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_the_directory_is_private() {
        let mut first = Scratch::create("nil-test", ".list").unwrap();
        let second = Scratch::create("nil-test", ".list").unwrap();
        assert_ne!(first.path(), second.path());
        assert!(first.path().starts_with(env::temp_dir()));
        first.write("https://example.org/one\n").unwrap();
        assert_eq!(first.contents(), "https://example.org/one\n");

        let meta =
            fs::symlink_metadata(first.path().parent().unwrap()).unwrap();
        assert_eq!(meta.uid(), unsafe { libc::geteuid() });
        assert_eq!(meta.mode() & 0o777, 0o700);
    }

    #[test]
    fn dropping_removes_the_file() {
        let scratch = Scratch::create("nil-test", ".log").unwrap();
        let path = scratch.path().to_path_buf();
        assert!(path.is_file());
        drop(scratch);
        assert!(!path.exists());
    }

    #[test]
    fn a_directory_left_loose_is_tightened() {
        let label = "nil-tmp-loose";
        let dir = env::temp_dir()
            .join(format!("{label}-{}", unsafe { libc::geteuid() }));
        let _ = fs::create_dir_all(&dir);
        let _ = fs::set_permissions(&dir, Permissions::from_mode(0o777));
        let found = private_dir(label).expect("our own directory");
        assert_eq!(found, dir);
        assert_eq!(fs::symlink_metadata(&found).unwrap().mode() & 0o777, 0o700);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn anything_else_at_the_name_is_refused() {
        let label = "nil-tmp-file";
        let path = env::temp_dir()
            .join(format!("{label}-{}", unsafe { libc::geteuid() }));
        fs::write(&path, b"planted").unwrap();
        assert!(private_dir(label).is_none());
        let _ = fs::remove_file(&path);
    }
}
