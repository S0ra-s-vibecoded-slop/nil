use crate::Res;

use super::{
    command::{parse_command, parse_passthrough},
    flags::parse_leading_flags,
    types::{ColorMode, Command, GlobalOpts, Parsed},
};
use std::ffi::OsString;

/// Parses the raw command line. Passthrough arguments stay as `OsString`, so a
/// path with bytes no UTF-8 conversion survives reaches xbps unchanged.
pub fn parse_args(args: &[OsString]) -> Res<Parsed> {
    if args.first().is_some_and(|arg| arg.as_os_str() == "--") {
        return parse_passthrough(&args[1..]);
    }
    let args = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    parse(&args)
}

pub fn parse(args: &[String]) -> Res<Parsed> {
    if args.first().is_some_and(|arg| arg == "--") {
        let owned = args[1..].iter().map(OsString::from).collect::<Vec<_>>();
        return parse_passthrough(&owned);
    }

    let mut opts = GlobalOpts::default();
    let (index, early) = parse_leading_flags(args, &mut opts)?;
    if let Some(command) = early {
        return Ok(Parsed { command, opts });
    }
    if index >= args.len() {
        return Ok(Parsed { command: Command::InstallAll, opts });
    }
    let rest = &args[index + 1..];
    if rest.iter().any(|arg| arg == "-h" || arg == "--help") {
        // Keep the color flags given after the command for the help output.
        opts.color = apply_color_mode(rest, opts.color);
        return Ok(Parsed { command: Command::Help, opts });
    }
    if rest.iter().any(|arg| arg == "--version") {
        opts.color = apply_color_mode(rest, opts.color);
        return Ok(Parsed { command: Command::Version, opts });
    }

    let command = parse_command(args, index, &mut opts)?;
    Ok(Parsed { command, opts })
}

pub fn scan_color_mode(args: &[String]) -> ColorMode {
    apply_color_mode(args, ColorMode::Auto)
}

