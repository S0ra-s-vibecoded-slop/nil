use std::{
    collections::HashSet,
    env,
    ffi::OsString,
    fmt::Write as _,
    fs::{self, File},
    path::{Path, PathBuf},
    process::{self, Stdio},
    thread,
    time::Duration,
};

use crate::{
    NilError, Res,
    cli::GlobalOpts,
    elevate,
    progress::{DownloadBar, POLL_INTERVAL_MS},
    xbps::TransactionPackage,
};

const DEFAULT_JOBS: u32 = 8;
const DEFAULT_CACHEDIR: &str = "/var/cache/xbps";
const DEFAULT_ROOTDIR: &str = "/";
const MAX_ERROR_LINES: usize = 8;
// xbps adds 512 bytes per package for its `.sig2` signature file.
const SIGNATURE_SIZE: u64 = 512;
// xbps reads its config directory first, then the system config directory,
// skipping duplicate basenames; later cachedir= assignments overwrite earlier
// ones (verified in xbps lib/conf.c).
const CONFIG_DIRS: [&str; 2] = ["/etc/xbps.d", "/usr/share/xbps.d"];

pub struct PrefetchConfig {
    pub jobs: u32,
    pub cachedir: PathBuf,
    pub rootdir: PathBuf,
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

#[derive(Debug)]
struct ConfigFile {
    basename: OsString,
    content: String,
}

fn config_paths() -> ConfigPaths {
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
    color: bool,
) -> Res<()> {
    if packages.is_empty() {
        return Ok(());
    }
    let missing = missing_packages(&config.cachedir, packages);
    if missing.is_empty() {
        crate::write_stdout(format_args!(
            "[nil] all {} packages are already cached\n",
            packages.len()
        ))?;
        return Ok(());
    }
    crate::write_stdout(format_args!(
        "[nil] prefetching {} packages (jobs={})\n",
        missing.len(),
        config.jobs
    ))?;
    if let Err(err) =
        run_aria2c(&missing, config.jobs, &config.cachedir, verbose, color)
    {
        // Some mirrors (repo-default.voidlinux.org among them) answer excess
        // concurrent connections with HTTP 429; retry the files that never
        // arrived with half the jobs, which stays under their limit.
        let still_missing = missing_packages(&config.cachedir, &missing);
        let retry_jobs = config.jobs / 2;
        if still_missing.is_empty() || retry_jobs < 1 {
            return Err(err);
        }
        let noun =
            if still_missing.len() == 1 { "package" } else { "packages" };
        crate::write_stdout(format_args!(
            "[nil] {n} {noun} still missing; retrying with -j {retry_jobs}\n",
            n = still_missing.len()
        ))?;
        run_aria2c(
            &still_missing,
            retry_jobs,
            &config.cachedir,
            verbose,
            color,
        )?;
    }
    remove_control_files(&config.cachedir, packages);
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DownloadItem {
    url: String,
    path: PathBuf,
    expected_size: u64,
}

fn run_aria2c(
    packages: &[TransactionPackage],
    jobs: u32,
    cachedir: &Path,
    verbose: bool,
    color: bool,
) -> Res<()> {
    let items = download_items(cachedir, packages);
    if items.is_empty() {
        return Ok(());
    }
    let list = TempList::new(&items)?;
    let quiet = !verbose;
    let args = aria2_args(jobs, cachedir, &list.path, quiet);
    let mut command = elevate::elevated("aria2c")?;
    command.args(&args);
    if verbose {
        eprintln!("[nil] running: aria2c {}", args.join(" "));
        let status = command.status().map_err(|err| {
            NilError::usage(format!("failed to run aria2c: {err}"))
        })?;
        if status.success() {
            return Ok(());
        }
        let code = status_code(status);
        return Err(NilError::xbps_status(
            format!("aria2c failed (exit {code}); see output above"),
            status,
        ));
    }

    let capture = CapturedOutput::new()?;
    capture.attach(&mut command)?;
    let entries = items
        .iter()
        .map(|item| (item.path.clone(), item.expected_size))
        .collect();
    let bar = DownloadBar::new(entries, crate::stderr_columns(), color);
    let mut child = command.spawn().map_err(|err| {
        NilError::usage(format!("failed to run aria2c: {err}"))
    })?;
    let status = wait_with_progress(&mut child, bar.as_ref())?;
    if status.success() {
        if let Some(bar) = &bar {
            bar.finish(true);
        }
        return Ok(());
    }
    if let Some(bar) = &bar {
        bar.finish(false);
    }
    Err(aria2_failure(status, &capture.errors()))
}

fn wait_with_progress(
    child: &mut process::Child,
    bar: Option<&DownloadBar>,
) -> Res<process::ExitStatus> {
    let interval = Duration::from_millis(POLL_INTERVAL_MS);
    loop {
        if let Some(bar) = bar {
            bar.draw();
        }
        let status = child.try_wait().map_err(|err| {
            NilError::usage(format!("failed to wait for aria2c: {err}"))
        })?;
        if let Some(status) = status {
            return Ok(status);
        }
        thread::sleep(interval);
    }
}

fn status_code(status: process::ExitStatus) -> String {
    status.code().map_or_else(|| "?".to_string(), |code| code.to_string())
}

fn aria2_failure(status: process::ExitStatus, captured: &str) -> NilError {
    let code = status_code(status);
    let detail = captured_error_detail(captured);
    let message = if detail.is_empty() {
        format!("aria2c failed (exit {code})")
    } else {
        format!("aria2c failed (exit {code}):\n{detail}")
    };
    NilError::xbps_status(message, status)
}

fn captured_error_detail(text: &str) -> String {
    let lines = error_lines(text);
    let mut detail = lines
        .iter()
        .take(MAX_ERROR_LINES)
        .map(|line| format!("  {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    if lines.len() > MAX_ERROR_LINES {
        let _ = write!(
            detail,
            "\n  ... and {} more lines",
            lines.len() - MAX_ERROR_LINES
        );
    }
    detail
}

fn error_lines(text: &str) -> Vec<&str> {
    text.split(['\n', '\r'])
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.starts_with("aria2 will resume download")
                && !line.starts_with("If there are any errors,")
        })
        .collect()
}

// xbps only skips its own download phase when both the package archive and
// its `.sig2` signature are in the cache (`xbps_remote_binpkg_exists`).
fn missing_packages(
    cachedir: &Path,
    packages: &[TransactionPackage],
) -> Vec<TransactionPackage> {
    packages
        .iter()
        .filter(|package| !package_cached(cachedir, package))
        .cloned()
        .collect()
}

fn package_cached(cachedir: &Path, package: &TransactionPackage) -> bool {
    cachedir.join(package.filename()).exists()
        && cachedir.join(package.signature_filename()).exists()
}

fn download_items(
    cachedir: &Path,
    packages: &[TransactionPackage],
) -> Vec<DownloadItem> {
    let mut items = Vec::new();
    for package in packages {
        let package_path = cachedir.join(package.filename());
        if !package_path.exists() {
            items.push(DownloadItem {
                url: package.url(),
                path: package_path,
                expected_size: package.download_size,
            });
        }
        let signature_path = cachedir.join(package.signature_filename());
        if !signature_path.exists() {
            items.push(DownloadItem {
                url: package.signature_url(),
                path: signature_path,
                expected_size: SIGNATURE_SIZE,
            });
        }
    }
    items
}

fn aria2_args(
    jobs: u32,
    cachedir: &Path,
    list: &Path,
    quiet: bool,
) -> Vec<String> {
    let mut args = vec![
        "-j".to_string(),
        jobs.to_string(),
        "-d".to_string(),
        cachedir.to_string_lossy().into_owned(),
        "-i".to_string(),
        list.to_string_lossy().into_owned(),
        "--allow-overwrite=true".to_string(),
        "--auto-file-renaming=false".to_string(),
        // Allocate as bytes arrive and bypass aria2c's 16MiB disk cache, so
        // our progress bar sees smooth file growth.
        "--file-allocation=none".to_string(),
        "--disk-cache=0".to_string(),
        "--download-result=hide".to_string(),
    ];
    if quiet {
        args.extend([
            "--summary-interval=0".to_string(),
            "--console-log-level=error".to_string(),
            "--enable-color=false".to_string(),
        ]);
    } else {
        args.extend([
            // Raw per-download progress lines for verbose mode.
            "--summary-interval=1".to_string(),
            "--console-log-level=warn".to_string(),
        ]);
    }
    args
}

struct CapturedOutput {
    path: PathBuf,
    file: File,
}

impl CapturedOutput {
    fn new() -> Res<Self> {
        let path =
            env::temp_dir().join(format!("nil-aria2-{}.log", process::id()));
        let file = File::create(&path)?;
        Ok(Self { path, file })
    }

