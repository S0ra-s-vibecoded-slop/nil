use std::ffi::OsString;

use crate::{NilError, Res};

use super::flags::{FlagEffect, consume_flag};
use super::types::{Command, GlobalOpts, Parsed};

pub(super) fn parse_passthrough(
    args: &[OsString],
    opts: GlobalOpts,
) -> Res<Parsed> {
    let Some((subcommand, rest)) = args.split_first() else {
        return Err(NilError::usage(
            "nil -- requires an xbps subcommand\nExample: nil -- query -Rs vim",
        ));
    };
    Ok(Parsed {
        command: Command::Passthrough {
            subcommand: subcommand.to_string_lossy().into_owned(),
            args: rest.to_vec(),
        },
        opts,
    })
}

pub(super) fn parse_command(
    scan: &super::flags::Scan<'_>,
    index: usize,
    opts: &mut GlobalOpts,
) -> Res<Command> {
    let name = scan.arg(index);
    let rest = &scan.text[index + 1..];
    let command = match name {
        "__preview" => Command::Preview {
            package: parse_one_flags(scan, index + 1, opts, name, "package")?,
        },
        "install" | "i" => Command::Install {
            terms: parse_terms(scan, index + 1, opts, name)?,
        },
        "devinstall" | "di" => Command::DevInstall {
            terms: parse_terms(scan, index + 1, opts, name)?,
        },
        "forceinstall" | "fi" => Command::ForceInstall {
            terms: parse_terms(scan, index + 1, opts, name)?,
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
            require_none_flags(scan, index + 1, opts, name)?;
            Command::Sync
        }
        "update" | "up" | "upgrade" => {
            require_none_flags(scan, index + 1, opts, name)?;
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
            package: parse_one_flags(scan, index + 1, opts, name, "package")?,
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
        // Not a subcommand of ours, so a search term: `nil vim` searches for
        // vim and picks from the result.
        _ => Command::Browse {
            terms: parse_terms(scan, index, opts, "install")?,
        },
    };
    Ok(command)
}

/// The positionals of a subcommand's own arguments, starting at `from`. Flags
/// here are the global ones, so the scan needs the originals beside the lossy
/// copy to read a `--cachedir` value out of.
fn take_global_flags(
    scan: &super::flags::Scan<'_>,
    from: usize,
    opts: &mut GlobalOpts,
    name: &str,
) -> Res<Vec<String>> {
    let mut positionals = Vec::new();
    let mut index = from;
    while index < scan.text.len() {
        if scan.arg(index) == "--" {
            // `--` routes to the passthrough only before the command; after
            // one it is just an argument, and no package is named `--`.
            return Err(unknown_option(name, "--"));
        }
        if scan.arg(index).starts_with('-') {
            match consume_flag(scan, index, opts)? {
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
        positionals.push(scan.text[index].clone());
        index += 1;
    }
    Ok(positionals)
}

/// The names or search terms of an install subcommand, from the arguments at
/// `from`. Empty is allowed: `nil install` with nothing named browses
/// everything, like bare `nil`, and the dispatch decides what that means.
fn parse_terms(
    scan: &super::flags::Scan<'_>,
    from: usize,
    opts: &mut GlobalOpts,
    name: &str,
) -> Res<Vec<String>> {
    take_global_flags(scan, from, opts, name)
}

fn parse_one_flags(
    scan: &super::flags::Scan<'_>,
    from: usize,
    opts: &mut GlobalOpts,
    name: &str,
    what: &str,
) -> Res<String> {
    let mut positionals = take_global_flags(scan, from, opts, name)?;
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
    scan: &super::flags::Scan<'_>,
    from: usize,
    opts: &mut GlobalOpts,
    name: &str,
) -> Res<()> {
    let positionals = take_global_flags(scan, from, opts, name)?;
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
