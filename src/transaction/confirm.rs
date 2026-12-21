use std::{collections::HashMap, io};

use crate::{
    Res,
    args::plain_args,
    cli::GlobalOpts,
    output::{stdout_columns, write_stdout},
    plan, prefetch, sizes,
    xbps::{self, Action, TransactionPackage},
};

use super::TransactionKind;

/// Shows the dry-run transaction and asks for confirmation before the
/// aria2c prefetch stage; the final xbps-install call skips its own prompt
/// once the user has answered.
pub(super) fn confirm_plan(
    plan: &DryRunPlan,
    kind: TransactionKind,
    assume_yes: bool,
    config: &prefetch::PrefetchConfig,
    color: bool,
    verbose: bool,
) -> Res<bool> {
    if assume_yes {
        return Ok(true);
    }
    let label = match kind {
        TransactionKind::Update => "updated",
        TransactionKind::Install => "installed",
    };
    write_stdout(format_args!(
        "[nil] {} packages will be {label}:\n",
        plan.packages.len()
    ))?;
    if plan.packages.is_empty() {
        // Unparseable dry-run lines: show them as they came.
        write_stdout(format_args!("{}\n", plan.output.trim_end()))?;
    } else {
        let installed =
            if plan.packages.iter().any(|p| p.action != Action::Install) {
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
    io::stdin().read_line(&mut answer)?;
    Ok(confirm_answer(&answer))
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
            eprintln!(
                "[nil] warning: dry-run failed, skipping prefetch: {}",
                err.message
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
