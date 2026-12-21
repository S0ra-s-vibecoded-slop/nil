use std::{
    env,
    fmt::Write as _,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{self, Stdio},
    thread,
    time::Duration,
};

use crate::{
    NilError, Res, elevate,
    output::stderr_columns,
    progress::{DownloadBar, POLL_INTERVAL_MS},
    xbps::TransactionPackage,
};

use super::files::{TempList, download_items};

const MAX_ERROR_LINES: usize = 8;

pub(super) fn run_aria2c(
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
    let args = aria2_args(jobs, cachedir, list.path(), quiet);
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
    let bar = DownloadBar::new(entries, stderr_columns(), color);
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

    fn attach(&self, command: &mut process::Command) -> io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
