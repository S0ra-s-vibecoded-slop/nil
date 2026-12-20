#![warn(clippy::pedantic)]
use std::{
    collections::HashSet,
    env::args_os,
    error::Error,
    fmt,
    process::{ExitCode, ExitStatus},
};

use crate::{
    cli::{Command, GlobalOpts},
    pkg::Package,
    xbps::TransactionPackage,
};

mod cli;
mod colors;
mod elevate;
mod fzf;
mod pkg;
mod prefetch;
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

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            for line in err.message.lines() {
                eprintln!("[{RED}fatal{RESET}] {line}");
            }
            ExitCode::from(err.exit_code)
        }
    }
}

fn run() -> Res<()> {
    let args = args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let parsed = cli::parse(&args)?;
    dispatch(parsed.command, &parsed.opts)
}

fn dispatch(command: Command, opts: &GlobalOpts) -> Res<()> {
    match command {
        Command::Help => {
            print!("{}", cli::HELP);
            Ok(())
        }
        Command::Version => {
            println!("nil {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::Install { terms } => {
            install(&terms, InstallMode::Normal, opts)
        }
        Command::DevInstall { terms } => {
            install(&terms, InstallMode::Devel, opts)
        }
        Command::ForceInstall { terms } => {
            install(&terms, InstallMode::Force, opts)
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
        Command::Sync => {
            let mut args = plain_args(&["-S"]);
            append_yes(&mut args, opts.yes);
            xbps::run_elevated("xbps-install", &args, opts.verbose)
        }
        Command::Update => update(opts),
        Command::Search { terms } => search(&terms),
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

fn install(terms: &[String], mode: InstallMode, opts: &GlobalOpts) -> Res<()> {
    elevate::root_guard()?;
    let packages = collect_candidates(terms)?;
    let selected = fzf::select(&packages)?;
    if selected.is_empty() {
        println!("No operations to be done.");
        return Ok(());
    }

    let selected = match mode {
        InstallMode::Normal | InstallMode::Force => selected,
        InstallMode::Devel => {
            selected.into_iter().map(|name| format!("{name}-devel")).collect()
        }
    };
    let mut flags = plain_args(&["-S"]);
    if matches!(mode, InstallMode::Force) {
        flags.push("-f".to_string());
    }
    append_yes(&mut flags, opts.yes);
    run_install_transaction(&flags, &selected, opts)
}

fn update(opts: &GlobalOpts) -> Res<()> {
    let mut flags = plain_args(&["-Suv"]);
    append_yes(&mut flags, opts.yes);
    run_install_transaction(&flags, &[], opts)
}

fn run_install_transaction(
    flags: &[String],
    packages: &[String],
    opts: &GlobalOpts,
) -> Res<()> {
    let Some(config) = prefetch::config_if_enabled(opts) else {
        let args = concat_args(flags, packages);
        return xbps::run_elevated("xbps-install", &args, opts.verbose);
    };

    let mut sync_args = plain_args(&["-S"]);
    append_yes(&mut sync_args, opts.yes);
    xbps::run_elevated("xbps-install", &sync_args, opts.verbose)?;

    let plan = dry_run_plan(flags, packages, opts);
    if !plan.is_empty()
        && let Err(err) = prefetch::prefetch(&plan, &config, opts.verbose)
    {
        eprintln!("[nil] warning: prefetch failed: {}", err.message);
    }

    let args = concat_args(flags, packages);
    xbps::run_elevated("xbps-install", &args, opts.verbose)
}

fn dry_run_plan(
    flags: &[String],
    packages: &[String],
    opts: &GlobalOpts,
) -> Vec<TransactionPackage> {
    let mut args = plain_args(&["-n"]);
    args.extend(flags.iter().cloned());
    args.extend(packages.iter().cloned());
    match xbps::run_output("xbps-install", &args, opts.verbose) {
        Ok(output) => {
            if opts.verbose && !output.trim().is_empty() {
                eprintln!("[nil] dry-run output:\n{}", output.trim_end());
            }
            xbps::parse_dry_run(&output)
        }
        Err(err) => {
            eprintln!(
                "[nil] warning: dry-run failed, skipping prefetch: {}",
                err.message
            );
            Vec::new()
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

fn search(terms: &[String]) -> Res<()> {
    for term in terms {
        let mut packages = xbps::search(term)?;
        truncate_and_sort(&mut packages, term);
        for package in &packages {
            println!("{package}");
        }
    }
    Ok(())
}

fn repo_list(opts: &GlobalOpts) -> Res<()> {
    xbps::run("xbps-query", &plain_args(&["-L"]), opts.verbose)?;
    println!("Add a repository with: nil addrepo <pkg>");
    Ok(())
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
