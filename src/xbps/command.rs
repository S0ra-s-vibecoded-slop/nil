use std::{
    ffi::OsStr,
    os::unix::process::ExitStatusExt,
    process::{Command, ExitStatus},
};

use crate::{NilError, Res, elevate, pkg::Package};

pub fn search(term: &str) -> Res<Vec<Package>> {
    let output = Command::new("xbps-query").args(["-Rs", term]).output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        let message = if detail.is_empty() {
            format!("xbps-query -Rs {term} failed")
        } else {
            format!("xbps-query -Rs {term} failed: {detail}")
        };
        return Err(NilError::xbps_status(message, output.status));
    }

    let stdout = String::from_utf8(output.stdout)?;
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(Package::new)
        .collect()
}

/// Arguments are `AsRef<OsStr>` rather than `String` so a path that no UTF-8
/// conversion survives — a cachedir, say — reaches the child unchanged.
pub fn run(
    program: &str,
    args: &[impl AsRef<OsStr>],
    verbose: bool,
) -> Res<()> {
    let mut command = Command::new(program);
    command.args(args);
    if verbose {
        print_command(program, args);
    }
    run_command(command, program, true)
}

pub fn run_elevated(
    program: &str,
    args: &[impl AsRef<OsStr>],
    verbose: bool,
) -> Res<()> {
    elevate::root_guard()?;
    let mut command = elevate::elevated(program)?;
    command.args(args);
    if verbose {
        print_command(program, args);
    }
    run_command(command, program, false)
}

pub fn run_output(
    program: &str,
    args: &[impl AsRef<OsStr>],
    verbose: bool,
) -> Res<String> {
    let mut command = Command::new(program);
    command.args(args);
    if verbose {
        print_command(program, args);
    }
    let output = command.output().map_err(|err| {
        NilError::usage(format!("failed to run {program}: {err}"))
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        let message = if detail.is_empty() {
            format!("{program} failed")
        } else {
            format!("{program} failed: {detail}")
        };
        return Err(NilError::xbps_status(message, output.status));
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn print_command(program: &str, args: &[impl AsRef<OsStr>]) {
    if args.is_empty() {
        eprintln!("[nil] running: {program}");
    } else {
        let shown = args
            .iter()
            .map(|arg| arg.as_ref().to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        eprintln!("[nil] running: {program} {shown}");
    }
}

fn run_command(
    mut command: Command,
    program: &str,
    read_only: bool,
) -> Res<()> {
    let status = command.status().map_err(|err| {
        NilError::usage(format!("failed to run {program}: {err}"))
    })?;
    ensure_success(program, status, read_only)
}

/// A read-only command killed by SIGPIPE only met a closed pipe, as in
/// `nil list | head`, which is a success. A mutating one died halfway through
/// its work, so the transaction is unknown and worth reporting.
fn ensure_success(
    program: &str,
    status: ExitStatus,
    read_only: bool,
) -> Res<()> {
    if status.success() || (read_only && is_sigpipe(status)) {
        return Ok(());
    }
    Err(NilError::xbps_status(
        format!("{program} failed{}", signal_note(status)),
        status,
    ))
}

fn is_sigpipe(status: ExitStatus) -> bool {
    status.signal() == Some(libc::SIGPIPE)
}

/// " (signal 13)" when the child died from a signal instead of exiting.
fn signal_note(status: ExitStatus) -> String {
    status
        .signal()
        .map_or(String::new(), |signal| format!(" (signal {signal})"))
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    #[test]
    fn a_broken_pipe_is_only_success_for_a_reading_command() {
        let status = ExitStatus::from_raw(libc::SIGPIPE);
        assert!(is_sigpipe(status));
        assert!(ensure_success("xbps-query", status, true).is_ok());

        let err = ensure_success("xbps-install", status, false).unwrap_err();
        assert_eq!(err.exit_code, 3);
        assert_eq!(err.message, "xbps-install failed (signal 13)");
    }

    #[test]
    fn a_real_failure_keeps_its_exit_code() {
        let status = ExitStatus::from_raw(7 << 8);
        let err = ensure_success("xbps-remove", status, true).unwrap_err();
        assert_eq!(err.exit_code, 7);
        assert_eq!(err.message, "xbps-remove failed");
    }
}
