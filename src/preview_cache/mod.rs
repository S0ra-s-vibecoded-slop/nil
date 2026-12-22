mod build;
mod config;
mod format;
mod repodata;
mod store;

use std::{fs, path::PathBuf, time::UNIX_EPOCH};

use build::build_cache;
use config::{
    cache_path, load_repo_config, resolve_repos, target_architecture,
};
use store::{cache_is_current, load_cache};

pub(crate) use format::humanize_number;

const CACHE_FILE_NAME: &str = "preview-v1.cache";
const CACHE_SUBDIR: &str = "nil";

pub fn lookup(package: &str, verbose: bool) -> Option<String> {
    let state = cache_state()?;
    if let Some(cache) = load_cache(&state.path, state.fingerprint) {
        return cache.lookup(package);
    }
    if let Err(err) = build_cache(&state, verbose) {
        warn(verbose, &format!("preview cache build failed: {err}"));
        return None;
    }
    let cache = load_cache(&state.path, state.fingerprint)?;
    cache.lookup(package)
}

pub fn prewarm(verbose: bool) {
    let Some(state) = cache_state() else {
        return;
    };
    if cache_is_current(&state.path, state.fingerprint) {
        return;
    }
    match build_cache(&state, verbose) {
        Ok(()) => {
            if verbose {
                eprintln!("[nil] built preview cache");
            }
        }
        Err(err) => {
            warn(verbose, &format!("preview cache build failed: {err}"));
        }
    }
}

fn warn(verbose: bool, message: &str) {
    if verbose {
        eprintln!("[nil] warning: {message}");
    }
}

pub(super) struct CacheState {
    path: PathBuf,
    fingerprint: u64,
    repos: Vec<RepoSource>,
}

pub(super) struct RepoSource {
    pub(super) uri: String,
    pub(super) repodata: PathBuf,
}

fn cache_state() -> Option<CacheState> {
    let config = load_repo_config();
    let arch = target_architecture(config.architecture.as_deref())?;
    let repos = resolve_repos(&config, &arch);
    if repos.is_empty() {
        return None;
    }
    let path = cache_path()?;
    let fingerprint = fingerprint(&arch, &repos);
    Some(CacheState { path, fingerprint, repos })
}

struct Fingerprint(u64);

impl Fingerprint {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x100_0000_01b3);
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.write(&value.to_le_bytes());
    }
}

fn fingerprint(arch: &str, repos: &[RepoSource]) -> u64 {
    let mut hasher = Fingerprint::new();
    hasher.write(arch.as_bytes());
    for repo in repos {
        hasher.write(repo.uri.as_bytes());
        hasher.write(repo.repodata.to_string_lossy().as_bytes());
        match fs::metadata(&repo.repodata) {
            Ok(meta) => {
                hasher.write(&[1]);
                hasher.write_u64(meta.len());
                if let Ok(modified) = meta.modified()
                    && let Ok(duration) = modified.duration_since(UNIX_EPOCH)
                {
                    hasher.write_u64(duration.as_secs());
                    hasher.write(&duration.subsec_nanos().to_le_bytes());
                }
            }
            Err(_) => hasher.write(&[0]),
        }
    }
    hasher.0
}
