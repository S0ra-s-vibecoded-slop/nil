use std::{collections::BTreeMap, fs, path::Path, process};

use crate::plist;

use super::{
    CACHE_FILE_NAME, CacheState, RepoSource, format::render_package,
    repodata::read_index_plist, store::serialize_cache, warn,
};

pub(super) fn build_cache(
    state: &CacheState,
    verbose: bool,
) -> Result<(), String> {
    ensure_cache_parent(&state.path)?;
    let mut packages = BTreeMap::new();
    for repo in &state.repos {
        if !repo.repodata.is_file() {
            continue;
        }
        let repo_packages = match read_repo_packages(repo) {
            Ok(repo_packages) => repo_packages,
            Err(err) => {
                warn(
                    verbose,
                    &format!(
                        "skipping preview cache repo {}: {err}",
                        repo.repodata.display()
                    ),
                );
                continue;
            }
        };
        for (pkgver, rendered) in repo_packages {
            packages.entry(pkgver).or_insert(rendered);
        }
    }
    if packages.is_empty() {
        return Err("no remote packages available".into());
    }
    let bytes = serialize_cache(state.fingerprint, &packages)?;
    write_cache_file(&state.path, &bytes)
}

fn read_repo_packages(
    repo: &RepoSource,
) -> Result<BTreeMap<String, String>, String> {
    let mut packages = BTreeMap::new();
    let index = read_index_plist(&repo.repodata)?;
    plist::parse_index_packages(&index, |pkgname, fields| {
        if let Some((pkgver, rendered)) =
            render_package(pkgname, &repo.uri, fields)
        {
            packages.entry(pkgver).or_insert(rendered);
        }
    })?;
    Ok(packages)
}

fn ensure_cache_parent(path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "preview cache path has no parent".to_string())?;
    fs::create_dir_all(parent).map_err(|err| {
        format!("failed to create cache directory {}: {err}", parent.display())
    })?;
    Ok(())
}

fn write_cache_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp =
        path.with_file_name(format!("{CACHE_FILE_NAME}.tmp-{}", process::id()));
    if let Err(err) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(format!(
            "failed to write preview cache {}: {err}",
            tmp.display()
        ));
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!(
            "failed to replace preview cache {}: {err}",
            path.display()
        ));
    }
    Ok(())
}
