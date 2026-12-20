use std::path::PathBuf;

use crate::{
    NilError, Res,
    colors::{BCYAN, BDIM, BOLD, GREEN, RESET, YELLOW},
};

pub const HELP: &str = "\
nil - a little wrapper for xbps

Usage:
  nil [OPTIONS]                      Search all packages and install selection
  nil [OPTIONS] <package...>         Search and install packages
  nil [OPTIONS] <command> [args...]
  nil -- <xbps-command> [args...]    Relay to xbps-<command>

Options:
  -y, --yes             Assume yes for xbps-install prompts
  -j, --jobs <N>        Max parallel downloads (default 8; 0/1 disables)
      --no-prefetch     Skip aria2c prefetch stage
      --cachedir <dir>  Package cache directory
  -v, --verbose         Show dry-run output, aria2 output, commands
      --color=<when>    Colorize output: auto|yes|no (default auto)
      --no-color        Disable colorized output
  -h, --help            Show this help
      --version         Show version

Environment:
  NIL_JOBS        Default jobs when --jobs is not set
  NIL_CACHEDIR    Default cachedir when --cachedir is not set
  NIL_ELEVATE     Command prefix used instead of sudo/doas
  NIL_FZF_OPTS    Extra options appended to FZF_DEFAULT_OPTS

Commands:
  install <term...>        (i)                 Search and install packages
  devinstall <term...>     (di)                Install plus -devel packages
  forceinstall <term...>   (fi)                Force install packages
  remove <pkg...>          (rm)                Remove packages
  removerecursive <pkg...> (rr)                Remove with dependencies
  autoremove               (ar)                Remove orphaned packages
  cleanup                  (cl, clean)         Clean outdated cache entries
  reconfigure <pkg...>     (rc)                Reconfigure installed packages
  sync                     (sy)                Sync repository data
  update                   (up, upgrade)       Update the system
  search <term...>         (s)                 Search packages
  searchfile <file>        (sf)                Find local package by file
  remotesearchfile <file>  (rsf)               Find remote package by file
  info <pkg...>            (in)                Show package information
  list                     (ls)                List installed packages
  filelist <pkg>           (fl)                List files in remote package
  deps <pkg>               (dep)               Show package dependencies
  reverse <pkg>            (rv)                Show reverse dependencies
  repolist                 (rl, lr, listrepos) List configured repositories
  addrepo <pkg>                                Install repo package and sync
  listalternatives         (la)                List alternative groups
  setalternative <pkg>     (sa)                Set alternatives for package
  whatprovides <file>      (wp)                Find package providing file
  help                     (-h, --help)        Show this help

Anything else is treated as `nil install <args>`.
Examples:
  nil                              # browse all packages
  nil vim
  nil --jobs 4 install vim
  nil -- query -Rs vim
  nil -- remove foo
";

pub fn render_help(color: bool) -> String {
    if !color {
        return HELP.to_string();
    }
    let mut rendered = String::with_capacity(HELP.len() * 2);
    for line in HELP.lines() {
        rendered.push_str(&colorize_help_line(line));
        rendered.push('\n');
    }
    rendered
}

fn colorize_help_line(line: &str) -> String {
    if line.is_empty() {
        return String::new();
    }
    if line.starts_with("nil - ") {
        return format!("{BOLD}{line}{RESET}");
    }
    if !line.starts_with(char::is_whitespace) && line.ends_with(':') {
        return format!("{BCYAN}{line}{RESET}");
    }
    let body = line.trim_start();
    let indent = &line[..line.len() - body.len()];
    if indent.is_empty() {
        return line.to_string();
    }
    let columns = split_help_columns(body);
    let mut rendered = indent.to_string();
    let last = columns.len().saturating_sub(1);
    for (index, (column, separator)) in columns.into_iter().enumerate() {
        let styled = if index == 0 {
            format!("{YELLOW}{column}{RESET}")
        } else if index == last {
            format!("{BDIM}{column}{RESET}")
        } else if column.starts_with('(') {
            format!("{GREEN}{column}{RESET}")
        } else {
            column.to_string()
        };
        rendered.push_str(&styled);
        rendered.push_str(separator);
    }
    rendered
}

