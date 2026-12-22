mod confirm;

use std::{
    collections::BTreeSet,
    ffi::OsString,
    io::{self, IsTerminal, Write as _},
    time::{Duration, Instant},
};

use crate::{
    Res,
    args::{append_yes, plain_args},
    cli::GlobalOpts,
    output::write_stdout,
    prefetch, xbps,
};

use confirm::{DryRunPlan, confirm_plan, dry_run_plan};

/// Rounds of "confirm, prefetch, re-check" before the final call goes out
/// anyway. A repository churning every second would otherwise keep us here.
const MAX_ROUNDS: usize = 3;

/// Attempts at the re-check dry run before giving up on it. A dry run that
/// fails is usually a transient mirror or lock problem, and the next one often
/// works.
const RECHECK_ATTEMPTS: usize = 2;

pub(crate) fn run_install_transaction(
    flags: &[String],
    packages: &[String],
    opts: &GlobalOpts,
    color: bool,
) -> Res<()> {
    let cache_args = cachedir_args(opts);
    let Some(config) = prefetch::config_if_enabled(opts) else {
        let args = install_args(&["-S"], flags, &cache_args, packages);
        return xbps::run_elevated("xbps-install", &args, opts.verbose);
    };

    let mut sync_args = plain_args(&["-S"]);
    append_yes(&mut sync_args, opts.yes);
    xbps::run_elevated("xbps-install", &sync_args, opts.verbose)?;

    let Some(mut plan) = dry_run_plan(flags, packages, opts, true) else {
        // No plan to confirm: let xbps-install ask for itself.
        let args = install_args(&[], flags, &cache_args, packages);
        return xbps::run_elevated("xbps-install", &args, opts.verbose);
    };
    if plan.output_empty {
        write_stdout(format_args!("No operations to be done.\n"))?;
        return Ok(());
    }

    let started = Instant::now();
    // Only a re-check that matched makes the final call safe to run with -y.
    let mut validated = false;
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
        // we downloaded.
        if opts.yes || round + 1 == MAX_ROUNDS {
            break;
        }
        match recheck(&plan, flags, packages, opts) {
            Recheck::Matched => {
                validated = true;
                break;
            }
            Recheck::Changed(fresh) => plan = fresh,
            // Nothing left to do, so nothing to confirm or install.
            Recheck::Empty => {
                write_stdout(format_args!("No operations to be done.\n"))?;
                return Ok(());
            }
            Recheck::Failed => break,
        }
    }

    let mut final_flags = flags.to_vec();
    if validated || opts.yes {
        final_flags.push("-y".to_string());
    } else {
        // The transaction is no longer the one that was confirmed, so xbps asks
        // for itself. It reads stdin and answers no at end of file.
        eprintln!("[nil] xbps will confirm the transaction again.");
    }
    let args = install_args(&[], &final_flags, &cache_args, packages);
    let result = xbps::run_elevated("xbps-install", &args, opts.verbose);
    report_elapsed(started);
    result
}

/// What the transaction looks like after the prefetch.
enum Recheck {
    /// Still the transaction that was confirmed.
    Matched,
    /// A different one, to be confirmed before anything else runs.
    Changed(DryRunPlan),
    /// Nothing left to do.
    Empty,
    /// The dry run failed every time, so what will run is unknown.
    Failed,
}

fn recheck(
    approved: &DryRunPlan,
    flags: &[String],
    packages: &[String],
    opts: &GlobalOpts,
) -> Recheck {
    for attempt in 0..RECHECK_ATTEMPTS {
        // Only the last attempt reports its failure; the others are retried.
        let last = attempt + 1 == RECHECK_ATTEMPTS;
        let Some(fresh) = dry_run_plan(flags, packages, opts, last) else {
            continue;
        };
        if fresh.output_empty {
            return Recheck::Empty;
        }
        if transaction_matches(&approved.packages, &fresh.packages) {
            return Recheck::Matched;
        }
        return Recheck::Changed(fresh);
    }
    Recheck::Failed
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

/// The same packages with the same actions, in any repository and architecture,
/// whatever order xbps listed them in.
fn transaction_matches(
    approved: &[xbps::TransactionPackage],
    fresh: &[xbps::TransactionPackage],
) -> bool {
    fingerprint(approved) == fingerprint(fresh)
}

fn fingerprint(packages: &[xbps::TransactionPackage]) -> BTreeSet<String> {
    packages
        .iter()
        .map(|package| {
            format!(
                "{} {} {} {}",
                package.pkgver, package.action, package.arch, package.repo
            )
        })
        .collect()
}

/// `-c <dir>` when the user picked a cache directory, so the final
/// xbps-install fills the same cache the prefetch did.
fn cachedir_args(opts: &GlobalOpts) -> Vec<OsString> {
    prefetch::cachedir_override(opts)
        .map(|dir| vec![OsString::from("-c"), dir.into_os_string()])
        .unwrap_or_default()
}

/// The arguments of an `xbps-install` call: a prefix, our flags, the cache
/// directory, then the packages. The cachedir stays an `OsString`, because nil
/// checks and cleans the real path and a lossy copy could name another one.
fn install_args(
    prefix: &[&str],
    flags: &[String],
    cache_args: &[OsString],
    packages: &[String],
) -> Vec<OsString> {
    let mut args: Vec<OsString> = prefix.iter().map(OsString::from).collect();
    args.extend(flags.iter().map(OsString::from));
    args.extend(cache_args.iter().cloned());
    args.extend(packages.iter().map(OsString::from));
    args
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

        // The same pkgvers out of another repository, or for another machine.
        let elsewhere = parse(
            "\
sl-5.05_1 install i686 https://example.org/repo 100 9469
vim-9.1_1 update x86_64 https://example.org/mirror 100 800",
        );
        assert!(!transaction_matches(&approved, &elsewhere));
    }

    #[test]
    fn the_cache_directory_reaches_the_children_whole() {
        use std::os::unix::ffi::OsStringExt;

        let dir =
            OsString::from_vec(vec![b'/', b'c', b'a', b'c', b'h', b'e', 0xff]);
        let args = install_args(
            &["-S"],
            &["-y".to_string()],
            &[OsString::from("-c"), dir.clone()],
            &["sl".to_string()],
        );
        assert_eq!(
            args,
            vec![
                OsString::from("-S"),
                OsString::from("-y"),
                OsString::from("-c"),
                dir,
                OsString::from("sl"),
            ]
        );
    }
}
