use crate::{Res, output::write_stdout, xbps::TransactionPackage};

mod aria2;
mod config;
mod files;

use aria2::run_aria2c;
use files::{missing_packages, remove_control_files};

pub(crate) use config::{PrefetchConfig, config_if_enabled};

pub(crate) fn prefetch(
    packages: &[TransactionPackage],
    config: &PrefetchConfig,
    verbose: bool,
    color: bool,
) -> Res<()> {
    if packages.is_empty() {
        return Ok(());
    }
    let missing = missing_packages(&config.cachedir, packages);
    if missing.is_empty() {
        write_stdout(format_args!(
            "[nil] all {} packages are already cached\n",
            packages.len()
        ))?;
        return Ok(());
    }
    write_stdout(format_args!(
        "[nil] prefetching {} packages (jobs={})\n",
        missing.len(),
        config.jobs
    ))?;
    if let Err(err) =
        run_aria2c(&missing, config.jobs, &config.cachedir, verbose, color)
    {
        // Some mirrors (repo-default.voidlinux.org among them) answer excess
        // concurrent connections with HTTP 429; retry the files that never
        // arrived with half the jobs, which stays under their limit.
        let still_missing = missing_packages(&config.cachedir, &missing);
        let retry_jobs = config.jobs / 2;
        if still_missing.is_empty() || retry_jobs < 1 {
            return Err(err);
        }
        let noun =
            if still_missing.len() == 1 { "package" } else { "packages" };
        write_stdout(format_args!(
            "[nil] {n} {noun} still missing; retrying with -j {retry_jobs}\n",
            n = still_missing.len()
        ))?;
        run_aria2c(
            &still_missing,
            retry_jobs,
            &config.cachedir,
            verbose,
            color,
        )?;
    }
    remove_control_files(&config.cachedir, packages);
    Ok(())
}
