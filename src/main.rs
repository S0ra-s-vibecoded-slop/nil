#![warn(clippy::pedantic)]
use std::{
    collections::HashSet, env::args_os, ffi::OsString, path::Path,
    process::ExitCode,
};

use crate::{
    args::{append_yes, plain_args, with_args},
    cli::{Command, GlobalOpts},
    output::write_stdout,
    pkg::Package,
    transaction::run_install_transaction,
};

mod args;
mod cli;
mod colors;
mod elevate;
mod error;
mod fzf;
mod output;
mod pkg;
mod plan;
mod plist;
mod prefetch;
mod preview;
mod preview_cache;
mod progress;
mod scratch;
mod sizes;
mod transaction;
mod xbps;

pub use error::{NilError, Res};

use colors::{RED, RESET};

#[derive(Clone, Copy)]
enum InstallMode {
    Normal,
    Devel,
    Force,
}

fn main() -> ExitCode {
    use std::io::IsTerminal;

    let raw_args = args_os().skip(1).collect::<Vec<_>>();
    let parsed = cli::parse_args(&raw_args);
    let color_stderr = if let Ok(parsed) = &parsed {
        parsed.opts.color.enabled(std::io::stderr().is_terminal())
    } else {
        let args = raw_args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        cli::scan_color_mode(&args).enabled(std::io::stderr().is_terminal())
    };
    let result = match parsed {
        Ok(parsed) => {
            let color_stdout =
                parsed.opts.color.enabled(std::io::stdout().is_terminal());
            let cli::Parsed { command, opts } = parsed;

            dispatch(command, &opts, color_stdout)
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
        InstallMode::Devel => devel_targets(&selected),
    };
    let mut flags = Vec::new();
    if matches!(mode, InstallMode::Force) {
        flags.push("-f".to_string());
    }
    append_yes(&mut flags, opts.yes);
    run_install_transaction(&flags, &selected, opts, color)
}

/// `devinstall` installs the selection and its -devel siblings. The version
/// belongs to the selected package, so the -devel name is built from the
/// package name alone: `foo-1.0_1` becomes `foo-1.0_1` and `foo-devel`.
fn devel_targets(selected: &[String]) -> Vec<String> {
    let mut targets = Vec::with_capacity(selected.len() * 2);
    for pkgver in selected {
        targets.push(pkgver.clone());
        let name = xbps::split_pkgver(pkgver)
            .map_or(pkgver.as_str(), |(name, _)| name);
        let devel = format!("{name}-devel");
        if !targets.contains(&devel) {
            targets.push(devel);
        }
    }
    targets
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
    run_install_transaction(&flags, &[], opts, color)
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

fn what_provides(file: String, opts: &GlobalOpts) -> Res<()> {
    if elevate::find_in_path("xlocate").is_none() {
        return Err(NilError::usage(
            "xlocate not found in PATH\n\
             Install xtools and run `xlocate -S` to build its database, or \
             try: nil remotesearchfile <file>",
        ));
    }
    xbps::run("xlocate", &[file], opts.verbose)
}

fn relay(subcommand: &str, args: &[OsString], opts: &GlobalOpts) -> Res<()> {
    let program = format!("xbps-{subcommand}");
    let Some(path) = elevate::find_in_path(&program) else {
        return Err(NilError::usage(format!(
            "unknown xbps subcommand '{subcommand}': '{program}' not found in PATH"
        )));
    };
    // The relay execs xbps as it is, so a root caller mutates through it just
    // as through any other subcommand. Reading ones need no guard.
    if needs_root_guard(subcommand) {
        elevate::root_guard()?;
    }
    if opts.verbose {
        let shown = args
            .iter()
            .map(|arg| arg.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        eprintln!("[nil] running: {program} {shown}");
    }
    relay_exec(&path, &program, args)
}

/// xbps subcommands that only read, so running nil as root through them harms
/// nothing. Everything else is guarded, an unknown one included.
fn needs_root_guard(subcommand: &str) -> bool {
    !matches!(subcommand, "query" | "dgraph" | "checkvers" | "uhelper")
}

fn relay_exec(path: &Path, program: &str, args: &[OsString]) -> Res<()> {
    use std::os::unix::process::CommandExt;

    let err = std::process::Command::new(path).args(args).exec();
    Err(NilError::xbps(format!("failed to exec {program}: {err}")))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reading_subcommands_skip_the_root_guard() {
        for subcommand in ["query", "dgraph", "checkvers", "uhelper"] {
            assert!(!needs_root_guard(subcommand), "{subcommand}");
        }
        for subcommand in ["remove", "install", "rindex", "wobble"] {
            assert!(needs_root_guard(subcommand), "{subcommand}");
        }
    }

    #[test]
    fn devinstall_adds_devel_without_touching_the_version() {
        let selected = vec!["foo-1.0_1".to_string(), "bar-2_1".to_string()];
        assert_eq!(
            devel_targets(&selected),
            vec![
                "foo-1.0_1".to_string(),
                "foo-devel".to_string(),
                "bar-2_1".to_string(),
                "bar-devel".to_string(),
            ]
        );
    }

    #[test]
    fn devinstall_keeps_a_selection_that_is_already_devel() {
        let selected = vec!["foo-devel-1.0_1".to_string()];
        assert_eq!(
            devel_targets(&selected),
            vec!["foo-devel-1.0_1".to_string(), "foo-devel-devel".to_string()]
        );
    }
}
