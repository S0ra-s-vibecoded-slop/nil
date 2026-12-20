use std::{
    collections::HashSet,
    env,
    ffi::OsString,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    process,
};

use crate::{
    NilError, Res, cli::GlobalOpts, elevate, xbps::TransactionPackage,
};

const DEFAULT_JOBS: u32 = 8;
const DEFAULT_CACHEDIR: &str = "/var/cache/xbps";
// xbps reads its config directory first, then the system config directory,
// skipping duplicate basenames; later cachedir= assignments overwrite earlier
// ones (verified in xbps lib/conf.c).
const CONFIG_DIRS: [&str; 2] = ["/etc/xbps.d", "/usr/share/xbps.d"];

pub struct PrefetchConfig {
    pub jobs: u32,
    pub cachedir: PathBuf,
}

pub fn config_if_enabled(opts: &GlobalOpts) -> Option<PrefetchConfig> {
    if opts.no_prefetch {
        return None;
    }
    let jobs = resolve_jobs(opts.jobs);
    if jobs <= 1 {
        return None;
    }
    elevate::find_in_path("aria2c")?;
    Some(PrefetchConfig {
        jobs,
        cachedir: resolve_cachedir(opts.cachedir.as_deref()),
    })
}

pub fn resolve_jobs(flag: Option<u32>) -> u32 {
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

pub fn resolve_cachedir(flag: Option<&Path>) -> PathBuf {
    if let Some(dir) = flag {
        return dir.to_path_buf();
    }
    if let Some(value) =
        env::var_os("NIL_CACHEDIR").filter(|value| !value.is_empty())
    {
        return PathBuf::from(value);
    }
    cachedir_from_config().unwrap_or_else(|| PathBuf::from(DEFAULT_CACHEDIR))
}

#[derive(Debug)]
struct ConfigFile {
    basename: OsString,
    content: String,
}

fn cachedir_from_config() -> Option<PathBuf> {
    let files = CONFIG_DIRS
        .map(Path::new)
        .iter()
        .flat_map(|dir| read_config_dir(dir))
        .collect::<Vec<_>>();
    resolve_config_files(&files)
}

fn read_config_dir(dir: &Path) -> Vec<ConfigFile> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".conf"))
        .collect::<Vec<_>>();
    paths.sort_by_key(std::fs::DirEntry::file_name);
    paths
        .into_iter()
        .filter_map(|entry| {
            let content = fs::read_to_string(entry.path()).ok()?;
            Some(ConfigFile { basename: entry.file_name(), content })
        })
        .collect()
}

fn resolve_config_files(files: &[ConfigFile]) -> Option<PathBuf> {
    let mut seen = HashSet::new();
    let mut rootdir = PathBuf::from("/");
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

    cachedir.map(|value| {
        let path = PathBuf::from(value);
        if path.is_absolute() { path } else { rootdir.join(path) }
    })
}

fn parse_config_line(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.trim()))
}

pub fn prefetch(
    packages: &[TransactionPackage],
    config: &PrefetchConfig,
    verbose: bool,
) -> Res<()> {
    if packages.is_empty() {
        return Ok(());
    }
    crate::write_stdout(format_args!(
        "[nil] prefetching {} packages (jobs={})\n",
        packages.len(),
        config.jobs
    ))?;
    let list = TempList::new(packages)?;
    let args = aria2_args(config.jobs, &config.cachedir, &list.path);
    let mut command = elevate::elevated("aria2c")?;
    command.args(&args);
    if verbose {
        eprintln!("[nil] running: aria2c {}", args.join(" "));
    }
    // Keep aria2c's stdio attached: it prints per-download progress and, on
    // failure, the reason (404s, permission problems) which we would otherwise
    // swallow.
    let status = command.status().map_err(|err| {
        NilError::usage(format!("failed to run aria2c: {err}"))
    })?;
    if !status.success() {
        let code = status
            .code()
            .map_or_else(|| "?".to_string(), |code| code.to_string());
        return Err(NilError::xbps_status(
            format!("aria2c failed (exit {code}); see output above"),
            status,
        ));
    }
    remove_control_files(&config.cachedir, packages);
    Ok(())
}

fn aria2_args(jobs: u32, cachedir: &Path, list: &Path) -> Vec<String> {
    vec![
        "-j".to_string(),
        jobs.to_string(),
        "-d".to_string(),
        cachedir.to_string_lossy().into_owned(),
        "-i".to_string(),
        list.to_string_lossy().into_owned(),
        "--allow-overwrite=true".to_string(),
        "--auto-file-renaming=false".to_string(),
        // Periodic per-download progress lines; the final results table is
        // redundant with them and long for big transactions.
        "--summary-interval=1".to_string(),
        "--console-log-level=warn".to_string(),
        "--download-result=hide".to_string(),
    ]
}

fn remove_control_files(cachedir: &Path, packages: &[TransactionPackage]) {
    let Ok(mut command) = elevate::elevated("rm") else {
        return;
    };
    command.arg("-f");
    for package in packages {
        command.arg(cachedir.join(format!("{}.aria2", package.filename())));
    }
    let _ = command.status();
}

struct TempList {
    path: PathBuf,
}

impl TempList {
    fn new(packages: &[TransactionPackage]) -> Res<Self> {
        let path =
            env::temp_dir().join(format!("nil-prefetch-{}", process::id()));
        let mut content = String::new();
        for package in packages {
            writeln!(content, "{}", package.url())
                .expect("writing to String cannot fail");
        }
        if let Err(err) = fs::write(&path, content) {
            let _ = fs::remove_file(&path);
            return Err(err.into());
        }
        Ok(Self { path })
    }
}

impl Drop for TempList {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_file(name: &str, content: &str) -> ConfigFile {
        ConfigFile { basename: name.into(), content: content.to_string() }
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

    #[test]
    fn later_config_value_wins() {
        let files = vec![
            config_file("00.conf", "cachedir=/etc/cache"),
            config_file("10.conf", "cachedir=/share/cache"),
        ];
        assert_eq!(
            resolve_config_files(&files),
            Some(PathBuf::from("/share/cache"))
        );
    }

    #[test]
    fn duplicate_basename_is_skipped() {
        let files = vec![
            config_file("00.conf", "cachedir=/etc/cache"),
            config_file("00.conf", "cachedir=/share/cache"),
        ];
        assert_eq!(
            resolve_config_files(&files),
            Some(PathBuf::from("/etc/cache"))
        );
    }

    #[test]
    fn relative_cachedir_uses_rootdir() {
        let files = vec![config_file(
            "xbps.conf",
            "rootdir=/mnt/root\ncachedir=var/cache/xbps",
        )];
        assert_eq!(
            resolve_config_files(&files),
            Some(PathBuf::from("/mnt/root/var/cache/xbps"))
        );
    }

    #[test]
    fn missing_cachedir_returns_none() {
        let files = vec![config_file("xbps.conf", "repository=https://x\n")];
        assert_eq!(resolve_config_files(&files), None);
    }
}
