use std::process::{Command, ExitStatus};

use crate::{NilError, Res, elevate, pkg::Package};

pub fn search(term: &str) -> Res<Vec<Package>> {
    let output = Command::new("xbps-query").args(["-Rs", term]).output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        let message = if detail.is_empty() {
            format!("xbps-query -Rs {term} failed")
        } else {
            format!("xbps-query -Rs {term} failed: {detail}")
        };
        return Err(NilError::xbps_status(message, output.status));
    }

    let stdout = String::from_utf8(output.stdout)?;
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(Package::new)
        .collect()
}

pub fn run(program: &str, args: &[String]) -> Res<()> {
    let mut command = Command::new(program);
    command.args(args);
    run_command(command, program)
}

pub fn run_elevated(program: &str, args: &[String]) -> Res<()> {
    elevate::root_guard()?;
    let mut command = elevate::elevated(program)?;
    command.args(args);
    run_command(command, program)
}

fn run_command(mut command: Command, program: &str) -> Res<()> {
    let status = command.status().map_err(|err| {
        NilError::usage(format!("failed to run {program}: {err}"))
    })?;
    ensure_success(program, status)
}

fn ensure_success(program: &str, status: ExitStatus) -> Res<()> {
    if status.success() {
        return Ok(());
    }
    Err(NilError::xbps_status(format!("{program} failed"), status))
}