fn split_help_columns(text: &str) -> Vec<(&str, &str)> {
    let mut columns = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b' ' {
            index += 1;
            continue;
        }
        let space_start = index;
        while index < bytes.len() && bytes[index] == b' ' {
            index += 1;
        }
        if index - space_start >= 2 {
            columns
                .push((&text[start..space_start], &text[space_start..index]));
            start = index;
        }
    }
    columns.push((&text[start..], ""));
    columns
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    InstallAll,
    Preview { package: String },
    Install { terms: Vec<String> },
    DevInstall { terms: Vec<String> },
    ForceInstall { terms: Vec<String> },
    Remove { packages: Vec<String> },
    RemoveRecursive { packages: Vec<String> },
    Autoremove,
    Cleanup,
    Reconfigure { packages: Vec<String> },
    Sync,
    Update,
    Search { terms: Vec<String> },
    SearchFile { file: String },
    RemoteSearchFile { file: String },
    Info { packages: Vec<String> },
    List,
    FileList { package: String },
    Deps { package: String },
    Reverse { package: String },
    RepoList,
    AddRepo { package: String },
    ListAlternatives,
    SetAlternative { package: String },
    WhatProvides { file: String },
    Passthrough { subcommand: String, args: Vec<String> },
    Help,
    Version,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ColorMode {
    #[default]
    Auto,
    Always,
    Never,
}

impl ColorMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "yes" => Some(Self::Always),
            "no" => Some(Self::Never),
            _ => None,
        }
    }

    pub fn enabled(self, is_terminal: bool) -> bool {
        match self {
            Self::Auto => is_terminal,
            Self::Always => true,
            Self::Never => false,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct GlobalOpts {
    pub yes: bool,
    pub verbose: bool,
    pub no_prefetch: bool,
    pub jobs: Option<u32>,
    pub cachedir: Option<PathBuf>,
    pub color: ColorMode,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Parsed {
    pub command: Command,
    pub opts: GlobalOpts,
}

enum FlagEffect {
    Consumed(usize),
    Help,
    Version,
    NotFlag,
}

pub fn parse(args: &[String]) -> Res<Parsed> {
    if args.first().is_some_and(|arg| arg == "--") {
        return parse_passthrough(&args[1..]);
    }

    let mut opts = GlobalOpts::default();
    let (index, early) = parse_leading_flags(args, &mut opts)?;
    if let Some(command) = early {
        return Ok(Parsed { command, opts });
    }
    if index >= args.len() {
        return Ok(Parsed { command: Command::InstallAll, opts });
    }
    if args[index + 1..].iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(Parsed { command: Command::Help, opts });
    }
    if args[index + 1..].iter().any(|arg| arg == "--version") {
        return Ok(Parsed { command: Command::Version, opts });
    }

    let command = parse_command(args, index, &mut opts)?;
    Ok(Parsed { command, opts })
}

fn parse_leading_flags(
    args: &[String],
    opts: &mut GlobalOpts,
) -> Res<(usize, Option<Command>)> {
    let mut index = 0;
    while index < args.len() {
        match consume_flag(args, index, opts)? {
            FlagEffect::Consumed(count) => index += count,
            FlagEffect::Help => return Ok((index, Some(Command::Help))),
            FlagEffect::Version => {
                return Ok((index, Some(Command::Version)));
            }
            FlagEffect::NotFlag => break,
        }
    }
    Ok((index, None))
}

fn consume_flag(
    args: &[String],
    index: usize,
    opts: &mut GlobalOpts,
) -> Res<FlagEffect> {
    let arg = args[index].as_str();
    match arg {
        "-y" | "--yes" => {
            opts.yes = true;
            Ok(FlagEffect::Consumed(1))
        }
        "-v" | "--verbose" => {
            opts.verbose = true;
            Ok(FlagEffect::Consumed(1))
        }
        "--no-prefetch" => {
            opts.no_prefetch = true;
            Ok(FlagEffect::Consumed(1))
        }
        "--no-color" => {
            opts.color = ColorMode::Never;
            Ok(FlagEffect::Consumed(1))
        }
        "--color" => {
            let value = flag_value(args, index, arg)?;
            opts.color = parse_color(value, arg)?;
            Ok(FlagEffect::Consumed(2))
        }
        "-h" | "--help" => Ok(FlagEffect::Help),
        "--version" => Ok(FlagEffect::Version),
        "-j" | "--jobs" => {
            let value = flag_value(args, index, arg)?;
            opts.jobs = Some(parse_jobs(value, arg)?);
            Ok(FlagEffect::Consumed(2))
        }
        "--cachedir" => {
            let value = flag_value(args, index, arg)?;
            opts.cachedir = Some(parse_cachedir(value, arg)?);
            Ok(FlagEffect::Consumed(2))
        }
        _ => parse_long_flag(arg, opts),
    }
}

fn parse_long_flag(arg: &str, opts: &mut GlobalOpts) -> Res<FlagEffect> {
    if let Some(value) = arg.strip_prefix("--jobs=") {
        opts.jobs = Some(parse_jobs(value, "--jobs")?);
        return Ok(FlagEffect::Consumed(1));
    }
    if let Some(value) = arg.strip_prefix("--cachedir=") {
        opts.cachedir = Some(parse_cachedir(value, "--cachedir")?);
        return Ok(FlagEffect::Consumed(1));
    }
    if let Some(value) = arg.strip_prefix("--color=") {
        opts.color = parse_color(value, "--color")?;
        return Ok(FlagEffect::Consumed(1));
    }
    if arg.starts_with('-') {
        return Err(NilError::usage(format!(
            "unknown option: {arg}\nRun `nil --help` for usage."
        )));
    }
    Ok(FlagEffect::NotFlag)
}

fn flag_value<'a>(
    args: &'a [String],
    index: usize,
    flag: &str,
) -> Res<&'a str> {
    args.get(index + 1)
        .map(String::as_str)
        .ok_or_else(|| NilError::usage(format!("{flag} requires a value")))
}

