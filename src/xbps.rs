use std::process::{Command, ExitStatus};

use crate::{NilError, Res, elevate, pkg::Package};

#[derive(Debug, PartialEq, Eq)]
pub struct TransactionPackage {
    pub pkgver: String,
    pub arch: String,
    pub repo: String,
}

impl TransactionPackage {
    pub fn url(&self) -> String {
        let repo = self.repo.trim_end_matches('/');
        format!("{repo}/{}.{}.xbps", self.pkgver, self.arch)
    }

    pub fn filename(&self) -> String {
        format!("{}.{}.xbps", self.pkgver, self.arch)
    }
}

pub fn parse_dry_run(output: &str) -> Vec<TransactionPackage> {
    output.lines().filter_map(parse_dry_run_line).collect()
}

fn parse_dry_run_line(line: &str) -> Option<TransactionPackage> {
    let fields = line.split_whitespace().collect::<Vec<_>>();
    let [pkgver, action, arch, repo, _size, _download_size] = fields.as_slice()
    else {
        return None;
    };
    if !matches!(*action, "install" | "update" | "reinstall" | "downgrade") {
        return None;
    }
    if !(repo.starts_with("http://") || repo.starts_with("https://")) {
        return None;
    }
    Some(TransactionPackage {
        pkgver: (*pkgver).to_string(),
        arch: (*arch).to_string(),
        repo: (*repo).to_string(),
    })
}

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

pub fn run(program: &str, args: &[String], verbose: bool) -> Res<()> {
    let mut command = Command::new(program);
    command.args(args);
    if verbose {
        print_command(program, args);
    }
    run_command(command, program)
}

pub fn run_elevated(program: &str, args: &[String], verbose: bool) -> Res<()> {
    elevate::root_guard()?;
    let mut command = elevate::elevated(program)?;
    command.args(args);
    if verbose {
        print_command(program, args);
    }
    run_command(command, program)
}

pub fn run_output(
    program: &str,
    args: &[String],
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

fn print_command(program: &str, args: &[String]) {
    if args.is_empty() {
        eprintln!("[nil] running: {program}");
    } else {
        eprintln!("[nil] running: {program} {}", args.join(" "));
    }
}

fn run_command(mut command: Command, program: &str) -> Res<()> {
    let status = command.status().map_err(|err| {
        NilError::usage(format!("failed to run {program}: {err}"))
    })?;
    ensure_success(program, status)
}

fn ensure_success(program: &str, status: ExitStatus) -> Res<()> {
    if status.success() || is_sigpipe(status) {
        return Ok(());
    }
    Err(NilError::xbps_status(format!("{program} failed"), status))
}

#[cfg(unix)]
fn is_sigpipe(status: ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;

    status.signal() == Some(libc::SIGPIPE)
}

#[cfg(not(unix))]
fn is_sigpipe(_status: ExitStatus) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTALL_LINE: &str = "sl-5.05_1 install x86_64 \
https://void.voidbr.org/voidlinux/current 36429 9469";

    #[test]
    fn parses_install_line() {
        let packages = parse_dry_run(INSTALL_LINE);
        assert_eq!(packages.len(), 1);
        assert_eq!(
            packages[0].url(),
            "https://void.voidbr.org/voidlinux/current/sl-5.05_1.x86_64.xbps"
        );
        assert_eq!(packages[0].filename(), "sl-5.05_1.x86_64.xbps");
    }

    #[test]
    fn parses_update_and_reinstall_lines() {
        let output = "\
bash-5.3_2 update x86_64 https://example.org/repo 10 20
vim-9.1_1 reinstall x86_64 https://example.org/repo/ 30 40";
        let packages = parse_dry_run(output);
        assert_eq!(packages.len(), 2);
        assert_eq!(
            packages[0].url(),
            "https://example.org/repo/bash-5.3_2.x86_64.xbps"
        );
        assert_eq!(
            packages[1].url(),
            "https://example.org/repo/vim-9.1_1.x86_64.xbps"
        );
    }

    #[test]
    fn skips_unknown_actions_and_bad_lines() {
        let output = "\
foo-1.0_1 remove x86_64 https://example.org/repo 10 20
foo-1.0_1 configure x86_64 https://example.org/repo 10 20
foo-1.0_1 install x86_64 file:///local/repo 10 20
garbage
bar-1.0_1 install x86_64 https://example.org/repo 10 20 extra";
        assert_eq!(parse_dry_run(output), Vec::<TransactionPackage>::new());
    }
}
