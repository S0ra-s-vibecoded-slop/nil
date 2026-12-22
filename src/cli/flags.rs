use std::{
    ffi::{OsStr, OsString},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
};

use crate::{NilError, Res};

use super::types::{ColorMode, GlobalOpts};

pub(super) enum FlagEffect {
    Consumed(usize),
    Help,
    Version,
    NotFlag,
}

/// The lossy copy of every argument, and the originals beside it. The two hold
/// the same arguments in the same order, so a scan of one reads a value out of
/// the other and the bytes survive.
pub(super) struct Scan<'a> {
    pub(super) text: &'a [String],
    raw: &'a [OsString],
}

impl<'a> Scan<'a> {
    pub(super) fn new(text: &'a [String], raw: &'a [OsString]) -> Self {
        Self { text, raw }
    }

    pub(super) fn arg(&self, index: usize) -> &'a str {
        &self.text[index]
    }

    /// The original argument, for the values a path is made of.
    pub(super) fn os(&self, index: usize) -> Option<&'a OsStr> {
        self.raw.get(index).map(OsStr::new)
    }

    pub(super) fn len(&self) -> usize {
        self.text.len()
    }
}

pub(super) fn parse_leading_flags(
    scan: &Scan<'_>,
    opts: &mut GlobalOpts,
) -> Res<(usize, Option<super::types::Command>)> {
    let mut index = 0;
    while index < scan.len() {
        match consume_flag(scan, index, opts)? {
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
    scan: &Scan<'_>,
    index: usize,
    opts: &mut GlobalOpts,
) -> Res<FlagEffect> {
    let arg = scan.arg(index);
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
            let value = flag_value(scan, index, arg)?;
            opts.color = parse_color(value, arg)?;
            Ok(FlagEffect::Consumed(2))
        }
        "-h" | "--help" => Ok(FlagEffect::Help),
        "--version" => Ok(FlagEffect::Version),
        // `--` ends the flags. Where it leads a passthrough is the caller's
        // business; here it only stops the scan.
        "--" => Ok(FlagEffect::NotFlag),
        "-j" | "--jobs" => {
            let value = flag_value(scan, index, arg)?;
            opts.jobs = Some(parse_jobs(value, arg)?);
            Ok(FlagEffect::Consumed(2))
        }
        // The cachedir is a path, so its value is read from the original
        // argument rather than the lossy copy: a directory whose name no UTF-8
        // conversion survives is then the one the operator named, and it agrees
        // with NIL_CACHEDIR, which has been read natively all along.
        "--cachedir" => {
            let value = scan.os(index + 1).ok_or_else(|| {
                NilError::usage("--cachedir requires a value")
            })?;
            opts.cachedir = Some(parse_cachedir(value)?);
            Ok(FlagEffect::Consumed(2))
        }
        _ => {
            if arg.starts_with("--cachedir=") {
                let value =
                    scan.os(index).and_then(inline_value).ok_or_else(|| {
                        NilError::usage("--cachedir requires a value")
                    })?;
                opts.cachedir = Some(parse_cachedir(value)?);
                return Ok(FlagEffect::Consumed(1));
            }
            parse_long_flag(arg, opts)
        }
    }
}

/// The bytes after the first `=`, for a `--flag=value` argument. The flag
/// spelling in front of it is ASCII, so the offset is the same in the lossy
/// copy and in the original.
fn inline_value(arg: &OsStr) -> Option<&OsStr> {
    let bytes = arg.as_bytes();
    let equals = bytes.iter().position(|byte| *byte == b'=')?;
    Some(OsStr::from_bytes(&bytes[equals + 1..]))
}

fn parse_long_flag(arg: &str, opts: &mut GlobalOpts) -> Res<FlagEffect> {
    if let Some(value) = arg.strip_prefix("--jobs=") {
        opts.jobs = Some(parse_jobs(value, "--jobs")?);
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
    scan: &'a Scan<'a>,
    index: usize,
    flag: &str,
) -> Res<&'a str> {
    scan.text
        .get(index + 1)
        .map(String::as_str)
        .ok_or_else(|| NilError::usage(format!("{flag} requires a value")))
}

fn parse_jobs(value: &str, flag: &str) -> Res<u32> {
    value.parse::<u32>().map_err(|_| {
        NilError::usage(format!("invalid value for {flag}: {value}"))
    })
}

fn parse_cachedir(value: &OsStr) -> Res<PathBuf> {
    if value.is_empty() {
        return Err(NilError::usage("--cachedir requires a directory"));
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
