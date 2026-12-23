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
mod deps;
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

            deps::check(&command, &opts, color_stderr)
                .and_then(|()| dispatch(command, &opts, color_stdout))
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
        Command::InstallAll => install_all(opts, color, InstallMode::Normal),
        Command::Preview { package } => {
            preview_package(&package, color, opts.verbose)
        }
        Command::Browse { terms } => {
            install(&terms, InstallMode::Normal, opts, color)
        }
        Command::Install { terms } => {
            install_or_named(&terms, InstallMode::Normal, opts, color)
        }
        Command::DevInstall { terms } => {
            install_or_named(&terms, InstallMode::Devel, opts, color)
        }
        Command::ForceInstall { terms } => {
            install_or_named(&terms, InstallMode::Force, opts, color)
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

/// Searches and picks, then installs: what `nil <term>` and `nil` do.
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

/// `nil install a b c` names its packages, so there is nothing to search or
/// pick: xbps resolves them and installs. With nothing named there is nothing
/// to resolve either, so the command browses everything like bare `nil`. The
/// `-devel` expansion has nothing to work from in that case, and `nil di`
/// installs the selection as it is.
fn install_or_named(
    terms: &[String],
    mode: InstallMode,
    opts: &GlobalOpts,
    color: bool,
) -> Res<()> {
    if terms.is_empty() {
        let mode = match mode {
            InstallMode::Devel => InstallMode::Normal,
            mode => mode,
        };
        return install_all(opts, color, mode);
    }
    install_named(terms, mode, opts, color)
}

/// The names as given, through the same transaction as a selection: dry run,
/// confirmation, prefetch, re-check. xbps matches an exact pkgname or pkgver
/// and does no substring matching, so a typo is its error rather than a short
/// list. Run `nil` to browse.
fn install_named(
    terms: &[String],
    mode: InstallMode,
    opts: &GlobalOpts,
    color: bool,
) -> Res<()> {
    elevate::root_guard()?;
    let targets = match mode {
        InstallMode::Devel => devel_targets_named(terms),
        _ => terms.to_vec(),
    };
    let mut flags = Vec::new();
    if matches!(mode, InstallMode::Force) {
        flags.push("-f".to_string());
    }
    append_yes(&mut flags, opts.yes);
    run_install_transaction(&flags, &targets, opts, color)
}

fn install_all(opts: &GlobalOpts, color: bool, mode: InstallMode) -> Res<()> {
    elevate::root_guard()?;
    let packages = xbps::search("")?;
    select_and_install(&packages, mode, opts, color)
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

/// `devinstall` installs the selection and its -devel siblings. The values
/// come from the picker, so each is a full pkgver whose version never holds
/// a dash — xbps splits them the same way — and the -devel name is built
/// from the package name alone: `foo-1.0_1` becomes `foo-1.0_1` and
/// `foo-devel`.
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

/// The terms named on the command line are names as typed, not pkgvers, so
/// the -devel sibling is the term itself with `-devel` appended: `nil di
/// foo-bar` asks for `foo-bar` and `foo-bar-devel`. A versioned term is the
/// operator's own doing, and xbps's not-found is the answer to it.
fn devel_targets_named(terms: &[String]) -> Vec<String> {
    let mut targets = Vec::with_capacity(terms.len() * 2);
    for term in terms {
        targets.push(term.clone());
        let devel = format!("{term}-devel");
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
    // No elevation and no root guard here: the relay execs xbps as it is, so
    // nil neither runs sudo for the caller nor has an opinion on their uid.
    // The guard belongs to run_elevated, the only place nil reaches for sudo.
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
    use std::path::PathBuf;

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

    #[test]
    fn devinstall_of_a_bare_name_pins_no_version() {
        // `nil di sl` names a package rather than picking one, so the -devel
        // sibling is the bare name and resolves to whatever is current.
        assert_eq!(
            devel_targets_named(&["sl".to_string()]),
            vec!["sl".to_string(), "sl-devel".to_string()]
        );
    }

    #[test]
    fn devinstall_of_a_hyphenated_bare_name_keeps_its_whole_name() {
        // The dashes of a name are not versions: `nil di foo-bar` asks for
        // foo-bar and foo-bar-devel, not foo and foo-devel.
        assert_eq!(
            devel_targets_named(&["foo-bar".to_string()]),
            vec!["foo-bar".to_string(), "foo-bar-devel".to_string()]
        );
    }

    /// A named install goes to xbps with the names as given: no search, no
    /// picker, and the same transaction as a selection would have.
    #[test]
    fn a_named_install_never_searches() {
        let fake = FakeBin::new();
        let cachedir = fake.dir.join("cache");
        std::fs::create_dir(&cachedir).unwrap();

        let opts = GlobalOpts {
            yes: true,
            // Pinned, so an exported NIL_JOBS cannot disable the prefetch
            // and collapse the transaction into one combined call.
            jobs: Some(2),
            cachedir: Some(cachedir),
            ..GlobalOpts::default()
        };
        let command = Command::Install {
            terms: vec!["sl".to_string(), "vim".to_string()],
        };
        fake.with_path(|| dispatch(command, &opts, false)).unwrap();

        // One line per call, in order.
        let log = fake.log();
        let calls: Vec<&str> = log.lines().collect();
        assert!(!log.contains("query"), "{log}");
        assert_eq!(calls.first().copied(), Some("-S -y"), "{log}");
        assert!(calls.iter().any(|call| call.starts_with("-n ")), "{log}");

        let last = calls.last().copied().unwrap_or_default();
        let words: Vec<&str> = last.split(' ').collect();
        assert!(words.contains(&"sl") && words.contains(&"vim"), "{words:?}");
        assert!(words.contains(&"-y"), "{words:?}");
    }

    /// A fake `sudo`, `xbps-install`, `xbps-query` and `aria2c`, so a test can
    /// watch what nil hands to them without a system or a root.
    struct FakeBin {
        dir: PathBuf,
    }

    const SUDO: &str = "\
#!/bin/sh
[ \"$1\" = \"--\" ] && shift
exec \"$@\"
";

    /// Logs every call, then answers a dry run with one installable package.
    const XBPS_INSTALL: &str = "\
#!/bin/sh
printf '%s\\n' \"$*\" >> \"__LOG__\"
for a in \"$@\"; do
    [ \"$a\" = \"-n\" ] && { echo 'sl-5.05_1 install x86_64 https://example.org/repo 100 20000'; exit 0; }
done
exit 0
";

    /// Logs every call, and nothing else. A `query` line here is a search nil
    /// had no reason to run.
    const XBPS_QUERY: &str = "\
#!/bin/sh
printf 'query %s\\n' \"$*\" >> \"__LOG__\"
exit 0
";

    const ARIA2C: &str = "#!/bin/sh\nexit 0\n";

    impl FakeBin {
        fn new() -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!("nil-fake-{nanos}"));
            std::fs::create_dir_all(&dir).unwrap();
            let log = dir.join("log").to_string_lossy().into_owned();
            for (name, body) in [
                ("sudo", SUDO),
                ("xbps-install", XBPS_INSTALL),
                ("xbps-query", XBPS_QUERY),
                ("aria2c", ARIA2C),
            ] {
                write_script(&dir, name, &body.replace("__LOG__", &log));
            }
            Self { dir }
        }

        fn log(&self) -> String {
            std::fs::read_to_string(self.dir.join("log")).unwrap_or_default()
        }

        /// Runs `body` with this directory as the whole `PATH`, the root
        /// guard exempted, and `NIL_ELEVATE` cleared, so the fakes are what
        /// runs. A real elevator's `secure_path` would reach the system's
        /// xbps past the fake PATH, and as root the guard would trip
        /// before any fake ran.
        fn with_path<T>(&self, body: impl FnOnce() -> T) -> T {
            let path = self.dir.to_string_lossy().into_owned();
            let previous_path = std::env::var("PATH").ok();
            let previous_elevate = std::env::var_os("NIL_ELEVATE");
            let previous_root = std::env::var_os("NIL_ROOT");
            unsafe {
                std::env::set_var("PATH", &path);
                std::env::set_var("NIL_ROOT", "1");
                std::env::remove_var("NIL_ELEVATE");
            }
            let result = body();
            unsafe {
                match previous_path {
                    Some(previous) => std::env::set_var("PATH", previous),
                    None => std::env::remove_var("PATH"),
                }
                match previous_elevate {
                    Some(previous) => {
                        std::env::set_var("NIL_ELEVATE", previous);
                    }
                    None => std::env::remove_var("NIL_ELEVATE"),
                }
                match previous_root {
                    Some(previous) => std::env::set_var("NIL_ROOT", previous),
                    None => std::env::remove_var("NIL_ROOT"),
                }
            }
            result
        }
    }

    impl Drop for FakeBin {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn write_script(dir: &Path, name: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;

        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }
}