    fn attach(&self, command: &mut process::Command) -> std::io::Result<()> {
        command.stdout(Stdio::from(self.file.try_clone()?));
        command.stderr(Stdio::from(self.file.try_clone()?));
        Ok(())
    }

    fn errors(&self) -> String {
        fs::read_to_string(&self.path).unwrap_or_default()
    }
}

impl Drop for CapturedOutput {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn remove_control_files(cachedir: &Path, packages: &[TransactionPackage]) {
    let Ok(mut command) = elevate::elevated("rm") else {
        return;
    };
    command.arg("-f");
    for package in packages {
        command.arg(cachedir.join(format!("{}.aria2", package.filename())));
        command.arg(
            cachedir.join(format!("{}.aria2", package.signature_filename())),
        );
    }
    let _ = command.status();
}

struct TempList {
    path: PathBuf,
}

impl TempList {
    fn new(items: &[DownloadItem]) -> Res<Self> {
        let path =
            env::temp_dir().join(format!("nil-prefetch-{}", process::id()));
        let mut content = String::new();
        for item in items {
            writeln!(content, "{}", item.url)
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

    #[test]
    fn quiet_aria2_suppresses_console_and_tracks_live_bytes() {
        let quiet =
            aria2_args(4, Path::new("/cache"), Path::new("/list"), true);
        let flag = |name: &str| quiet.iter().any(|arg| arg == name);
        assert!(flag("--summary-interval=0"));
        assert!(flag("--console-log-level=error"));
        assert!(flag("--enable-color=false"));
        assert!(flag("--file-allocation=none"));
        assert!(flag("--disk-cache=0"));

        let verbose =
            aria2_args(4, Path::new("/cache"), Path::new("/list"), false);
        let flag = |name: &str| verbose.iter().any(|arg| arg == name);
        assert!(flag("--summary-interval=1"));
        assert!(flag("--console-log-level=warn"));
        assert!(!flag("--enable-color=false"));
    }

    #[test]
    fn captured_errors_drop_aria2_boilerplate() {
        let text = "\n12/21 00:10:25 [ERROR] CUID#7 - Download aborted.\r\n\
Exception: errorCode=3\r\n  -> Resource not found\n\n\
aria2 will resume download if the transfer is restarted.\n\
If there are any errors, then see the log file. See '-l' option in help/man page for details.\n";
        assert_eq!(
            error_lines(text),
            vec![
                "12/21 00:10:25 [ERROR] CUID#7 - Download aborted.",
                "Exception: errorCode=3",
                "-> Resource not found",
            ]
        );
    }

    #[test]
    fn captured_errors_are_capped() {
        let text = (0..12)
            .map(|index| format!("error {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let detail = captured_error_detail(&text);
        assert!(detail.starts_with("  error 0\n"));
        assert!(detail.ends_with("  error 7\n  ... and 4 more lines"));
    }

    #[test]
    fn finds_packages_missing_from_the_cache() {
        let dir = temp_dir("missing");
        let packages = crate::xbps::parse_dry_run(
            "\
sl-5.05_1 install x86_64 https://example.org/repo 100 9469
vim-9.1_1 install x86_64 https://example.org/repo 100 9469",
        );
        fs::write(dir.join(packages[0].filename()), b"cached").unwrap();
        // Without the signature xbps would still download it itself.
        assert_eq!(missing_packages(&dir, &packages).len(), 2);
        fs::write(dir.join(packages[0].signature_filename()), b"signature")
            .unwrap();
        let missing = missing_packages(&dir, &packages);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].pkgver, "vim-9.1_1");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn downloads_only_missing_packages_and_signatures() {
        let dir = temp_dir("items");
        let packages = crate::xbps::parse_dry_run(
            "\
sl-5.05_1 install x86_64 https://example.org/repo 100 900
vim-9.1_1 install x86_64 https://example.org/repo 100 800",
        );
        fs::write(dir.join(packages[0].filename()), b"cached").unwrap();
        fs::write(dir.join(packages[1].signature_filename()), b"signature")
            .unwrap();
        let items = download_items(&dir, &packages);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].url, packages[0].signature_url());
        assert_eq!(items[0].path, dir.join(packages[0].signature_filename()));
        assert_eq!(items[0].expected_size, SIGNATURE_SIZE);
        assert_eq!(items[1].url, packages[1].url());
        assert_eq!(items[1].path, dir.join(packages[1].filename()));
        assert_eq!(items[1].expected_size, 800);
        let list = TempList::new(&items).unwrap();
        assert_eq!(
            fs::read_to_string(&list.path).unwrap(),
            format!("{}\n{}\n", items[0].url, items[1].url)
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    fn temp_dir(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};

        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = env::temp_dir().join(format!(
            "nil-prefetch-{name}-{}-{}",
            process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