fn parse_jobs(value: &str, flag: &str) -> Res<u32> {
    value.parse::<u32>().map_err(|_| {
        NilError::usage(format!("invalid value for {flag}: {value}"))
    })
}

fn parse_cachedir(value: &str, flag: &str) -> Res<PathBuf> {
    if value.is_empty() {
        return Err(NilError::usage(format!("{flag} requires a directory")));
    }
    Ok(PathBuf::from(value))
}

fn parse_color(value: &str, flag: &str) -> Res<ColorMode> {
    ColorMode::parse(value).ok_or_else(|| {
        NilError::usage(format!(
            "invalid value for {flag}: {value} (expected auto, yes, or no)"
        ))
    })
}

pub fn scan_color_mode(args: &[String]) -> ColorMode {
    let mut mode = ColorMode::Auto;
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

fn parse_command(
    args: &[String],
    index: usize,
    opts: &mut GlobalOpts,
) -> Res<Command> {
    let name = &args[index];
    let rest = &args[index + 1..];
    let command = match name.as_str() {
        "__preview" => Command::Preview {
            package: parse_one_flags(rest, opts, name, "package")?,
        },
        "install" | "i" => {
            Command::Install { terms: parse_install_terms(rest, opts, name)? }
        }
        "devinstall" | "di" => Command::DevInstall {
            terms: parse_install_terms(rest, opts, name)?,
        },
        "forceinstall" | "fi" => Command::ForceInstall {
            terms: parse_install_terms(rest, opts, name)?,
        },
        "remove" | "rm" => {
            Command::Remove { packages: require_args(rest, name, "package")? }
        }
        "removerecursive" | "rr" => Command::RemoveRecursive {
            packages: require_args(rest, name, "package")?,
        },
        "autoremove" | "ar" => {
            require_none(rest, name)?;
            Command::Autoremove
        }
        "cleanup" | "cl" | "clean" => {
            require_none(rest, name)?;
            Command::Cleanup
        }
        "reconfigure" | "rc" => Command::Reconfigure {
            packages: require_args(rest, name, "package")?,
        },
        "sync" | "sy" => {
            require_none_flags(rest, opts, name)?;
            Command::Sync
        }
        "update" | "up" | "upgrade" => {
            require_none_flags(rest, opts, name)?;
            Command::Update
        }
        "search" | "s" => {
            Command::Search { terms: require_args(rest, name, "term")? }
        }
        "searchfile" | "sf" => {
            Command::SearchFile { file: require_one(rest, name, "file")? }
        }
        "remotesearchfile" | "rsf" => {
            Command::RemoteSearchFile { file: require_one(rest, name, "file")? }
        }
        "info" | "in" => {
            Command::Info { packages: require_args(rest, name, "package")? }
        }
        "list" | "ls" => {
            require_none(rest, name)?;
            Command::List
        }
        "filelist" | "fl" => {
            Command::FileList { package: require_one(rest, name, "package")? }
        }
        "deps" | "dep" => {
            Command::Deps { package: require_one(rest, name, "package")? }
        }
        "reverse" | "rv" => {
            Command::Reverse { package: require_one(rest, name, "package")? }
        }
        "repolist" | "rl" | "lr" | "listrepos" => {
            require_none(rest, name)?;
            Command::RepoList
        }
        "addrepo" => Command::AddRepo {
            package: parse_one_flags(rest, opts, name, "package")?,
        },
        "listalternatives" | "la" => {
            require_none(rest, name)?;
            Command::ListAlternatives
        }
        "setalternative" | "sa" => Command::SetAlternative {
            package: require_one(rest, name, "package")?,
        },
        "whatprovides" | "wp" => {
            Command::WhatProvides { file: require_one(rest, name, "file")? }
        }
        "help" => {
            require_none(rest, name)?;
            Command::Help
        }
        _ => Command::Install {
            terms: parse_install_terms(&args[index..], opts, "install")?,
        },
    };
    Ok(command)
}

fn parse_passthrough(args: &[String]) -> Res<Parsed> {
    let Some((subcommand, rest)) = args.split_first() else {
        return Err(NilError::usage(
            "nil -- requires an xbps subcommand\nExample: nil -- query -Rs vim",
        ));
    };
    Ok(Parsed {
        command: Command::Passthrough {
            subcommand: subcommand.clone(),
            args: rest.to_vec(),
        },
        opts: GlobalOpts::default(),
    })
}

fn take_global_flags(
    args: &[String],
    opts: &mut GlobalOpts,
    name: &str,
) -> Res<Vec<String>> {
    let mut positionals = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index].starts_with('-') {
            match consume_flag(args, index, opts)? {
                FlagEffect::Consumed(count) => index += count,
                FlagEffect::Help | FlagEffect::Version => {
                    return Err(NilError::usage(format!(
                        "{name}: unexpected control flag"
                    )));
                }
                FlagEffect::NotFlag => {
                    return Err(NilError::usage("internal flag parsing error"));
                }
            }
            continue;
        }
        positionals.push(args[index].clone());
        index += 1;
    }
    Ok(positionals)
}

