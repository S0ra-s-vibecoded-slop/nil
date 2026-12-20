use std::{
    env,
    fmt::Write as _,
    io::{ErrorKind, Write},
    process::{Command, Stdio},
};

use crate::{NilError, Res, pkg::Package};

const FZF_ARGS: &[&str] =
    &["-m", "--ansi", "--delimiter=\t", "--with-nth=1", "--accept-nth=2"];

pub fn select(packages: &[Package]) -> Res<Vec<String>> {
    let mut command = Command::new("fzf");
    command.args(FZF_ARGS).stdin(Stdio::piped()).stdout(Stdio::piped());
    apply_options(&mut command);

    let mut child = command
        .spawn()
        .map_err(|err| NilError::usage(format!("failed to run fzf: {err}")))?;
    let mut input = String::new();
    for package in packages {
        writeln!(input, "{package}\t{}", package.name)
            .expect("writing to String cannot fail");
    }
    if let Some(mut stdin) = child.stdin.take()
        && let Err(err) = stdin.write_all(input.as_bytes())
        && err.kind() != ErrorKind::BrokenPipe
    {
        return Err(err.into());
    }

    let output = child.wait_with_output()?;
    if output.status.code() == Some(130) || output.stdout.is_empty() {
        return Ok(Vec::new());
    }
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(NilError::usage(format!("fzf failed: {}", stderr.trim())));
    }
    Ok(parse_selection(&String::from_utf8(output.stdout)?))
}

fn parse_selection(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn apply_options(command: &mut Command) {
    let Ok(extra) = env::var("NIL_FZF_OPTS") else {
        return;
    };
    if extra.trim().is_empty() {
        return;
    }
    let base = env::var("FZF_DEFAULT_OPTS").unwrap_or_default();
    let combined = format!("{} {}", base.trim(), extra.trim());
    command.env("FZF_DEFAULT_OPTS", combined.trim());
}
