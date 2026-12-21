use std::{
    env,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    process,
};

use crate::{Res, elevate, xbps::TransactionPackage};

// xbps adds 512 bytes per package for its `.sig2` signature file.
const SIGNATURE_SIZE: u64 = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DownloadItem {
    pub(super) url: String,
    pub(super) path: PathBuf,
    pub(super) expected_size: u64,
}

// xbps only skips its own download phase when both the package archive and
// its `.sig2` signature are in the cache (`xbps_remote_binpkg_exists`).
pub(super) fn missing_packages(
    cachedir: &Path,
    packages: &[TransactionPackage],
) -> Vec<TransactionPackage> {
    packages
        .iter()
        .filter(|package| !package_cached(cachedir, package))
        .cloned()
        .collect()
}

fn package_cached(cachedir: &Path, package: &TransactionPackage) -> bool {
    cachedir.join(package.filename()).exists()
        && cachedir.join(package.signature_filename()).exists()
}

pub(super) fn download_items(
    cachedir: &Path,
    packages: &[TransactionPackage],
) -> Vec<DownloadItem> {
    let mut items = Vec::new();
    for package in packages {
        let package_path = cachedir.join(package.filename());
        if !package_path.exists() {
            items.push(DownloadItem {
                url: package.url(),
                path: package_path,
                expected_size: package.download_size,
            });
        }
        let signature_path = cachedir.join(package.signature_filename());
        if !signature_path.exists() {
            items.push(DownloadItem {
                url: package.signature_url(),
                path: signature_path,
                expected_size: SIGNATURE_SIZE,
            });
        }
    }
    items
}

pub(super) fn remove_control_files(
    cachedir: &Path,
    packages: &[TransactionPackage],
) {
    let Ok(mut command) = elevate::elevated("rm") else {
        return;
    };
    command.arg("-f");
    for package in packages {
        command.arg(cachedir.join(format!("{}.aria2", package.filename())));
        command.arg(
            cachedir.join(format!("{}.aria2", package.signature_filename())),
        );
    }
    let _ = command.status();
}

pub(super) struct TempList {
    path: PathBuf,
}

impl TempList {
    pub(super) fn new(items: &[DownloadItem]) -> Res<Self> {
        let path =
            env::temp_dir().join(format!("nil-prefetch-{}", process::id()));
        let mut content = String::new();
        for item in items {
            writeln!(content, "{}", item.url)
                .expect("writing to String cannot fail");
        }
        if let Err(err) = fs::write(&path, content) {
            let _ = fs::remove_file(&path);
            return Err(err.into());
        }
        Ok(Self { path })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempList {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_packages_missing_from_the_cache() {
        let dir = temp_dir("missing");
        let packages = crate::xbps::parse_dry_run(
            "\
sl-5.05_1 install x86_64 https://example.org/repo 100 9469
vim-9.1_1 install x86_64 https://example.org/repo 100 9469",
        );
        fs::write(dir.join(packages[0].filename()), b"cached").unwrap();
        // Without the signature xbps would still download it itself.
        assert_eq!(missing_packages(&dir, &packages).len(), 2);
        fs::write(dir.join(packages[0].signature_filename()), b"signature")
            .unwrap();
        let missing = missing_packages(&dir, &packages);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].pkgver, "vim-9.1_1");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn downloads_only_missing_packages_and_signatures() {
        let dir = temp_dir("items");
        let packages = crate::xbps::parse_dry_run(
            "\
sl-5.05_1 install x86_64 https://example.org/repo 100 900
vim-9.1_1 install x86_64 https://example.org/repo 100 800",
        );
        fs::write(dir.join(packages[0].filename()), b"cached").unwrap();
        fs::write(dir.join(packages[1].signature_filename()), b"signature")
            .unwrap();
        let items = download_items(&dir, &packages);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].url, packages[0].signature_url());
        assert_eq!(items[0].path, dir.join(packages[0].signature_filename()));
        assert_eq!(items[0].expected_size, SIGNATURE_SIZE);
        assert_eq!(items[1].url, packages[1].url());
        assert_eq!(items[1].path, dir.join(packages[1].filename()));
        assert_eq!(items[1].expected_size, 800);
        let list = TempList::new(&items).unwrap();
        assert_eq!(
            fs::read_to_string(list.path()).unwrap(),
            format!("{}\n{}\n", items[0].url, items[1].url)
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    fn temp_dir(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};

        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = env::temp_dir().join(format!(
            "nil-prefetch-{name}-{}-{}",
            process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
