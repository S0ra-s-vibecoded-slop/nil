#![warn(clippy::pedantic)]
use std::{
    collections::{HashMap, HashSet},
    env::args_os,
    error::Error,
    fmt,
    process::{ExitCode, ExitStatus},
    time::{Duration, Instant},
};

use crate::{
    cli::{Command, GlobalOpts},
    pkg::Package,
    xbps::{Action, TransactionPackage},
};

mod cli;
mod colors;
mod elevate;
mod fzf;
mod pkg;
mod plan;
mod plist;
mod prefetch;
mod preview;
mod preview_cache;
mod progress;
mod sizes;
mod xbps;

use colors::{RED, RESET};

#[derive(Debug)]
pub struct NilError {
    pub exit_code: u8,
    pub message: String,
}

impl NilError {
    pub fn usage(message: impl Into<String>) -> Self {
        Self { exit_code: 1, message: message.into() }
    }

    pub fn root_guard(message: impl Into<String>) -> Self {
        Self { exit_code: 2, message: message.into() }
    }

    pub fn xbps(message: impl Into<String>) -> Self {
        Self { exit_code: 3, message: message.into() }
    }

    pub fn xbps_status(message: impl Into<String>, status: ExitStatus) -> Self {
        let exit_code = status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .filter(|&code| code != 0)
            .unwrap_or(3);
        Self { exit_code, message: message.into() }
    }

    #[must_use]
    pub fn broken_pipe() -> Self {
        Self { exit_code: 0, message: String::new() }
    }

    #[must_use]
    pub fn is_broken_pipe(&self) -> bool {
        self.exit_code == 0
    }
}

impl fmt::Display for NilError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for NilError {}

impl From<std::io::Error> for NilError {
    fn from(err: std::io::Error) -> Self {
        Self::usage(err.to_string())
    }
}

impl From<std::string::FromUtf8Error> for NilError {
    fn from(err: std::string::FromUtf8Error) -> Self {
        Self::xbps(err.to_string())
    }
}

pub type Res<T> = Result<T, NilError>;

#[derive(Clone, Copy)]
enum InstallMode {
    Normal,
    Devel,
    Force,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TransactionKind {
    Install,
    Update,
}

fn main() -> ExitCode {
    use std::io::IsTerminal;

    let args = args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let parsed = cli::parse(&args);
    let color_stderr = match &parsed {
        Ok(parsed) => {
            parsed.opts.color.enabled(std::io::stderr().is_terminal())
        }
        Err(_) => {
            cli::scan_color_mode(&args).enabled(std::io::stderr().is_terminal())
        }
    };
    let result = match parsed {
        Ok(parsed) => {
            let color_stdout =
                parsed.opts.color.enabled(std::io::stdout().is_terminal());
            run(parsed, color_stdout)
        }
        Err(err) => Err(err),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) if err.is_broken_pipe() => ExitCode::SUCCESS,
        Err(err) => {
            for line in err.message.lines() {
                if color_stderr {
                    eprintln!("[{RED}fatal{RESET}] {line}");
                } else {
                    eprintln!("[fatal] {line}");
                }
            }
            ExitCode::from(err.exit_code)
        }
    }
}

fn run(parsed: cli::Parsed, color: bool) -> Res<()> {
    let cli::Parsed { command, opts } = parsed;
    dispatch(command, &opts, color)
}

