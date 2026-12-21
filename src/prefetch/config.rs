use std::{collections::HashSet, env, path::PathBuf};

use crate::{
    cli::GlobalOpts,
    elevate,
    xbps::conf::{
        ConfigFile, DEFAULT_ROOTDIR, load_config_files, parse_config_line,
    },
};

const DEFAULT_JOBS: u32 = 8;
const DEFAULT_CACHEDIR: &str = "/var/cache/xbps";

pub(crate) struct PrefetchConfig {
    pub(crate) jobs: u32,
    pub(crate) cachedir: PathBuf,
    pub(crate) rootdir: PathBuf,
}

pub(crate) fn config_if_enabled(opts: &GlobalOpts) -> Option<PrefetchConfig> {
    if opts.no_prefetch {
        return None;
    }
    let jobs = resolve_jobs(opts.jobs);
    if jobs <= 1 {
        return None;
    }
    elevate::find_in_path("aria2c")?;
    let paths = config_paths();
    let cachedir = opts
        .cachedir
        .clone()
        .or_else(env_cachedir)
        .or(paths.cachedir)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CACHEDIR));
    Some(PrefetchConfig { jobs, cachedir, rootdir: paths.rootdir })
}

fn env_cachedir() -> Option<PathBuf> {
    env::var_os("NIL_CACHEDIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn resolve_jobs(flag: Option<u32>) -> u32 {
    if let Some(jobs) = flag {
        return jobs;
    }
    let Ok(value) = env::var("NIL_JOBS") else {
        return DEFAULT_JOBS;
    };
    let value = value.trim();
    if value.is_empty() {
        return DEFAULT_JOBS;
    }
    if let Ok(jobs) = value.parse::<u32>() {
        jobs
    } else {
        eprintln!(
            "[nil] warning: invalid NIL_JOBS '{value}', using {DEFAULT_JOBS}"
        );
        DEFAULT_JOBS
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ConfigPaths {
    rootdir: PathBuf,
    cachedir: Option<PathBuf>,
}

impl Default for ConfigPaths {
    fn default() -> Self {
        Self { rootdir: PathBuf::from(DEFAULT_ROOTDIR), cachedir: None }
    }
}

fn config_paths() -> ConfigPaths {
    let files = load_config_files();
    resolve_config_files(&files)
}

fn resolve_config_files(files: &[ConfigFile]) -> ConfigPaths {
    let mut seen = HashSet::new();
    let mut rootdir = PathBuf::from(DEFAULT_ROOTDIR);
    let mut cachedir: Option<&str> = None;

    for file in files {
        if !seen.insert(file.basename.clone()) {
            continue;
        }
        for line in file.content.lines() {
            let Some((key, value)) = parse_config_line(line) else {
                continue;
            };
            match key {
                "rootdir" if !value.is_empty() => {
                    rootdir = PathBuf::from(value);
                }
                "cachedir" if !value.is_empty() => {
                    cachedir = Some(value);
                }
                _ => {}
            }
        }
    }

    let cachedir = cachedir.map(|value| {
        let path = PathBuf::from(value);
        if path.is_absolute() { path } else { rootdir.join(path) }
    });
    ConfigPaths { rootdir, cachedir }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_file(name: &str, content: &str) -> ConfigFile {
        ConfigFile { basename: name.into(), content: content.to_string() }
    }

    #[test]
    fn later_config_value_wins() {
        let files = vec![
            config_file("00.conf", "cachedir=/etc/cache"),
            config_file("10.conf", "cachedir=/share/cache"),
        ];
        assert_eq!(
            resolve_config_files(&files),
            ConfigPaths {
                rootdir: PathBuf::from("/"),
                cachedir: Some(PathBuf::from("/share/cache")),
            }
        );
    }

    #[test]
    fn duplicate_basename_is_skipped() {
        let files = vec![
            config_file("00.conf", "cachedir=/etc/cache"),
            config_file("00.conf", "cachedir=/share/cache"),
        ];
        assert_eq!(
            resolve_config_files(&files).cachedir,
            Some(PathBuf::from("/etc/cache"))
        );
    }

    #[test]
    fn relative_cachedir_uses_rootdir() {
        let files = vec![config_file(
            "xbps.conf",
            "rootdir=/mnt/root\ncachedir=var/cache/xbps",
        )];
        let paths = resolve_config_files(&files);
        assert_eq!(paths.rootdir, PathBuf::from("/mnt/root"));
        assert_eq!(
            paths.cachedir,
            Some(PathBuf::from("/mnt/root/var/cache/xbps"))
        );
    }

    #[test]
    fn missing_cachedir_returns_none() {
        let files = vec![config_file("xbps.conf", "repository=https://x\n")];
        assert_eq!(resolve_config_files(&files), ConfigPaths::default());
    }
}
