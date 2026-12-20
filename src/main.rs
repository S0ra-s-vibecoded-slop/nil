#![warn(clippy::pedantic)]
use std::{
    collections::HashSet, env::args_os, error::Error, fmt, process::ExitCode,
};

use crate::pkg::Package;

mod colors;
mod elevate;
mod fzf;
mod pkg;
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
    let Some((command, rest)) = args.split_first() else {
        return Err(NilError::usage(
            "argument required\nUsage: nil <package_name>",
        ));
    };

    match command.as_str() {
        "install" | "i" => install(rest),
        "search" | "s" => search(rest),
        _ => install(&args),
    }
}

fn install(terms: &[String]) -> Res<()> {
    if terms.is_empty() {
        return Err(NilError::usage(
            "Please specify the name of a package to search.\nUsage: nil install <term...>",
        ));
    }
    elevate::root_guard()?;

    let packages = collect_candidates(terms)?;
    let selected = fzf::select(&packages)?;
    if selected.is_empty() {
        println!("No operations to be done.");
        return Ok(());
    }

    let mut command = elevate::elevated("xbps-install")?;
    command.arg("-S").args(&selected);
    let status = command.status()?;
    if !status.success() {
        return Err(NilError::xbps("xbps-install failed"));
    }
    Ok(())
}

fn search(terms: &[String]) -> Res<()> {
    if terms.is_empty() {
        return Err(NilError::usage(
            "Please specify the name of a package to search.\nUsage: nil search <term...>",
        ));
    }
    for term in terms {
        let mut packages = xbps::search(term)?;
        truncate_and_sort(&mut packages, term);
        for package in &packages {
            println!("{package}");
        }
    }
    Ok(())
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
