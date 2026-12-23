use std::{env, path::PathBuf};

use crate::{
    cli::GlobalOpts,
    elevate,
    xbps::conf::{
        ConfigFile, DEFAULT_ROOTDIR, load_config_files, parse_config_line,
    },
};

const DEFAULT_JOBS: u32 = 8;
/// xbps's own default, relative to the rootdir (`XBPS_CACHE_PATH`).
const DEFAULT_CACHEDIR: &str = "var/cache/xbps";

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
    Some(PrefetchConfig {
        jobs,
        cachedir: resolve_cachedir(cachedir_override(opts), &paths),
        rootdir: paths.rootdir,
    })
}

/// The cache directory the user asked for, if any. The final xbps-install call
/// needs it too, or it would download into its own cache instead.
pub(crate) fn cachedir_override(opts: &GlobalOpts) -> Option<PathBuf> {
    opts.cachedir.clone().or_else(env_cachedir)
}

fn env_cachedir() -> Option<PathBuf> {
    env::var_os("NIL_CACHEDIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn resolve_jobs(flag: Option<u32>) -> u32 {
    match jobs_setting(flag) {
        Ok(jobs) => jobs,
        Err(value) => {
            eprintln!(
                "[nil] warning: invalid NIL_JOBS '{value}', using {DEFAULT_JOBS}"
            );
            DEFAULT_JOBS
        }
    }
}

fn jobs_setting(flag: Option<u32>) -> Result<u32, String> {
    if let Some(jobs) = flag {
        return Ok(jobs);
    }
    let Ok(value) = env::var("NIL_JOBS") else {
        return Ok(DEFAULT_JOBS);
    };
    let value = value.trim();
    if value.is_empty() {
        return Ok(DEFAULT_JOBS);
    }
    value.parse::<u32>().map_err(|_| value.to_string())
}

/// Whether a prefetch would run if aria2c were present. The preflight check
/// uses this to warn about a missing aria2c only when the command would
/// actually download with it: `--no-prefetch` and a job count of 0 or 1 switch
/// the stage off on purpose.
pub(crate) fn requested(opts: &GlobalOpts) -> bool {
    if opts.no_prefetch {
        return false;
    }
    match jobs_setting(opts.jobs) {
        Ok(jobs) => jobs > 1,
        Err(_) => DEFAULT_JOBS > 1,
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
    let mut rootdir = PathBuf::from(DEFAULT_ROOTDIR);
    let mut cachedir: Option<PathBuf> = None;

    for file in files {
        for line in file.content.lines() {
            let Some((key, value)) = parse_config_line(line) else {
                continue;
            };
            match key {
                "rootdir" if !value.is_empty() => {
                    rootdir = PathBuf::from(value);
                }
                "cachedir" if !value.is_empty() => {
                    cachedir = Some(PathBuf::from(value));
                }
                _ => {}
            }
        }
    }

    let cachedir = cachedir.map(|path| absolutize(path, &rootdir));
    ConfigPaths { rootdir, cachedir }
}

/// xbps reads a relative cachedir from under the rootdir.
fn absolutize(path: PathBuf, rootdir: &std::path::Path) -> PathBuf {
    if path.is_absolute() { path } else { rootdir.join(path) }
}

fn resolve_cachedir(
    override_dir: Option<PathBuf>,
    paths: &ConfigPaths,
) -> PathBuf {
    let dir = override_dir
        .or_else(|| paths.cachedir.clone())
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CACHEDIR));
    absolutize(dir, &paths.rootdir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_file(content: &str) -> ConfigFile {
        ConfigFile { content: content.to_string() }
    }

    #[test]
    fn later_config_value_wins() {
        let files = vec![
            config_file("cachedir=/etc/cache"),
            config_file("cachedir=/share/cache"),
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
    fn relative_cachedir_uses_rootdir() {
        let files =
            vec![config_file("rootdir=/mnt/root\ncachedir=var/cache/xbps")];
        let paths = resolve_config_files(&files);
        assert_eq!(paths.rootdir, PathBuf::from("/mnt/root"));
        assert_eq!(
            paths.cachedir,
            Some(PathBuf::from("/mnt/root/var/cache/xbps"))
        );
    }

    #[test]
    fn missing_cachedir_returns_none() {
        let files = vec![config_file("repository=https://x\n")];
        assert_eq!(resolve_config_files(&files), ConfigPaths::default());
    }

    #[test]
    fn default_cachedir_lives_under_the_rootdir() {
        let paths =
            ConfigPaths { rootdir: PathBuf::from("/mnt/root"), cachedir: None };
        assert_eq!(
            resolve_cachedir(None, &paths),
            PathBuf::from("/mnt/root/var/cache/xbps")
        );
    }

    #[test]
    fn overrides_stay_absolute_and_relative_ones_use_rootdir() {
        let paths = ConfigPaths {
            rootdir: PathBuf::from("/mnt/root"),
            cachedir: Some(PathBuf::from("/etc/cache")),
        };
        assert_eq!(
            resolve_cachedir(Some(PathBuf::from("/mnt/cache")), &paths),
            PathBuf::from("/mnt/cache")
        );
        assert_eq!(
            resolve_cachedir(Some(PathBuf::from("var/cache")), &paths),
            PathBuf::from("/mnt/root/var/cache")
        );
        assert_eq!(resolve_cachedir(None, &paths), PathBuf::from("/etc/cache"));
    }
}
