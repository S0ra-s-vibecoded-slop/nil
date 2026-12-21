use std::path::PathBuf;

use crate::{NilError, Res};

use super::types::{ColorMode, GlobalOpts};

pub(super) enum FlagEffect {
    Consumed(usize),
    Help,
    Version,
    NotFlag,
}

pub(super) fn parse_leading_flags(
    args: &[String],
    opts: &mut GlobalOpts,
) -> Res<(usize, Option<super::types::Command>)> {
    let mut index = 0;
    while index < args.len() {
        match consume_flag(args, index, opts)? {
            FlagEffect::Consumed(count) => index += count,
            FlagEffect::Help => {
                return Ok((index, Some(super::types::Command::Help)));
            }
            FlagEffect::Version => {
                return Ok((index, Some(super::types::Command::Version)));
            }
            FlagEffect::NotFlag => break,
        }
    }
    Ok((index, None))
}

pub(super) fn consume_flag(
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
        // `--` ends the flags. Where it leads a passthrough is the caller's
        // business; here it only stops the scan.
        "--" => Ok(FlagEffect::NotFlag),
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
