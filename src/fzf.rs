use std::{
    env,
    fmt::Write as _,
    io::{ErrorKind, Write},
    path::Path,
    process::{Command, Stdio},
};

use crate::{NilError, Res, pkg::Package};

const FZF_ARGS: &[&str] =
    &["-m", "--ansi", "--delimiter=\t", "--with-nth=1", "--accept-nth=2"];
const FZF_PREVIEW_WINDOW: &str = "--preview-window=right:66%:wrap";

pub fn select(packages: &[Package], color: bool) -> Res<Vec<String>> {
    let preview = preview_command(color)?;
    let mut command = Command::new("fzf");
    command
        .args(FZF_ARGS)
        .args(["--preview", preview.as_str(), FZF_PREVIEW_WINDOW])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    apply_options(&mut command);

    let mut child = command
        .spawn()
        .map_err(|err| NilError::usage(format!("failed to run fzf: {err}")))?;
    let mut input = String::new();
    for package in packages {
        writeln!(input, "{}\t{}", package.render_name(color), package.name)
            .expect("writing to String cannot fail");
    }
    if let Some(mut stdin) = child.stdin.take()
        && let Err(err) = stdin.write_all(input.as_bytes())
        && err.kind() != ErrorKind::BrokenPipe
    {
        return Err(err.into());
    }

    let output = child.wait_with_output()?;
    selection(
        output.status.code(),
        &output.stdout,
        &String::from_utf8_lossy(&output.stderr),
    )
}

/// fzf exits 0 with the selection, 1 when nothing matched, and 130 when the
/// user cancelled. Anything else is a real failure, even with empty output.
fn selection(
    code: Option<i32>,
    stdout: &[u8],
    stderr: &str,
) -> Res<Vec<String>> {
    if code != Some(0) {
        if code == Some(1) || code == Some(130) {
            return Ok(Vec::new());
        }
        let detail = stderr.trim();
        let reason = if detail.is_empty() {
            code.map_or_else(|| "?".to_string(), |code| code.to_string())
        } else {
            detail.to_string()
        };
        return Err(NilError::usage(format!("fzf failed: {reason}")));
    }
    if stdout.is_empty() {
        return Ok(Vec::new());
    }
    let text = std::str::from_utf8(stdout).map_err(|err| {
        NilError::usage(format!("fzf printed invalid UTF-8: {err}"))
    })?;
    Ok(parse_selection(text))
}

fn parse_selection(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn preview_command(color: bool) -> Res<String> {
    let exe = env::current_exe().map_err(|err| {
        NilError::usage(format!("failed to locate nil executable: {err}"))
    })?;
    let mode = if color { "yes" } else { "no" };
    Ok(format!("{} __preview --color={mode} {{2}}", shell_quote(&exe)))
}

fn shell_quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    format!("'{}'", text.replace('\'', "'\\''"))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_selected_names() {
        let names = parse_selection("vim\n  nano  \n\n");
        assert_eq!(names, vec!["vim".to_string(), "nano".to_string()]);
        assert_eq!(parse_selection("").len(), 0);
    }

    #[test]
    fn separates_picker_failures_from_cancellation() {
        let err = selection(Some(2), b"", "unknown option").unwrap_err();
        assert!(err.message.contains("unknown option"), "{}", err.message);

        // A failure without a message still reports the exit code.
        let err = selection(Some(2), b"", "  \n").unwrap_err();
        assert!(err.message.contains('2'), "{}", err.message);

        // Cancellation and "nothing matched" are empty selections.
        assert_eq!(
            selection(Some(130), b"", "").unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(selection(Some(1), b"", "").unwrap(), Vec::<String>::new());
        assert_eq!(selection(Some(0), b"", "").unwrap(), Vec::<String>::new());
        assert_eq!(
            selection(Some(0), b"vim\n", "").unwrap(),
            vec!["vim".to_string()]
        );
    }

    #[test]
    fn shell_quotes_single_quotes() {
        assert_eq!(
            shell_quote(Path::new("/tmp/it's/nil")),
            "'/tmp/it'\\''s/nil'"
        );
    }
}