fn parse_install_terms(
    args: &[String],
    opts: &mut GlobalOpts,
    name: &str,
) -> Res<Vec<String>> {
    let terms = take_global_flags(args, opts, name)?;
    if terms.is_empty() {
        return Err(NilError::usage(format!(
            "{name} requires at least one package search term"
        )));
    }
    Ok(terms)
}

fn parse_one_flags(
    args: &[String],
    opts: &mut GlobalOpts,
    name: &str,
    what: &str,
) -> Res<String> {
    let mut positionals = take_global_flags(args, opts, name)?;
    if positionals.is_empty() {
        return Err(NilError::usage(format!("{name} requires a {what}")));
    }
    if positionals.len() > 1 {
        return Err(NilError::usage(format!(
            "{name} expects exactly one {what}"
        )));
    }
    Ok(positionals.swap_remove(0))
}

fn require_none_flags(
    args: &[String],
    opts: &mut GlobalOpts,
    name: &str,
) -> Res<()> {
    let positionals = take_global_flags(args, opts, name)?;
    if positionals.is_empty() {
        return Ok(());
    }
    Err(NilError::usage(format!(
        "{name} takes no arguments, found: {}",
        positionals.join(" ")
    )))
}

fn require_args(args: &[String], name: &str, what: &str) -> Res<Vec<String>> {
    reject_options(args, name)?;
    if args.is_empty() {
        return Err(NilError::usage(format!(
            "{name} requires at least one {what}"
        )));
    }
    Ok(args.to_vec())
}

fn require_one(args: &[String], name: &str, what: &str) -> Res<String> {
    reject_options(args, name)?;
    match args {
        [single] => Ok(single.clone()),
        [] => Err(NilError::usage(format!("{name} requires a {what}"))),
        _ => Err(NilError::usage(format!("{name} expects exactly one {what}"))),
    }
}

fn require_none(args: &[String], name: &str) -> Res<()> {
    reject_options(args, name)?;
    if args.is_empty() {
        return Ok(());
    }
    Err(NilError::usage(format!("{name} takes no arguments")))
}

fn reject_options(args: &[String], name: &str) -> Res<()> {
    if let Some(flag) = args.iter().find(|arg| arg.starts_with('-')) {
        return Err(unknown_option(name, flag));
    }
    Ok(())
}

fn unknown_option(name: &str, option: &str) -> NilError {
    NilError::usage(format!(
        "unknown option for {name}: {option}\nRun `nil --help` for usage."
    ))
}

#[cfg(test)]
mod tests {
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
    fn render_help_respects_color_flag() {
        assert_eq!(render_help(false), HELP);
        let colored = render_help(true);
        assert!(colored.contains(&format!("{BCYAN}Usage:{RESET}")));
        assert!(colored.contains(&format!("{YELLOW}-y, --yes{RESET}")));
        assert!(colored.contains(&format!("{GREEN}(i){RESET}")));
        assert!(colored.contains(&format!("{BDIM}Show this help{RESET}")));
    }
}