fn dispatch(command: Command, opts: &GlobalOpts, color: bool) -> Res<()> {
    match command {
        Command::Help => {
            write_stdout(format_args!("{}", cli::render_help(color)))
        }
        Command::Version => {
            write_stdout(format_args!("nil {}\n", env!("CARGO_PKG_VERSION")))
        }
        Command::InstallAll => install_all(opts, color),
        Command::Preview { package } => {
            preview_package(&package, color, opts.verbose)
        }
        Command::Install { terms } => {
            install(&terms, InstallMode::Normal, opts, color)
        }
        Command::DevInstall { terms } => {
            install(&terms, InstallMode::Devel, opts, color)
        }
        Command::ForceInstall { terms } => {
            install(&terms, InstallMode::Force, opts, color)
        }
        Command::Remove { packages } => xbps::run_elevated(
            "xbps-remove",
            &with_args(&["-v"], packages),
            opts.verbose,
        ),
        Command::RemoveRecursive { packages } => xbps::run_elevated(
            "xbps-remove",
            &with_args(&["-v", "-R"], packages),
            opts.verbose,
        ),
        Command::Autoremove => xbps::run_elevated(
            "xbps-remove",
            &plain_args(&["-v", "-o"]),
            opts.verbose,
        ),
        Command::Cleanup => xbps::run_elevated(
            "xbps-remove",
            &plain_args(&["-v", "-O"]),
            opts.verbose,
        ),
        Command::Reconfigure { packages } => xbps::run_elevated(
            "xbps-reconfigure",
            &with_args(&["-v"], packages),
            opts.verbose,
        ),
        Command::Sync => sync(opts),
        Command::Update => update(opts, color),
        Command::Search { terms } => search(&terms, color),
        Command::SearchFile { file } => xbps::run(
            "xbps-query",
            &with_args(&["-o"], [format!("*/{file}")]),
            opts.verbose,
        ),
        Command::RemoteSearchFile { file } => xbps::run(
            "xbps-query",
            &with_args(&["-R", "-o"], [format!("*/{file}")]),
            opts.verbose,
        ),
        Command::Info { packages } => xbps::run(
            "xbps-query",
            &with_args(&["-v", "-R"], packages),
            opts.verbose,
        ),
        Command::List => {
            xbps::run("xbps-query", &plain_args(&["-l"]), opts.verbose)
        }
        Command::FileList { package } => xbps::run(
            "xbps-query",
            &with_args(&["-R", "-f"], [package]),
            opts.verbose,
        ),
        Command::Deps { package } => xbps::run(
            "xbps-query",
            &with_args(&["-R", "-x"], [package]),
            opts.verbose,
        ),
        Command::Reverse { package } => xbps::run(
            "xbps-query",
            &with_args(&["-R", "-X"], [package]),
            opts.verbose,
        ),
        Command::RepoList => repo_list(opts),
        Command::AddRepo { package } => add_repo(package, opts),
        Command::ListAlternatives => {
            xbps::run("xbps-alternatives", &plain_args(&["-l"]), opts.verbose)
        }
        Command::SetAlternative { package } => xbps::run_elevated(
            "xbps-alternatives",
            &with_args(&["-s"], [package]),
            opts.verbose,
        ),
        Command::WhatProvides { file } => what_provides(file, opts),
        Command::Passthrough { subcommand, args } => {
            relay(&subcommand, &args, opts)
        }
    }
}

fn install(
    terms: &[String],
    mode: InstallMode,
    opts: &GlobalOpts,
    color: bool,
) -> Res<()> {
    elevate::root_guard()?;
    let packages = collect_candidates(terms)?;
    select_and_install(&packages, mode, opts, color)
}

fn install_all(opts: &GlobalOpts, color: bool) -> Res<()> {
    elevate::root_guard()?;
    let packages = xbps::search("")?;
    select_and_install(&packages, InstallMode::Normal, opts, color)
}

fn select_and_install(
    packages: &[Package],
    mode: InstallMode,
    opts: &GlobalOpts,
    color: bool,
) -> Res<()> {
    preview_cache::prewarm(opts.verbose);
    let selected = fzf::select(packages, color)?;
    if selected.is_empty() {
        write_stdout(format_args!("No operations to be done.\n"))?;
        return Ok(());
    }

    let selected = match mode {
        InstallMode::Normal | InstallMode::Force => selected,
        InstallMode::Devel => {
            selected.into_iter().map(|name| format!("{name}-devel")).collect()
        }
    };
    let mut flags = Vec::new();
    if matches!(mode, InstallMode::Force) {
        flags.push("-f".to_string());
    }
    append_yes(&mut flags, opts.yes);
    run_install_transaction(
        &flags,
        &selected,
        opts,
        TransactionKind::Install,
        color,
    )
}

