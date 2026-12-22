use std::{
    collections::HashSet,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

pub(crate) const DEFAULT_ROOTDIR: &str = "/";
const CONFIG_DIRS: [&str; 2] = ["/etc/xbps.d", "/usr/share/xbps.d"];
/// xbps parses includes one level deep and ignores nested ones (lib/conf.c).
const MAX_INCLUDE_DEPTH: usize = 1;
/// glob(3) with flags of 0 does not let a wildcard match a leading dot, and
/// the glob crate would otherwise. These are the options `glob::glob` uses with
/// the dot rule restored, spelled out because `MatchOptions::new` is not const;
/// `Default` would have made the match case-insensitive as well.
const MATCH_OPTIONS: glob::MatchOptions = glob::MatchOptions {
    case_sensitive: true,
    require_literal_separator: false,
    require_literal_leading_dot: true,
};

/// A chunk of configuration in the order xbps reads its settings.
pub(crate) struct ConfigFile {
    pub(crate) content: String,
}

/// Loads `*.conf` files from `/etc/xbps.d` then `/usr/share/xbps.d`, following
/// `include=` the way xbps does: basenames seen in an earlier directory win,
/// absolute includes resolve against the rootdir in effect at that line, and
/// relative ones against the directory of the including file.
pub(crate) fn load_config_files() -> Vec<ConfigFile> {
    let dirs = CONFIG_DIRS.map(Path::new);
    load_config_dirs(&dirs)
}

fn load_config_dirs(dirs: &[&Path]) -> Vec<ConfigFile> {
    let mut loader =
        Loader { rootdir: PathBuf::from(DEFAULT_ROOTDIR), ..Loader::default() };
    for dir in dirs {
        loader.load_dir(dir);
    }
    loader.files
}

#[derive(Default)]
struct Loader {
    files: Vec<ConfigFile>,
    seen: HashSet<OsString>,
    rootdir: PathBuf,
}

impl Loader {
    fn load_dir(&mut self, dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut entries = entries.filter_map(Result::ok).collect::<Vec<_>>();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name();
            if !name.to_string_lossy().ends_with(".conf") {
                continue;
            }
            if !self.seen.insert(name) {
                continue;
            }
            self.load_file(&entry.path(), 0);
        }
    }

    /// Appends the file's own settings and those of the files it includes,
    /// keeping xbps's line order.
    fn load_file(&mut self, path: &Path, depth: usize) {
        let Ok(content) = fs::read_to_string(path) else {
            return;
        };
        let dir = path.parent().unwrap_or(Path::new("/"));
        let mut pending = String::new();
        for line in content.lines() {
            match parse_config_line(line) {
                Some(("rootdir", value)) if !value.is_empty() => {
                    self.rootdir = PathBuf::from(value);
                    push_line(&mut pending, line);
                }
                Some(("include", value))
                    if !value.is_empty() && depth < MAX_INCLUDE_DEPTH =>
                {
                    self.push(&pending);
                    pending.clear();
                    self.load_include(dir, value, depth + 1);
                }
                _ => push_line(&mut pending, line),
            }
        }
        self.push(&pending);
    }

    fn load_include(&mut self, dir: &Path, value: &str, depth: usize) {
        // xbps joins absolute include patterns with the rootdir and relative
        // ones with the directory of the file holding the include, then hands
        // the result to glob(3) with flags of 0: a pattern reads every file it
        // matches, and one that matches nothing is not an error.
        //
        // The glob crate is not glob(3), and the differences are known. A
        // wildcard does not match a leading dot in either, which
        // require_literal_leading_dot restores. `**` is the one left: the
        // crate reads it as recursive, while glob(3) treats it as an ordinary
        // `*`, so `inc/**/*.conf` reaches every level below `inc` here and one
        // level there. No conf on a Void system uses it, and the two agree on
        // every other pattern.
        let base = match value.strip_prefix('/') {
            Some(rest) => self.rootdir.join(rest),
            None => dir.join(value),
        };
        let pattern = base.to_string_lossy();
        let Ok(paths) = glob::glob_with(&pattern, MATCH_OPTIONS) else {
            self.load_file(&base, depth);
            return;
        };
        for path in paths.filter_map(Result::ok) {
            self.load_file(&path, depth);
        }
    }

    fn push(&mut self, content: &str) {
        if content.is_empty() {
            return;
        }
        self.files.push(ConfigFile { content: content.to_string() });
    }
}

fn push_line(pending: &mut String, line: &str) {
    pending.push_str(line);
    pending.push('\n');
}

