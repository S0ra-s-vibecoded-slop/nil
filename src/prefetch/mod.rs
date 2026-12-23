use crate::{Res, output::write_stdout, xbps::TransactionPackage};

mod aria2;
mod config;
mod files;

use aria2::run_aria2c;
use files::{missing_packages, remove_incomplete};

pub(crate) use config::{
    PrefetchConfig, cachedir_override, config_if_enabled, requested,
};
pub(crate) use files::package_cached;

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
    download(&missing, config, verbose, color)?;
    Ok(())
}

/// Runs aria2c, retrying once with half the jobs when a mirror throttles us.
/// Whatever is still missing is dropped afterwards, or xbps would find a
/// half-written pair in the cache and fail verification on it. A successful run
/// needs no cleanup: aria2c removes the control file of every download it
/// finishes, so anything left over is another run's work in progress.
fn download(
    packages: &[TransactionPackage],
    config: &PrefetchConfig,
    verbose: bool,
    color: bool,
) -> Res<()> {
    let first =
        run_aria2c(packages, config.jobs, &config.cachedir, verbose, color);
    if first.is_ok() {
        return Ok(());
    }
    let err = first.unwrap_err();
    let missing = missing_packages(&config.cachedir, packages);
    let retry_jobs = config.jobs / 2;
    if missing.is_empty() || retry_jobs < 1 {
        remove_incomplete(&config.cachedir, &missing);
        return Err(err);
    }

    // Some mirrors (repo-default.voidlinux.org among them) answer excess
    // concurrent connections with HTTP 429; retrying the files that never
    // arrived with half the jobs stays under their limit.
    let noun = if missing.len() == 1 { "package" } else { "packages" };
    write_stdout(format_args!(
        "[nil] {} {noun} still missing; retrying with -j {retry_jobs}\n",
        missing.len()
    ))?;
    let retry =
        run_aria2c(&missing, retry_jobs, &config.cachedir, verbose, color);
    if retry.is_err() {
        let still = missing_packages(&config.cachedir, &missing);
        remove_incomplete(&config.cachedir, &still);
    }
    retry
}
