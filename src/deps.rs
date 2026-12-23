use std::env;

use crate::{
    NilError, Res,
    cli::{Command, GlobalOpts},
    colors::{BOLD, RESET, YELLOW},
    elevate::find_in_path,
    prefetch,
};

/// The xbps tools nil may run. Every one of them ships in the `xbps` package,
/// so a command that needs any of them checks all of them.
const XBPS_TOOLS: &[&str] = &[
    "xbps-install",
    "xbps-query",
    "xbps-remove",
    "xbps-reconfigure",
    "xbps-alternatives",
];

#[derive(Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the four needs are independent capabilities of a command"
)]
pub(crate) struct Needs {
    pub(crate) xbps: bool,
    pub(crate) picker: bool,
    pub(crate) elevation: bool,
    pub(crate) prefetch: bool,
}

/// What the command reaches for. Help, version, passthrough and whatprovides
/// stay out: the relay checks its own xbps tool, and xlocate is its own
/// command's dependency.
pub(crate) fn needs(command: &Command) -> Needs {
    let xbps = Needs { xbps: true, ..Needs::default() };
    match command {
        Command::Help
        | Command::Version
        | Command::Passthrough { .. }
        | Command::WhatProvides { .. } => Needs::default(),
        Command::Preview { .. }
        | Command::Search { .. }
        | Command::SearchFile { .. }
        | Command::RemoteSearchFile { .. }
        | Command::Info { .. }
        | Command::List
        | Command::FileList { .. }
        | Command::Deps { .. }
        | Command::Reverse { .. }
        | Command::RepoList
        | Command::ListAlternatives => xbps,
        Command::Remove { .. }
        | Command::RemoveRecursive { .. }
        | Command::Autoremove
        | Command::Cleanup
        | Command::Reconfigure { .. }
        | Command::SetAlternative { .. }
        | Command::Sync
        | Command::AddRepo { .. } => Needs { elevation: true, ..xbps },
        Command::Update => Needs { elevation: true, prefetch: true, ..xbps },
        Command::InstallAll | Command::Browse { .. } => {
            Needs { picker: true, elevation: true, prefetch: true, ..xbps }
        }
        Command::Install { terms }
        | Command::DevInstall { terms }
        | Command::ForceInstall { terms } => Needs {
            picker: terms.is_empty(),
            elevation: true,
            prefetch: true,
            ..xbps
        },
    }
}

/// Checks the dependencies this command needs before dispatch. Missing tools
/// are reported together, with the Void packages to install; a missing
/// `aria2c` gets a loud warning because nil still runs, only without the
/// parallel downloads it exists for.
pub(crate) fn check(
    command: &Command,
    opts: &GlobalOpts,
    color: bool,
) -> Res<()> {
    let needs = needs(command);
    let mut missing = Vec::new();
    let mut packages = Vec::new();

    if needs.xbps {
        let absent = XBPS_TOOLS
            .iter()
            .copied()
            .filter(|tool| find_in_path(tool).is_none())
            .collect::<Vec<_>>();
        if !absent.is_empty() {
            missing.push(format!("xbps tools ({})", absent.join(", ")));
            packages.push("xbps");
        }
    }
    if needs.picker && find_in_path("fzf").is_none() {
        missing.push("fzf".to_string());
        packages.push("fzf");
    }
    if needs.elevation
        && let Some(problem) = elevation_problem()
    {
        missing.push(problem);
        if env::var_os("NIL_ELEVATE").is_none() {
            packages.push("sudo");
        }
    }

    if !missing.is_empty() {
        return Err(missing_error(&missing, &packages, needs.elevation));
    }

    if needs.prefetch
        && prefetch::requested(opts)
        && find_in_path("aria2c").is_none()
    {
        eprintln!("{}", aria2_warning(color));
    }
    Ok(())
}

fn elevation_problem() -> Option<String> {
    if let Some(custom) = env::var_os("NIL_ELEVATE") {
        let text = custom.to_string_lossy();
        if text.trim().is_empty() {
            return Some("NIL_ELEVATE is set but empty".to_string());
        }
        return None;
    }
    if find_in_path("sudo").is_some() || find_in_path("doas").is_some() {
        return None;
    }
    if unsafe { libc::geteuid() } == 0 {
        return None;
    }
    Some("sudo or doas to elevate, or set NIL_ELEVATE".to_string())
}