pub(crate) fn parse_config_line(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_root(name: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "nil-conf-{name}-{}-{}",
            process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, name: &str, content: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(name), content).unwrap();
    }

    fn load(dirs: &[&Path]) -> String {
        load_config_dirs(dirs)
            .into_iter()
            .map(|file| file.content)
            .collect::<String>()
    }

    #[test]
    fn follows_relative_includes_and_skips_duplicate_basenames() {
        let root = temp_root("relative");
        let etc = root.join("etc");
        let share = root.join("share");
        write(&etc, "00.conf", "include=local.conf\nrootdir=/mnt\n");
        write(&etc, "local.conf", "cachedir=/local/cache\n");
        write(&etc, "20.conf", "cachedir=/etc/cache\n");
        write(&share, "00.conf", "cachedir=/share/cache\n");
        write(&share, "10.conf", "repository=https://example.org\n");

        let text = load(&[etc.as_path(), share.as_path()]);
        assert!(text.contains("cachedir=/local/cache"));
        assert!(text.contains("cachedir=/etc/cache"));
        assert!(text.contains("repository=https://example.org"));
        // The /etc basename wins over the one in /usr/share.
        assert!(!text.contains("/share/cache"));
        // Included lines are read where the include appears, so the local
        // cache line precedes the rest of the including file.
        let lines = text.lines().collect::<Vec<_>>();
        let local = lines.iter().position(|line| line.contains("/local/cache"));
        let rest = lines.iter().position(|line| line.contains("rootdir=/mnt"));
        assert!(local.unwrap() < rest.unwrap());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn resolves_absolute_includes_against_rootdir() {
        let root = temp_root("absolute");
        let etc = root.join("etc");
        let mnt = root.join("mnt");
        write(
            &etc,
            "00.conf",
            &format!("rootdir={}\ninclude=/etc/local.conf\n", mnt.display()),
        );
        write(&mnt.join("etc"), "local.conf", "cachedir=/mnt/cache\n");

        let text = load(&[etc.as_path()]);
        assert!(text.contains("cachedir=/mnt/cache"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn ignores_nested_includes() {
        let root = temp_root("nested");
        let etc = root.join("etc");
        // The included files live in a subdirectory, so the directory scan
        // cannot pick them up on its own.
        write(&etc, "00.conf", "include=inc/one.conf\n");
        write(&etc.join("inc"), "one.conf", "include=two.conf\n");
        write(&etc.join("inc"), "two.conf", "cachedir=/deep/cache\n");

        // one.conf is parsed, but the include inside it is not.
        let text = load(&[etc.as_path()]);
        assert!(text.contains("include=two.conf"));
        assert!(!text.contains("cachedir=/deep/cache"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn expands_include_patterns_and_tolerates_a_nomatch() {
        let root = temp_root("glob");
        let etc = root.join("etc");
        // The included files live in a subdirectory, so the directory scan
        // cannot pick them up on its own.
        write(&etc, "00.conf", "include=inc/*.conf\n");
        write(&etc.join("inc"), "b.conf", "cachedir=/b/cache\n");
        write(&etc.join("inc"), "a.conf", "cachedir=/a/cache\n");
        write(&etc.join("inc"), "skip.txt", "cachedir=/txt/cache\n");
        // glob(3) with flags of 0 does not match a leading dot with a
        // wildcard, and neither should nil.
        write(&etc.join("inc"), ".hidden.conf", "cachedir=/dot/cache\n");
        write(&etc, "10.conf", "include=inc/none.conf\nrootdir=/mnt\n");

        let text = load(&[etc.as_path()]);
        assert!(text.contains("cachedir=/a/cache"));
        assert!(text.contains("cachedir=/b/cache"));
        // Only .conf files match, and a pattern that matches nothing is quiet.
        assert!(!text.contains("/txt/cache"));
        assert!(!text.contains("/dot/cache"), "{text}");
        assert!(text.contains("rootdir=/mnt"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn parses_cachedir_config_line() {
        assert_eq!(
            parse_config_line("cachedir=/tmp/cache"),
            Some(("cachedir", "/tmp/cache"))
        );
        assert_eq!(
            parse_config_line("  rootdir = /mnt  "),
            Some(("rootdir", "/mnt"))
        );
        assert_eq!(parse_config_line("#cachedir=/nope"), None);
        assert_eq!(parse_config_line(""), None);
        assert_eq!(parse_config_line("invalid"), None);
    }
}
