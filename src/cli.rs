use crate::{NilError, Res};

pub const HELP: &str = "\
nil - a little wrapper for xbps

Usage:
  nil [OPTIONS] <package...>         Search and install packages
  nil [OPTIONS] <command> [args...]
  nil -- <xbps-command> [args...]    Relay to xbps-<command>

Options:
  -y, --yes        Assume yes for xbps-install prompts
  -h, --help       Show this help
      --version    Show version

Commands:
  install <term...>        (i)                Search and install packages
  devinstall <term...>     (di)               Install plus -devel packages
  forceinstall <term...>   (fi)               Force install packages
  remove <pkg...>          (rm)               Remove packages
  removerecursive <pkg...> (rr)               Remove with dependencies
  autoremove               (ar)               Remove orphaned packages
  cleanup                  (cl, clean)        Clean outdated cache entries
  reconfigure <pkg...>     (rc)               Reconfigure installed packages
  sync                     (sy)               Sync repository data
  update                   (up, upgrade)      Update the system
  search <term...>         (s)                Search packages
  searchfile <file>        (sf)               Find local package by file
  remotesearchfile <file>  (rsf)              Find remote package by file
  info <pkg...>            (in)               Show package information
  list                     (ls)               List installed packages
  filelist <pkg>           (fl)               List files in remote package
  deps <pkg>               (dep)              Show package dependencies
  reverse <pkg>            (rv)               Show reverse dependencies
  repolist                 (rl, lr, listrepos) List configured repositories
  addrepo <pkg>                               Install repo package and sync
  listalternatives         (la)               List alternative groups
  setalternative <pkg>     (sa)               Set alternatives for package
  whatprovides <file>      (wp)               Find package providing file
  help                     (-h, --help)       Show this help

Anything else is treated as `nil install <args>`.
Examples:
  nil vim
  nil install vim
  nil -- query -Rs vim
  nil -- remove foo
";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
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

#[derive(Debug, PartialEq, Eq)]
pub struct Parsed {
    pub command: Command,
    pub yes: bool,
}

pub fn parse(args: &[String]) -> Res<Parsed> {
    if args.is_empty() {
        return Err(argument_required());
    }
    if args[0] == "--" {
        return parse_passthrough(&args[1..]);
    }

    let mut yes = false;
    let (index, early) = parse_leading_flags(args, &mut yes);
    if let Some(command) = early {
        return Ok(Parsed { command, yes });
    }
    if index >= args.len() {
        return Err(argument_required());
    }

    let command = parse_command(args, index, &mut yes)?;
    Ok(Parsed { command, yes })
}

fn parse_leading_flags(
    args: &[String],
    yes: &mut bool,
) -> (usize, Option<Command>) {
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        match arg.as_str() {
            "-y" | "--yes" => {
                *yes = true;
                index += 1;
            }
            "-h" | "--help" => return (index, Some(Command::Help)),
            "--version" => return (index, Some(Command::Version)),
            _ => break,
        }
    }
    (index, None)
}

fn parse_command(
    args: &[String],
    index: usize,
    yes: &mut bool,
) -> Res<Command> {
    let name = &args[index];
    let rest = &args[index + 1..];
    let command = match name.as_str() {
        "install" | "i" => {
            Command::Install { terms: parse_install_terms(rest, yes, name)? }
        }
        "devinstall" | "di" => {
            Command::DevInstall { terms: parse_install_terms(rest, yes, name)? }
        }
        "forceinstall" | "fi" => Command::ForceInstall {
            terms: parse_install_terms(rest, yes, name)?,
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
            require_none_yes(rest, yes, name)?;
            Command::Sync
        }
        "update" | "up" | "upgrade" => {
            require_none_yes(rest, yes, name)?;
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
            package: parse_one_yes(rest, yes, name, "package")?,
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
            terms: parse_install_terms(&args[index..], yes, "install")?,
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
        yes: false,
    })
}

fn take_yes(args: &[String], yes: &mut bool, name: &str) -> Res<Vec<String>> {
    let mut positionals = Vec::new();
    for arg in args {
        match arg.as_str() {
            "-y" | "--yes" => *yes = true,
            flag if flag.starts_with('-') => {
                return Err(unknown_option(name, flag));
            }
            _ => positionals.push(arg.clone()),
        }
    }
    Ok(positionals)
}

fn parse_install_terms(
    args: &[String],
    yes: &mut bool,
    name: &str,
) -> Res<Vec<String>> {
    let terms = take_yes(args, yes, name)?;
    if terms.is_empty() {
        return Err(NilError::usage(format!(
            "{name} requires at least one package search term"
        )));
    }
    Ok(terms)
}

fn parse_one_yes(
    args: &[String],
    yes: &mut bool,
    name: &str,
    what: &str,
) -> Res<String> {
    let mut positionals = take_yes(args, yes, name)?;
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

fn require_none_yes(args: &[String], yes: &mut bool, name: &str) -> Res<()> {
    let positionals = take_yes(args, yes, name)?;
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

fn argument_required() -> NilError {
    NilError::usage("argument required\nRun `nil --help` for usage.")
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
    fn bare_package_defaults_to_install() {
        let parsed = parse_strs(&["vim"]).unwrap();
        assert_eq!(
            parsed,
            Parsed {
                command: Command::Install { terms: vec!["vim".into()] },
                yes: false,
            }
        );
    }

    #[test]
    fn install_accepts_yes_after_command() {
        let parsed = parse_strs(&["-y", "i", "vim", "-y"]).unwrap();
        assert!(parsed.yes);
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
        assert!(parsed.yes);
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
}
