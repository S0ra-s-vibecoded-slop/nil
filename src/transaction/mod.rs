mod confirm;

use std::{
    io::{self, IsTerminal, Write as _},
    time::{Duration, Instant},
};

use crate::{
    Res,
    args::{append_yes, concat_args, plain_args},
    cli::GlobalOpts,
    output::write_stdout,
    prefetch, xbps,
};

use confirm::{confirm_plan, dry_run_plan};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransactionKind {
    Install,
    Update,
}

pub(crate) fn run_install_transaction(
    flags: &[String],
    packages: &[String],
    opts: &GlobalOpts,
    kind: TransactionKind,
    color: bool,
) -> Res<()> {
    let Some(config) = prefetch::config_if_enabled(opts) else {
        let mut args = plain_args(&["-S"]);
        args.extend(flags.iter().cloned());
        args.extend(packages.iter().cloned());
        return xbps::run_elevated("xbps-install", &args, opts.verbose);
    };

    let mut sync_args = plain_args(&["-S"]);
    append_yes(&mut sync_args, opts.yes);
    xbps::run_elevated("xbps-install", &sync_args, opts.verbose)?;

    let Some(plan) = dry_run_plan(flags, packages, opts) else {
        let args = concat_args(flags, packages);
        return xbps::run_elevated("xbps-install", &args, opts.verbose);
    };
    if plan.packages.is_empty()
        && plan.output_empty
        && kind == TransactionKind::Update
    {
        return Ok(());
    }

    let assume_yes =
        opts.yes || plan.packages.is_empty() || !io::stdin().is_terminal();
    if !confirm_plan(&plan, kind, assume_yes, &config, color, opts.verbose)? {
        write_stdout(format_args!("[nil] aborted.\n"))?;
        return Ok(());
    }
    let started = Instant::now();
    if !plan.packages.is_empty() {
        let color_stderr = opts.color.enabled(io::stderr().is_terminal());
        match prefetch::prefetch(
            &plan.packages,
            &config,
            opts.verbose,
            color_stderr,
        ) {
            Ok(()) => {}
            Err(err) if err.is_broken_pipe() => return Err(err),
            Err(err) => {
                eprintln!("[nil] warning: prefetch failed: {}", err.message);
            }
        }
    }

    let mut final_flags = flags.to_vec();
    final_flags.push("-y".to_string());
    let args = concat_args(&final_flags, packages);
    let result = xbps::run_elevated("xbps-install", &args, opts.verbose);
    report_elapsed(started);
    result
}

fn report_elapsed(started: Instant) {
    let elapsed = started.elapsed();
    let _ =
        writeln!(io::stderr(), "[nil] elapsed: {}", format_elapsed(elapsed));
}

fn format_elapsed(elapsed: Duration) -> String {
    format!("{:.3}s", elapsed.as_secs_f64())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_elapsed_seconds_with_millisecond_precision() {
        assert_eq!(format_elapsed(Duration::from_millis(1234)), "1.234s");
        assert_eq!(format_elapsed(Duration::from_millis(5)), "0.005s");
    }
}