fn apply_color_mode(args: &[String], mut mode: ColorMode) -> ColorMode {
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--" {
            break;
        }
        if arg == "--no-color" {
            mode = ColorMode::Never;
            index += 1;
        } else if let Some(value) = arg.strip_prefix("--color=") {
            if let Some(parsed) = ColorMode::parse(value) {
                mode = parsed;
            }
            index += 1;
        } else if arg == "--color" {
            if let Some(parsed) =
                args.get(index + 1).and_then(|value| ColorMode::parse(value))
            {
                mode = parsed;
                index += 2;
            } else {
                index += 1;
            }
        } else {
            index += 1;
        }
    }
    mode
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn parse_strs(args: &[&str]) -> Res<Parsed> {
        let owned =
            args.iter().map(|arg| (*arg).to_string()).collect::<Vec<_>>();
        parse(&owned)
    }

    #[test]
    fn no_args_installs_from_all_packages() {
        let parsed = parse_strs(&[]).unwrap();
        assert_eq!(parsed.command, Command::InstallAll);
        assert_eq!(parsed.opts, GlobalOpts::default());

        let flagged = parse_strs(&["--jobs", "4", "-v"]).unwrap();
        assert_eq!(flagged.command, Command::InstallAll);
        assert_eq!(flagged.opts.jobs, Some(4));
        assert!(flagged.opts.verbose);
    }

    #[test]
    fn bare_package_defaults_to_install() {
        let parsed = parse_strs(&["vim"]).unwrap();
        assert_eq!(
            parsed,
            Parsed {
                command: Command::Install { terms: vec!["vim".into()] },
                opts: GlobalOpts::default(),
            }
        );
    }

    #[test]
    fn install_accepts_yes_after_command() {
        let parsed = parse_strs(&["-y", "i", "vim", "-y"]).unwrap();
        assert!(parsed.opts.yes);
        assert_eq!(
            parsed.command,
            Command::Install { terms: vec!["vim".into()] }
        );
    }

    #[test]
    fn autoremove_wins_ar_alias() {
        assert_eq!(parse_strs(&["ar"]).unwrap().command, Command::Autoremove);
        assert_eq!(
            parse_strs(&["addrepo", "void-repo-nonfree"]).unwrap().command,
            Command::AddRepo { package: "void-repo-nonfree".into() }
        );
    }

    #[test]
    fn update_accepts_yes_after_command() {
        let parsed = parse_strs(&["up", "-y"]).unwrap();
        assert!(parsed.opts.yes);
        assert_eq!(parsed.command, Command::Update);
    }

    #[test]
    fn passthrough_keeps_args_unchanged() {
        let parsed = parse_strs(&["--", "query", "-Rs", "vim"]).unwrap();
        assert_eq!(
            parsed.command,
            Command::Passthrough {
                subcommand: "query".into(),
                args: vec!["-Rs".into(), "vim".into()],
            }
        );
    }

    #[test]
    fn passthrough_keeps_non_utf8_arguments() {
        use std::os::unix::ffi::OsStringExt;

        let raw = [
            OsString::from("--"),
            OsString::from("query"),
            OsString::from_vec(vec![b'/', b't', b'm', b'p', b'/', b'\xff']),
        ];
        let parsed = parse_args(&raw).unwrap();
        assert_eq!(
            parsed.command,
            Command::Passthrough {
                subcommand: "query".into(),
                args: vec![OsString::from_vec(vec![
                    b'/', b't', b'm', b'p', b'/', b'\xff'
                ])],
            }
        );
    }

    #[test]
    fn passthrough_requires_subcommand() {
        let err = parse_strs(&["--"]).unwrap_err();
        assert_eq!(err.exit_code, 1);
    }

    #[test]
    fn unknown_option_is_rejected() {
        let err = parse_strs(&["install", "--bogus", "vim"]).unwrap_err();
        assert_eq!(err.exit_code, 1);
    }

    #[test]
    fn prefetch_flags_parse_before_and_after() {
        let before = parse_strs(&[
            "-j",
            "4",
            "--no-prefetch",
            "--cachedir",
            "/tmp/cache",
            "-v",
            "sl",
        ])
        .unwrap();
        assert_eq!(before.opts.jobs, Some(4));
        assert!(before.opts.no_prefetch);
        assert!(before.opts.verbose);
        assert_eq!(before.opts.cachedir, Some(PathBuf::from("/tmp/cache")));

        let after = parse_strs(&["install", "sl", "--jobs=2", "-v"]).unwrap();
        assert_eq!(after.opts.jobs, Some(2));
        assert!(after.opts.verbose);
        assert_eq!(
            after.command,
            Command::Install { terms: vec!["sl".into()] }
        );
    }

    #[test]
    fn invalid_jobs_is_rejected() {
        let err = parse_strs(&["--jobs", "nope", "sl"]).unwrap_err();
        assert_eq!(err.exit_code, 1);
    }

    #[test]
    fn color_flags_parse() {
        let never = parse_strs(&["--color=no", "sl"]).unwrap();
        assert_eq!(never.opts.color, ColorMode::Never);
        let always = parse_strs(&["--color", "yes", "sl"]).unwrap();
        assert_eq!(always.opts.color, ColorMode::Always);
        let auto = parse_strs(&["sl", "--color=auto"]).unwrap();
        assert_eq!(auto.opts.color, ColorMode::Auto);
        let err = parse_strs(&["--color=maybe", "sl"]).unwrap_err();
        assert_eq!(err.exit_code, 1);
    }

    #[test]
    fn help_keeps_trailing_color_flags() {
        let after = parse_strs(&["install", "--no-color", "--help"]).unwrap();
        assert_eq!(after.command, Command::Help);
        assert_eq!(after.opts.color, ColorMode::Never);

        let before = parse_strs(&["--no-color", "install", "--help"]).unwrap();
        assert_eq!(before.command, Command::Help);
        assert_eq!(before.opts.color, ColorMode::Never);

        let value =
            parse_strs(&["install", "--color", "no", "--help"]).unwrap();
        assert_eq!(value.opts.color, ColorMode::Never);

        let version =
            parse_strs(&["install", "--no-color", "--version"]).unwrap();
        assert_eq!(version.command, Command::Version);
        assert_eq!(version.opts.color, ColorMode::Never);
    }
}