fn missing_error(
    missing: &[String],
    packages: &[&str],
    elevation_checked: bool,
) -> NilError {
    let mut message = format!("missing dependencies: {}", missing.join(", "));
    if !packages.is_empty() {
        use std::fmt::Write as _;
        let _ = write!(
            message,
            "\nInstall on Void Linux: sudo xbps-install -S {}",
            packages.join(" ")
        );
    }
    if elevation_checked
        && missing.iter().any(|item| item.starts_with("sudo or doas"))
    {
        message.push_str(
            "\nOr set NIL_ELEVATE to the elevation command nil should use.",
        );
    }
    NilError::usage(message)
}

/// The feedback for an install without aria2c: nil still falls back to xbps's
/// own downloads, so this is a warning rather than an error.
pub(crate) fn aria2_warning(color: bool) -> String {
    const BORDER: &str = "========================================================================";
    let body = format!(
        "{BORDER}\n\
         [nil] WARNING: aria2c was not found in PATH\n\
         \x20     Parallel downloads are disabled, so nil will fall back to\n\
         \x20     xbps's normal sequential downloads.\n\
         \x20     Install it with: sudo xbps-install -S aria2\n\
         {BORDER}"
    );
    if color { format!("{YELLOW}{BOLD}{body}{RESET}") } else { body }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn informational_commands_need_nothing() {
        assert_eq!(needs(&Command::Help), Needs::default());
        assert_eq!(needs(&Command::Version), Needs::default());
        assert_eq!(
            needs(&Command::Passthrough {
                subcommand: "query".to_string(),
                args: Vec::new(),
            }),
            Needs::default()
        );
        assert_eq!(
            needs(&Command::WhatProvides { file: "sl".to_string() }),
            Needs::default()
        );
    }

    #[test]
    fn read_only_commands_need_only_xbps() {
        assert_eq!(
            needs(&Command::List),
            Needs { xbps: true, ..Needs::default() }
        );
        assert_eq!(
            needs(&Command::Search { terms: vec!["vim".to_string()] }),
            Needs { xbps: true, ..Needs::default() }
        );
    }

    #[test]
    fn named_installs_skip_the_picker_but_need_prefetch_and_elevation() {
        assert_eq!(
            needs(&Command::Install { terms: vec!["sl".to_string()] }),
            Needs {
                xbps: true,
                picker: false,
                elevation: true,
                prefetch: true,
            }
        );
        assert_eq!(
            needs(&Command::Install { terms: Vec::new() }),
            Needs { xbps: true, picker: true, elevation: true, prefetch: true }
        );
        assert_eq!(
            needs(&Command::Browse { terms: vec!["vim".to_string()] }),
            Needs { xbps: true, picker: true, elevation: true, prefetch: true }
        );
    }

    #[test]
    fn update_prefetches_but_sync_does_not() {
        assert_eq!(
            needs(&Command::Update),
            Needs {
                xbps: true,
                picker: false,
                elevation: true,
                prefetch: true,
            }
        );
        assert_eq!(
            needs(&Command::Sync),
            Needs {
                xbps: true,
                picker: false,
                elevation: true,
                prefetch: false,
            }
        );
    }

    #[test]
    fn aria2_warning_is_loud_and_says_how_to_install_it() {
        let warning = aria2_warning(false);
        assert!(warning.contains("WARNING: aria2c"));
        assert!(warning.contains("xbps-install -S aria2"));
        assert!(warning.contains("normal sequential downloads"));
        assert!(aria2_warning(true).contains(YELLOW));
    }

    #[test]
    fn missing_error_lists_the_packages_that_provide_them() {
        let error = missing_error(
            &["xbps tools (xbps-install)".to_string(), "fzf".to_string()],
            &["xbps", "fzf"],
            false,
        );
        assert_eq!(
            error.message,
            "missing dependencies: xbps tools (xbps-install), fzf\n\
             Install on Void Linux: sudo xbps-install -S xbps fzf"
        );
        assert_eq!(error.exit_code, 1);
    }
}
