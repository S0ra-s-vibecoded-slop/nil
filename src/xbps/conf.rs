use std::{ffi::OsString, fs, path::Path};

pub(crate) const DEFAULT_ROOTDIR: &str = "/";
const CONFIG_DIRS: [&str; 2] = ["/etc/xbps.d", "/usr/share/xbps.d"];

pub(crate) struct ConfigFile {
    pub(crate) basename: OsString,
    pub(crate) content: String,
}

/// Loads `*.conf` files from `/etc/xbps.d` then `/usr/share/xbps.d`, sorted by
/// basename. Callers skip duplicate basenames, matching xbps config precedence.
pub(crate) fn load_config_files() -> Vec<ConfigFile> {
    CONFIG_DIRS.into_iter().map(Path::new).flat_map(read_config_dir).collect()
}

fn read_config_dir(dir: &Path) -> Vec<ConfigFile> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".conf"))
        .collect::<Vec<_>>();
    paths.sort_by_key(fs::DirEntry::file_name);
    paths
        .into_iter()
        .filter_map(|entry| {
            let content = fs::read_to_string(entry.path()).ok()?;
            Some(ConfigFile { basename: entry.file_name(), content })
        })
        .collect()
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