fn preview_package(package: &str, color: bool, verbose: bool) -> Res<()> {
    let output = if let Some(output) = preview_cache::lookup(package, verbose) {
        output
    } else {
        let args = with_args(&["-R", "-v"], [package.to_string()]);
        xbps::run_output("xbps-query", &args, verbose)?
    };
    let rendered = preview::render(&output, color);
    write_stdout(format_args!("{rendered}"))
}

fn sync(opts: &GlobalOpts) -> Res<()> {
    let mut args = plain_args(&["-S"]);
    append_yes(&mut args, opts.yes);
    xbps::run_elevated("xbps-install", &args, opts.verbose)?;
    preview_cache::prewarm(opts.verbose);
    Ok(())
}

fn update(opts: &GlobalOpts, color: bool) -> Res<()> {
    let mut flags = plain_args(&["-uv"]);
    append_yes(&mut flags, opts.yes);
    run_install_transaction(&flags, &[], opts, TransactionKind::Update, color)
}

fn run_install_transaction(
    flags: &[String],
    packages: &[String],
    opts: &GlobalOpts,
    kind: TransactionKind,
    color: bool,
) -> Res<()> {
    use std::io::IsTerminal;

    let Some(config) = prefetch::config_if_enabled(opts) else {
        let mut args = plain_args(&["-S"]);
        args.extend(flags.iter().cloned());
        args.extend(packages.iter().cloned());
        return xbps::run_elevated("xbps-install", &args, opts.verbose);
    };

    let mut sync_args = plain_args(&["-S"]);
    append_yes(&mut sync_args, opts.yes);
    xbps::run_elevated("xbps-install", &sync_args, opts.verbose)?;

    let Some(plan) = dry_run_plan(flags, packages, opts) else {
        let args = concat_args(flags, packages);
        return xbps::run_elevated("xbps-install", &args, opts.verbose);
    };
    if plan.packages.is_empty()
        && plan.output_empty
        && kind == TransactionKind::Update
    {
        return Ok(());
    }

    let assume_yes =
        opts.yes || plan.packages.is_empty() || !std::io::stdin().is_terminal();
    if !confirm_plan(&plan, kind, assume_yes, &config, color, opts.verbose)? {
        write_stdout(format_args!("[nil] aborted.\n"))?;
        return Ok(());
    }
    let started = Instant::now();
    if !plan.packages.is_empty() {
        let color_stderr = opts.color.enabled(std::io::stderr().is_terminal());
        match prefetch::prefetch(
            &plan.packages,
            &config,
            opts.verbose,
            color_stderr,
        ) {
            Ok(()) => {}
            Err(err) if err.is_broken_pipe() => return Err(err),
            Err(err) => {
                eprintln!("[nil] warning: prefetch failed: {}", err.message);
            }
        }
    }

    let mut final_flags = flags.to_vec();
    final_flags.push("-y".to_string());
    let args = concat_args(&final_flags, packages);
    let result = xbps::run_elevated("xbps-install", &args, opts.verbose);
    report_elapsed(started);
    result
}

fn report_elapsed(started: Instant) {
    use std::io::Write as _;

    let elapsed = started.elapsed();
    let _ = writeln!(
        std::io::stderr(),
        "[nil] elapsed: {}",
        format_elapsed(elapsed)
    );
}

fn format_elapsed(elapsed: Duration) -> String {
    format!("{:.3}s", elapsed.as_secs_f64())
}

