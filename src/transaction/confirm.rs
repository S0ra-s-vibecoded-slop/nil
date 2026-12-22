use std::{collections::HashMap, io};

use crate::{
    Res,
    args::plain_args,
    cli::GlobalOpts,
    output::{stdout_columns, write_stdout},
    plan, prefetch, sizes,
    xbps::{self, Action, TransactionPackage},
};

/// Shows the dry-run transaction and asks for confirmation before the
/// aria2c prefetch stage; the final xbps-install call skips its own prompt
/// once the user has answered.
pub(super) fn confirm_plan(
    plan: &DryRunPlan,
    assume_yes: bool,
    config: &prefetch::PrefetchConfig,
    color: bool,
    verbose: bool,
) -> Res<bool> {
    if assume_yes {
        return Ok(true);
    }
    if plan.packages.is_empty() {
        // Unparseable dry-run lines: show them as they came.
        write_stdout(format_args!("{}\n", plan.output.trim_end()))?;
    } else {
        write_stdout(format_args!("{}\n", action_summary(&plan.packages)))?;
        let installed = if plan
            .packages
            .iter()
            .any(|package| shows_old_version(&package.action))
        {
            xbps::installed_versions(verbose)
        } else {
            HashMap::new()
        };
        let body =
            plan::render(&plan.packages, &installed, color, stdout_columns());
        write_stdout(format_args!("{body}\n"))?;
        let sizes = sizes::measure(
            &plan.packages,
            &config.cachedir,
            &config.rootdir,
            verbose,
        );
        let summary = sizes.render();
        if !summary.is_empty() {
            write_stdout(format_args!("\n{summary}\n"))?;
        }
    }
    // Prompt on stderr so it stays visible when stdout is piped.
    eprint!("[nil] proceed? [Y/n] ");
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer)? == 0 {
        // Ctrl-D: nothing was typed, so nothing was agreed to.
        return Ok(false);
    }
    Ok(confirm_answer(&answer))
}

/// The old version column only means something for packages that replace an
/// installed one.
fn shows_old_version(action: &Action) -> bool {
    matches!(action, Action::Update | Action::Downgrade | Action::Remove)
}

/// "[nil] 2 packages will be installed, 1 package will be removed:", following
/// the summary xbps prints for a transaction.
fn action_summary(packages: &[TransactionPackage]) -> String {
    const COUNTED: [(Action, &str); 7] = [
        (Action::Install, "installed"),
        (Action::Update, "updated"),
        (Action::Reinstall, "reinstalled"),
        (Action::Downgrade, "downgraded"),
        (Action::Remove, "removed"),
        (Action::Configure, "configured"),
        (Action::Hold, "on hold"),
    ];
    let parts = COUNTED
        .iter()
        .filter_map(|(action, word)| {
            let count = packages.iter().filter(|p| &p.action == action).count();
            (count > 0).then(|| {
                format!(
                    "{count} package{} will be {word}",
                    if count == 1 { "" } else { "s" }
                )
            })
        })
        .collect::<Vec<_>>();
    if parts.is_empty() {
        return format!("[nil] {} packages:", packages.len());
    }
    format!("[nil] {}:", parts.join(", "))
}

fn confirm_answer(answer: &str) -> bool {
    let answer = answer.trim().to_ascii_lowercase();
    !(answer == "n" || answer == "no")
}

pub(super) struct DryRunPlan {
    pub(super) packages: Vec<TransactionPackage>,
    pub(super) output: String,
    pub(super) output_empty: bool,
}

pub(super) fn dry_run_plan(
    flags: &[String],
    packages: &[String],
    opts: &GlobalOpts,
    warn: bool,
) -> Option<DryRunPlan> {
    let mut args = plain_args(&["-n"]);
    args.extend(flags.iter().cloned());
    args.extend(packages.iter().cloned());
    match xbps::run_output("xbps-install", &args, opts.verbose) {
        Ok(output) => {
            let output_empty = output.trim().is_empty();
            if opts.verbose && !output_empty {
                eprintln!("[nil] dry-run output:\n{}", output.trim_end());
            }
            Some(DryRunPlan {
                packages: xbps::parse_dry_run(&output),
                output: output.clone(),
                output_empty,
            })
        }
        Err(err) => {
            if warn {
                eprintln!("[nil] warning: dry-run failed: {}", err.message);
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xbps::parse_dry_run;

    #[test]
    fn confirm_answers_default_to_yes() {
        assert!(confirm_answer(""));
        assert!(confirm_answer("\n"));
        assert!(confirm_answer("Y"));
        assert!(confirm_answer(" yes "));
        assert!(confirm_answer("huh?"));
        assert!(!confirm_answer("n"));
        assert!(!confirm_answer("NO\n"));
    }

    #[test]
    fn summarizes_every_action_in_the_transaction() {
        let packages = parse_dry_run(
            "\
sl-5.05_1 install x86_64 https://example.org/repo 10 20
vim-9.1_1 update x86_64 https://example.org/repo 10 20
zstd-1.6_1 remove x86_64 https://example.org/repo 10 20",
        );
        assert_eq!(
            action_summary(&packages),
            "[nil] 1 package will be installed, 1 package will be updated, \
             1 package will be removed:"
        );
        assert_eq!(action_summary(&[]), "[nil] 0 packages:");
    }

    #[test]
    fn uncounted_actions_still_show_a_count() {
        let packages = parse_dry_run(
            "sl-5.05_1 wobble x86_64 https://example.org/repo 10 20",
        );
        assert_eq!(action_summary(&packages), "[nil] 1 packages:");
    }
}
