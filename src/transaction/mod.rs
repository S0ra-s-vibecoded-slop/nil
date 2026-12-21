mod confirm;

use std::{
    collections::BTreeSet,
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

use confirm::{DryRunPlan, confirm_plan, dry_run_plan};

/// Rounds of "confirm, prefetch, re-check" before the final call goes out
/// anyway. A repository churning every second would otherwise keep us here.
const MAX_ROUNDS: usize = 3;

pub(crate) fn run_install_transaction(
    flags: &[String],
    packages: &[String],
    opts: &GlobalOpts,
    color: bool,
) -> Res<()> {
    let cache_args = cachedir_args(opts);
    let Some(config) = prefetch::config_if_enabled(opts) else {
        let mut args = plain_args(&["-S"]);
        args.extend(flags.iter().cloned());
        args.extend(cache_args);
        args.extend(packages.iter().cloned());
        return xbps::run_elevated("xbps-install", &args, opts.verbose);
    };

    let mut sync_args = plain_args(&["-S"]);
    append_yes(&mut sync_args, opts.yes);
    xbps::run_elevated("xbps-install", &sync_args, opts.verbose)?;

    let Some(mut plan) = dry_run_plan(flags, packages, opts) else {
        // No plan to confirm: let xbps-install ask for itself.
        let mut args = concat_args(flags, &cache_args);
        args.extend(packages.iter().cloned());
        return xbps::run_elevated("xbps-install", &args, opts.verbose);
    };
    if plan.output_empty {
        write_stdout(format_args!("No operations to be done.\n"))?;
        return Ok(());
    }

    let started = Instant::now();
    for round in 0..MAX_ROUNDS {
        // Only --yes speaks for the user; anything else has to be asked, even
        // when stdin is a pipe.
        if !confirm_plan(&plan, opts.yes, &config, color, opts.verbose)? {
            write_stdout(format_args!("[nil] aborted.\n"))?;
            return Ok(());
        }
        prefetch_plan(&plan, &config, opts)?;
        // --yes speaks for whatever xbps resolves, so there is nothing to ask
        // twice. Without it the index or the installed set may have moved while
        // we downloaded, and the final call runs with -y: ask about the
        // transaction as it is now rather than the one from before.
        if opts.yes || round + 1 == MAX_ROUNDS {
            break;
        }
        let Some(fresh) = dry_run_plan(flags, packages, opts) else {
            break;
        };
        if transaction_matches(&plan.packages, &fresh.packages) {
            break;
        }
        plan = fresh;
    }

    let mut final_flags = flags.to_vec();
    final_flags.push("-y".to_string());
    let mut final_args = concat_args(&final_flags, &cache_args);
    final_args.extend(packages.iter().cloned());
    let result = xbps::run_elevated("xbps-install", &final_args, opts.verbose);
    report_elapsed(started);
    result
}

/// Downloads what the plan needs. A failure is a warning, not an error: xbps
/// fetches the same files itself, only one at a time.
fn prefetch_plan(
    plan: &DryRunPlan,
    config: &prefetch::PrefetchConfig,
    opts: &GlobalOpts,
) -> Res<()> {
    let downloads: Vec<xbps::TransactionPackage> = plan
        .packages
        .iter()
        .filter(|package| package.downloads())
        .cloned()
        .collect();
    if downloads.is_empty() {
        return Ok(());
    }
    let color_stderr = opts.color.enabled(io::stderr().is_terminal());
    match prefetch::prefetch(&downloads, config, opts.verbose, color_stderr) {
        Ok(()) => {}
        Err(err) if err.is_broken_pipe() => return Err(err),
        Err(err) => {
            eprintln!("[nil] warning: prefetch failed: {}", err.message);
        }
    }
    Ok(())
}

/// The same packages with the same actions, whatever order xbps listed them in.
fn transaction_matches(
    approved: &[xbps::TransactionPackage],
    fresh: &[xbps::TransactionPackage],
) -> bool {
    fingerprint(approved) == fingerprint(fresh)
}

fn fingerprint(packages: &[xbps::TransactionPackage]) -> BTreeSet<String> {
    packages
        .iter()
        .map(|package| format!("{} {}", package.pkgver, package.action))
        .collect()
}

/// `-c <dir>` when the user picked a cache directory, so the final
/// xbps-install fills the same cache the prefetch did.
fn cachedir_args(opts: &GlobalOpts) -> Vec<String> {
    prefetch::cachedir_override(opts)
        .map(|dir| vec!["-c".to_string(), dir.to_string_lossy().into_owned()])
        .unwrap_or_default()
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

    #[test]
    fn a_changed_transaction_is_not_the_approved_one() {
        let parse = |text: &str| xbps::parse_dry_run(text);
        let approved = parse(
            "\
sl-5.05_1 install x86_64 https://example.org/repo 100 9469
vim-9.1_1 update x86_64 https://example.org/repo 100 800",
        );
        // The same set in another order still matches.
        let reordered = parse(
            "\
vim-9.1_1 update x86_64 https://example.org/repo 100 800
sl-5.05_1 install x86_64 https://example.org/repo 100 9469",
        );
        assert!(transaction_matches(&approved, &reordered));

        let added = parse(
            "\
sl-5.05_1 install x86_64 https://example.org/repo 100 9469
vim-9.1_1 update x86_64 https://example.org/repo 100 800
zstd-1.5.9_1 update x86_64 https://example.org/repo 100 400",
        );
        assert!(!transaction_matches(&approved, &added));

        let retargeted = parse(
            "\
sl-5.04_1 update x86_64 https://example.org/repo 100 9469
vim-9.1_1 update x86_64 https://example.org/repo 100 800",
        );
        assert!(!transaction_matches(&approved, &retargeted));
    }
}
