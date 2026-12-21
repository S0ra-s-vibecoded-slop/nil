use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

use crate::{Res, elevate, scratch::Scratch, xbps::TransactionPackage};

// xbps adds 512 bytes per package for its `.sig2` signature file.
const SIGNATURE_SIZE: u64 = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DownloadItem {
    pub(super) url: String,
    pub(super) path: PathBuf,
    pub(super) expected_size: u64,
}

pub(crate) fn missing_packages(
    cachedir: &Path,
    packages: &[TransactionPackage],
) -> Vec<TransactionPackage> {
    packages
        .iter()
        .filter(|package| !package_cached(cachedir, package))
        .cloned()
        .collect()
}

// xbps only skips its own download phase when both the package archive and
// its `.sig2` signature are in the cache (`xbps_remote_binpkg_exists`). An
// `.aria2` control file means the download never finished, so the pair is not
// usable and xbps would only fail verification on it.
pub(crate) fn package_cached(
    cachedir: &Path,
    package: &TransactionPackage,
) -> bool {
    artifact_cached(cachedir, &package.filename())
        && artifact_cached(cachedir, &package.signature_filename())
}

fn artifact_cached(cachedir: &Path, name: &str) -> bool {
    cachedir.join(name).is_file()
        && !cachedir.join(format!("{name}.aria2")).exists()
}

pub(super) fn download_items(
    cachedir: &Path,
    packages: &[TransactionPackage],
) -> Vec<DownloadItem> {
    let mut items = Vec::new();
    for package in packages {
        let package_path = cachedir.join(package.filename());
        if !artifact_cached(cachedir, &package.filename()) {
            items.push(DownloadItem {
                url: package.url(),
                path: package_path,
                expected_size: package.download_size,
            });
        }
        let signature_path = cachedir.join(package.signature_filename());
        if !artifact_cached(cachedir, &package.signature_filename()) {
            items.push(DownloadItem {
                url: package.signature_url(),
                path: signature_path,
                expected_size: SIGNATURE_SIZE,
            });
        }
    }
    items
}

/// Drops half-downloaded artifacts, so a failed prefetch leaves xbps something
/// to fetch instead of a broken pair it would only fail to verify. Only the
/// failure paths call this: aria2c removes the control file of every download it
/// finishes, so after a success anything left in the cache belongs to another
/// nil run still writing it.
pub(super) fn remove_incomplete(
    cachedir: &Path,
    packages: &[TransactionPackage],
) {
    let Ok(mut command) = elevate::elevated("rm") else {
        return;
    };
    command.arg("-f");
    for package in packages {
        let names = [
            format!("{}.aria2", package.filename()),
            format!("{}.aria2", package.signature_filename()),
            package.filename(),
            package.signature_filename(),
        ];
        for name in names {
            command.arg(cachedir.join(name));
        }
    }
    let _ = command.status();
}

pub(super) struct TempList {
    scratch: Scratch,
}

impl TempList {
    pub(super) fn new(items: &[DownloadItem]) -> Res<Self> {
        let mut scratch = Scratch::create("nil-prefetch", ".list")?;
        let mut content = String::new();
        for item in items {
            writeln!(content, "{}", item.url)
                .expect("writing to String cannot fail");
        }
        scratch.write(&content)?;
        Ok(Self { scratch })
    }

    pub(super) fn path(&self) -> &Path {
        self.scratch.path()
    }
}

#[cfg(test)]
mod tests {
    use std::{env, fs, process};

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
    fn incomplete_downloads_are_not_cached() {
        let dir = temp_dir("partial");
        let packages = crate::xbps::parse_dry_run(
            "sl-5.05_1 install x86_64 https://example.org/repo 100 9469",
        );
        fs::write(dir.join(packages[0].filename()), b"cached").unwrap();
        fs::write(dir.join(packages[0].signature_filename()), b"signature")
            .unwrap();
        // aria2c keeps a control file around until the download finishes.
        fs::write(dir.join(format!("{}.aria2", packages[0].filename())), b"")
            .unwrap();
        assert_eq!(missing_packages(&dir, &packages).len(), 1);

        let items = download_items(&dir, &packages);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].url, packages[0].url());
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