/// Shows the dry-run transaction and asks for confirmation before the
/// aria2c prefetch stage; the final xbps-install call skips its own prompt
/// once the user has answered.
fn confirm_plan(
    plan: &DryRunPlan,
    kind: TransactionKind,
    assume_yes: bool,
    config: &prefetch::PrefetchConfig,
    color: bool,
    verbose: bool,
) -> Res<bool> {
    if assume_yes {
        return Ok(true);
    }
    let label = match kind {
        TransactionKind::Update => "updated",
        TransactionKind::Install => "installed",
    };
    write_stdout(format_args!(
        "[nil] {} packages will be {label}:\n",
        plan.packages.len()
    ))?;
    if plan.packages.is_empty() {
        // Unparseable dry-run lines: show them as they came.
        write_stdout(format_args!("{}\n", plan.output.trim_end()))?;
    } else {
        let installed =
            if plan.packages.iter().any(|p| p.action != Action::Install) {
                xbps::installed_versions(verbose)
            } else {
                HashMap::new()
            };
        let body =
            plan::render(&plan.packages, &installed, color, stdout_columns());
        write_stdout(format_args!("{body}\n"))?;
        let sizes = sizes::measure(
            &plan.packages,
            &config.cachedir,
            &config.rootdir,
            verbose,
        );
        let summary = sizes.render();
        if !summary.is_empty() {
            write_stdout(format_args!("\n{summary}\n"))?;
        }
    }
    // Prompt on stderr so it stays visible when stdout is piped.
    eprint!("[nil] proceed? [Y/n] ");
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(confirm_answer(&answer))
}

fn confirm_answer(answer: &str) -> bool {
    let answer = answer.trim().to_ascii_lowercase();
    !(answer == "n" || answer == "no")
}

// Terminal width of a stream, with xbps's get_maxcols semantics: 0 when the
// stream is not a tty, 80 when the ioctl fails.
fn stdout_columns() -> usize {
    use std::io::IsTerminal;

    if !std::io::stdout().is_terminal() {
        return 0;
    }
    columns_via_ioctl(1)
}

pub(crate) fn stderr_columns() -> usize {
    use std::io::IsTerminal;

    if !std::io::stderr().is_terminal() {
        return 0;
    }
    columns_via_ioctl(2)
}

#[cfg(unix)]
fn columns_via_ioctl(fd: i32) -> usize {
    let mut ws =
        libc::winsize { ws_row: 0, ws_col: 0, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: ioctl fills ws with the current window size of fd.
    let rc = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) };
    if rc == 0 { usize::from(ws.ws_col) } else { 80 }
}

#[cfg(not(unix))]
fn columns_via_ioctl(_fd: i32) -> usize {
    80
}

struct DryRunPlan {
    packages: Vec<TransactionPackage>,
    output: String,
    output_empty: bool,
}

fn dry_run_plan(
    flags: &[String],
    packages: &[String],
    opts: &GlobalOpts,
) -> Option<DryRunPlan> {
    let mut args = plain_args(&["-n"]);
    args.extend(flags.iter().cloned());
    args.extend(packages.iter().cloned());
    match xbps::run_output("xbps-install", &args, opts.verbose) {
        Ok(output) => {
            let output_empty = output.trim().is_empty();
            if opts.verbose && !output_empty {
                eprintln!("[nil] dry-run output:\n{}", output.trim_end());
            }
            Some(DryRunPlan {
                packages: xbps::parse_dry_run(&output),
                output: output.clone(),
                output_empty,
            })
        }
        Err(err) => {
            eprintln!(
                "[nil] warning: dry-run failed, skipping prefetch: {}",
                err.message
            );
            None
        }
    }
}

fn add_repo(package: String, opts: &GlobalOpts) -> Res<()> {
    let mut install_args = Vec::new();
    append_yes(&mut install_args, opts.yes);
    install_args.push(package);
    xbps::run_elevated("xbps-install", &install_args, opts.verbose)?;

    let mut sync_args = plain_args(&["-S"]);
    append_yes(&mut sync_args, opts.yes);
    xbps::run_elevated("xbps-install", &sync_args, opts.verbose)
}

fn search(terms: &[String], color: bool) -> Res<()> {
    for term in terms {
        let mut packages = xbps::search(term)?;
        truncate_and_sort(&mut packages, term);
        for package in &packages {
            write_stdout(format_args!("{}\n", package.render(color)))?;
        }
    }
    Ok(())
}

