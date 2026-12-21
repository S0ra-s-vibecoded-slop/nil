use std::{
    collections::HashMap,
    fmt::{self, Display},
    process::{Command, ExitStatus},
};

use crate::{NilError, Res, elevate, pkg::Package};

/// Transaction actions that xbps dry-runs can report for a package we would
/// download; anything else (remove, configure, ...) is skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Install,
    Update,
    Reinstall,
    Downgrade,
}

impl Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let word = match self {
            Self::Install => "install",
            Self::Update => "update",
            Self::Reinstall => "reinstall",
            Self::Downgrade => "downgrade",
        };
        f.write_str(word)
    }
}

fn parse_action(word: &str) -> Option<Action> {
    match word {
        "install" => Some(Action::Install),
        "update" => Some(Action::Update),
        "reinstall" => Some(Action::Reinstall),
        "downgrade" => Some(Action::Downgrade),
        _ => None,
    }
}

/// Splits a pkgver into pkgname and version at the last dash, the same rule
/// xbps applies in `xbps_pkg_version` (strrchr).
#[must_use]
pub fn split_pkgver(pkgver: &str) -> Option<(&str, &str)> {
    pkgver.rsplit_once('-')
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransactionPackage {
    pub pkgver: String,
    pub action: Action,
    pub arch: String,
    pub repo: String,
    pub installed_size: u64,
    pub download_size: u64,
}

impl TransactionPackage {
    pub fn url(&self) -> String {
        let repo = self.repo.trim_end_matches('/');
        format!("{repo}/{}.{}.xbps", self.pkgver, self.arch)
    }

    pub fn filename(&self) -> String {
        format!("{}.{}.xbps", self.pkgver, self.arch)
    }

    pub fn signature_filename(&self) -> String {
        format!("{}.sig2", self.filename())
    }

    pub fn signature_url(&self) -> String {
        format!("{}.sig2", self.url())
    }
}

pub fn parse_dry_run(output: &str) -> Vec<TransactionPackage> {
    output.lines().filter_map(parse_dry_run_line).collect()
}

fn parse_dry_run_line(line: &str) -> Option<TransactionPackage> {
    let fields = line.split_whitespace().collect::<Vec<_>>();
    let [pkgver, action, arch, repo, installed_size, download_size] =
        fields.as_slice()
    else {
        return None;
    };
    let action = parse_action(action)?;
    if !(repo.starts_with("http://") || repo.starts_with("https://")) {
        return None;
    }
    Some(TransactionPackage {
        pkgver: (*pkgver).to_string(),
        action,
        arch: (*arch).to_string(),
        repo: (*repo).to_string(),
        installed_size: installed_size.parse().unwrap_or(0),
        download_size: download_size.parse().unwrap_or(0),
    })
}

/// Maps pkgname to the installed version using `xbps-query -l`
/// ("ii <pkgver> <description>" lines); an empty map when it fails, so the
/// transaction table just shows "-" for the installed column.
#[must_use]
pub fn installed_versions(verbose: bool) -> HashMap<String, String> {
    let args = vec!["-l".to_string()];
    match run_output("xbps-query", &args, verbose) {
        Ok(output) => parse_installed(&output),
        Err(err) => {
            eprintln!(
                "[nil] warning: cannot read installed versions: {}",
                err.message
            );
            HashMap::new()
        }
    }
}

fn parse_installed(output: &str) -> HashMap<String, String> {
    let mut versions = HashMap::new();
    for line in output.lines() {
        let Some(pkgver) = line.split_whitespace().nth(1) else {
            continue;
        };
        if let Some((name, version)) = split_pkgver(pkgver) {
            versions.insert(name.to_string(), version.to_string());
        }
    }
    versions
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
        assert_eq!(packages[0].action, Action::Install);
        assert_eq!(packages[0].installed_size, 36429);
        assert_eq!(packages[0].download_size, 9469);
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
        assert_eq!(packages[0].action, Action::Update);
        assert_eq!(packages[1].action, Action::Reinstall);
        assert_eq!(packages[0].installed_size, 10);
        assert_eq!(packages[1].installed_size, 30);
        assert_eq!(packages[1].download_size, 40);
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

    #[test]
    fn splits_pkgver_at_the_last_dash() {
        assert_eq!(
            split_pkgver("libgomp-32bit-14.2.1+20250405_4"),
            Some(("libgomp-32bit", "14.2.1+20250405_4"))
        );
        assert_eq!(split_pkgver("sl-5.05_1"), Some(("sl", "5.05_1")));
        assert_eq!(split_pkgver("nodash"), None);
    }

    #[test]
    fn parses_installed_list_lines() {
        let output = "\
ii  7zip-26.06_1                     File archiver with high compression
ii  libgomp-32bit-14.2.1+20250405_4  GCC support library
hr  broken-1.0_1                     Half removed";
        let versions = parse_installed(output);
        assert_eq!(versions.get("7zip").map(String::as_str), Some("26.06_1"));
        assert_eq!(
            versions.get("libgomp-32bit").map(String::as_str),
            Some("14.2.1+20250405_4")
        );
        assert_eq!(versions.len(), 3);
    }
}
