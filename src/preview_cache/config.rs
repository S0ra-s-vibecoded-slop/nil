use std::{collections::HashSet, env, path::PathBuf};

use crate::{
    scratch,
    xbps::conf::{
        ConfigFile, DEFAULT_ROOTDIR, load_config_files, parse_config_line,
    },
};

use super::{CACHE_FILE_NAME, CACHE_SUBDIR, RepoSource};

const DEFAULT_METADIR: &str = "var/db/xbps";

pub(super) struct RepoConfig {
    rootdir: PathBuf,
    pub(super) architecture: Option<String>,
    repositories: Vec<String>,
}

pub(super) fn load_repo_config() -> RepoConfig {
    let files = load_config_files();
    parse_repo_config(&files)
}

fn parse_repo_config(files: &[ConfigFile]) -> RepoConfig {
    let mut config = RepoConfig {
        rootdir: PathBuf::from(DEFAULT_ROOTDIR),
        architecture: None,
        repositories: Vec::new(),
    };
    let mut seen_repos = HashSet::new();
    for file in files {
        for line in file.content.lines() {
            let Some((key, value)) = parse_config_line(line) else {
                continue;
            };
            match key {
                "rootdir" if !value.is_empty() => {
                    config.rootdir = PathBuf::from(value);
                }
                "architecture" if !value.is_empty() => {
                    config.architecture = Some(value.to_string());
                }
                "repository"
                    if !value.is_empty()
                        && seen_repos.insert(value.to_string()) =>
                {
                    config.repositories.push(value.to_string());
                }
                _ => {}
            }
        }
    }
    config
}

pub(super) fn resolve_repos(
    config: &RepoConfig,
    arch: &str,
) -> Vec<RepoSource> {
    let metadir = config.rootdir.join(DEFAULT_METADIR);
    config
        .repositories
        .iter()
        .map(|uri| {
            let repodata = if uri.contains("://") {
                metadir
                    .join(remote_repo_string(uri))
                    .join(format!("{arch}-repodata"))
            } else {
                PathBuf::from(uri).join(format!("{arch}-repodata"))
            };
            RepoSource { uri: uri.clone(), repodata }
        })
        .collect()
}

fn remote_repo_string(uri: &str) -> String {
    uri.chars()
        .map(|c| if matches!(c, '.' | ':' | '/') { '_' } else { c })
        .collect()
}

pub(super) fn target_architecture(config_arch: Option<&str>) -> Option<String> {
    if let Some(arch) = env_value("XBPS_TARGET_ARCH") {
        return Some(arch);
    }
    if let Some(arch) = env_value("XBPS_ARCH") {
        return Some(arch);
    }
    if let Some(arch) = config_arch.filter(|arch| !arch.is_empty()) {
        return Some(arch.to_string());
    }
    uname_machine()
}

fn env_value(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

fn uname_machine() -> Option<String> {
    let mut uts = std::mem::MaybeUninit::<libc::utsname>::zeroed();
    if unsafe { libc::uname(uts.as_mut_ptr()) } != 0 {
        return None;
    }
    let uts = unsafe { uts.assume_init() };
    let machine = unsafe { std::ffi::CStr::from_ptr(uts.machine.as_ptr()) };
    machine.to_str().ok().map(ToOwned::to_owned)
}

pub(super) fn cache_path() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
    {
        return Some(dir.join(CACHE_SUBDIR).join(CACHE_FILE_NAME));
    }
    if let Some(home) = env::var_os("HOME").filter(|value| !value.is_empty()) {
        let home = PathBuf::from(home);
        return Some(
            home.join(".cache").join(CACHE_SUBDIR).join(CACHE_FILE_NAME),
        );
    }
    fallback_cache_dir().map(|dir| dir.join(CACHE_SUBDIR).join(CACHE_FILE_NAME))
}

/// Last resort when neither `XDG_CACHE_HOME` nor HOME is set: a directory in the
/// shared temp dir, usable only while we own it and nobody else can write to it.
fn fallback_cache_dir() -> Option<PathBuf> {
    scratch::private_dir("nil-cache")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_repo_config_precedence() {
        let files = vec![
            ConfigFile {
                content: "repository=https://a.example/repo\nrootdir=/mnt\n"
                    .into(),
            },
            ConfigFile {
                content:
                    "architecture=aarch64\nrepository=https://a.example/repo\n"
                        .into(),
            },
        ];
        let config = parse_repo_config(&files);
        assert_eq!(config.rootdir, PathBuf::from("/mnt"));
        assert_eq!(config.architecture.as_deref(), Some("aarch64"));
        // The repeated repository is kept once, where it first appeared.
        assert_eq!(config.repositories, vec!["https://a.example/repo"]);
        assert_eq!(
            remote_repo_string("https://a.example:8080/repo/x86_64"),
            "https___a_example_8080_repo_x86_64"
        );
    }
}