fn repo_list(opts: &GlobalOpts) -> Res<()> {
    xbps::run("xbps-query", &plain_args(&["-L"]), opts.verbose)?;
    write_stdout(format_args!("Add a repository with: nil addrepo <pkg>\n"))
}

pub(crate) fn write_stdout(args: fmt::Arguments<'_>) -> Res<()> {
    use std::io::{ErrorKind, Write};

    let mut stdout = std::io::stdout().lock();
    stdout.write_fmt(args).and_then(|()| stdout.flush()).map_err(|err| {
        if err.kind() == ErrorKind::BrokenPipe {
            NilError::broken_pipe()
        } else {
            NilError::usage(format!("failed to write to stdout: {err}"))
        }
    })
}

fn what_provides(file: String, opts: &GlobalOpts) -> Res<()> {
    if elevate::find_in_path("xlocate").is_none() {
        return Err(NilError::usage(
            "xlocate not found in PATH\nInstall plocate, or try: nil remotesearchfile <file>",
        ));
    }
    xbps::run("xlocate", &[file], opts.verbose)
}

fn relay(subcommand: &str, args: &[String], opts: &GlobalOpts) -> Res<()> {
    let program = format!("xbps-{subcommand}");
    let Some(path) = elevate::find_in_path(&program) else {
        return Err(NilError::usage(format!(
            "unknown xbps subcommand '{subcommand}': '{program}' not found in PATH"
        )));
    };
    if opts.verbose {
        eprintln!("[nil] running: {program} {}", args.join(" "));
    }
    relay_exec(&path, &program, args)
}

#[cfg(unix)]
fn relay_exec(
    path: &std::path::Path,
    program: &str,
    args: &[String],
) -> Res<()> {
    use std::os::unix::process::CommandExt;

    let err = std::process::Command::new(path).args(args).exec();
    Err(NilError::xbps(format!("failed to exec {program}: {err}")))
}

#[cfg(not(unix))]
fn relay_exec(
    path: &std::path::Path,
    program: &str,
    args: &[String],
) -> Res<()> {
    let status = std::process::Command::new(path).args(args).status()?;
    if status.success() {
        return Ok(());
    }
    Err(NilError::xbps_status(format!("{program} failed"), status))
}

fn collect_candidates(terms: &[String]) -> Res<Vec<Package>> {
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    for term in terms {
        let mut packages = xbps::search(term)?;
        if packages.is_empty() {
            return Err(NilError::usage(format!("no packages matched {term}")));
        }
        truncate_and_sort(&mut packages, term);
        for package in packages {
            if seen.insert(package.name.clone()) {
                candidates.push(package);
            }
        }
    }
    Ok(candidates)
}

fn truncate_and_sort(packages: &mut Vec<Package>, term: &str) {
    packages.truncate(100);
    pkg::sort_matches(packages, term);
}

fn plain_args(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_string()).collect()
}

fn with_args(
    prefix: &[&str],
    rest: impl IntoIterator<Item = String>,
) -> Vec<String> {
    let mut args = plain_args(prefix);
    args.extend(rest);
    args
}

fn concat_args(prefix: &[String], rest: &[String]) -> Vec<String> {
    let mut args = prefix.to_vec();
    args.extend(rest.iter().cloned());
    args
}

fn append_yes(args: &mut Vec<String>, yes: bool) {
    if yes {
        args.push("-y".to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_elapsed_seconds_with_millisecond_precision() {
        assert_eq!(format_elapsed(Duration::from_millis(1234)), "1.234s");
        assert_eq!(format_elapsed(Duration::from_millis(5)), "0.005s");
    }

    #[test]
    fn confirm_answers_default_to_yes() {
        assert!(confirm_answer(""));
        assert!(confirm_answer("\n"));
        assert!(confirm_answer("Y"));
        assert!(confirm_answer(" yes "));
        assert!(confirm_answer("huh?"));
        assert!(!confirm_answer("n"));
        assert!(!confirm_answer("NO\n"));
    }
}
