use std::{collections::HashMap, fmt::Write as _, fs, path::Path};

use crate::{
    plist::{self, Value},
    preview_cache::humanize_number,
    xbps::{Action, TransactionPackage, split_pkgver},
};

const PKGDB_PATH: &str = "var/db/xbps/pkgdb-0.38.plist";
const DOWNLOAD_OVERHEAD: u64 = 512;
const LABEL_WIDTH: usize = 30;
const SIZE_WIDTH: usize = 6;

/// Transaction disk metrics matching `xbps-install`'s size summary.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TransactionSizes {
    download: u64,
    required: u64,
    freed: u64,
    available: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InstalledPackage {
    installed_size: u64,
    preserve: bool,
}

pub(crate) fn measure(
    packages: &[TransactionPackage],
    cachedir: &Path,
    rootdir: &Path,
    verbose: bool,
) -> TransactionSizes {
    let installed = if packages.iter().any(|p| replaces_installed(p.action)) {
        read_pkgdb(rootdir, verbose)
    } else {
        HashMap::new()
    };
    let is_cached = |package: &TransactionPackage| {
        cachedir.join(package.filename()).is_file()
    };
    compute_sizes(packages, is_cached, &installed, disk_available(rootdir))
}

impl TransactionSizes {
    pub(crate) fn render(&self) -> String {
        let rows = [
            ("Size to download:", self.download),
            ("Size required on disk:", self.required),
            ("Size freed on disk:", self.freed),
            ("Space available on disk:", self.available),
        ];
        let mut out = String::new();
        for (label, value) in rows {
            if value == 0 {
                continue;
            }
            let size =
                humanize_number(i64::try_from(value).unwrap_or(i64::MAX));
            let _ = writeln!(out, "{label:<LABEL_WIDTH$}{size:>SIZE_WIDTH$}");
        }
        out.trim_end_matches('\n').to_string()
    }
}

// xbps only credits the old installed size when an update rewrites a
// package without preserving its files; installs, reinstalls, and preserved
// updates count the full new installed size.
fn replaces_installed(action: Action) -> bool {
    matches!(action, Action::Update | Action::Downgrade)
}

fn compute_sizes(
    packages: &[TransactionPackage],
    is_cached: impl Fn(&TransactionPackage) -> bool,
    installed: &HashMap<String, InstalledPackage>,
    available: u64,
) -> TransactionSizes {
    let mut download = 0_u64;
    let mut new_installed = 0_u64;
    let mut old_installed = 0_u64;
    for package in packages {
        if !is_cached(package) {
            download = download
                .saturating_add(package.download_size)
                .saturating_add(DOWNLOAD_OVERHEAD);
        }
        new_installed = new_installed.saturating_add(package.installed_size);
        if !replaces_installed(package.action) {
            continue;
        }
        let name = split_pkgver(&package.pkgver)
            .map_or(package.pkgver.as_str(), |(name, _)| name);
        if let Some(old) = installed.get(name).filter(|old| !old.preserve) {
            old_installed = old_installed.saturating_add(old.installed_size);
        }
    }
    let (required, freed) = net_installed_size(new_installed, old_installed);
    TransactionSizes { download, required, freed, available }
}

fn net_installed_size(new_installed: u64, old_installed: u64) -> (u64, u64) {
    if new_installed > old_installed {
        (new_installed - old_installed, 0)
    } else {
        (0, old_installed - new_installed)
    }
}

fn read_pkgdb(
    rootdir: &Path,
    verbose: bool,
) -> HashMap<String, InstalledPackage> {
    let path = rootdir.join(PKGDB_PATH);
    let content = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(err) => {
            if verbose {
                eprintln!(
                    "[nil] warning: cannot read {}: {err}",
                    path.display()
                );
            }
            return HashMap::new();
        }
    };
    parse_pkgdb(&content).unwrap_or_else(|err| {
        if verbose {
            eprintln!("[nil] warning: cannot parse {}: {err}", path.display());
        }
        HashMap::new()
    })
}

fn parse_pkgdb(
    input: &str,
) -> Result<HashMap<String, InstalledPackage>, String> {
    let mut installed = HashMap::new();
    plist::parse_index_packages(input, |name, fields| {
        let installed_size = fields
            .iter()
            .find_map(|(key, value)| {
                if key == "installed_size" { value_u64(value) } else { None }
            })
            .unwrap_or(0);
        let preserve = fields.iter().any(|(key, value)| {
            key == "preserve" && matches!(value, Value::Bool(true))
        });
        installed.insert(
            name.to_string(),
            InstalledPackage { installed_size, preserve },
        );
    })?;
    Ok(installed)
}

fn value_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(number) => u64::try_from(*number).ok(),
        _ => None,
    }
}

#[cfg(unix)]
fn disk_available(rootdir: &Path) -> u64 {
    use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};

    let Ok(path) = CString::new(rootdir.as_os_str().as_bytes()) else {
        return 0;
    };
    let mut stats = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: path is NUL-terminated and stats points to writable memory.
    if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return 0;
    }
    // SAFETY: statvfs succeeded and initialized stats.
    let stats = unsafe { stats.assume_init() };
    let bytes =
        u128::from(stats.f_bfree).saturating_mul(u128::from(stats.f_bsize));
    u64::try_from(bytes).unwrap_or(u64::MAX)
}

#[cfg(not(unix))]
fn disk_available(_rootdir: &Path) -> u64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xbps::parse_dry_run;

    fn package(
        pkgver: &str,
        action: &str,
        installed_size: u64,
        download_size: u64,
    ) -> TransactionPackage {
        let line = format!(
            "{pkgver} {action} x86_64 https://example.org/repo \
             {installed_size} {download_size}"
        );
        parse_dry_run(&line).into_iter().next().expect("one package")
    }

    fn installed(
        entries: &[(&str, u64, bool)],
    ) -> HashMap<String, InstalledPackage> {
        entries
            .iter()
            .map(|(name, installed_size, preserve)| {
                (
                    (*name).to_string(),
                    InstalledPackage {
                        installed_size: *installed_size,
                        preserve: *preserve,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn parses_installed_sizes_and_preserve_from_pkgdb() {
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>7zip</key><dict>
  <key>installed_size</key><integer>2802302</integer>
  <key>preserve</key><true/>
</dict>
<key>sl</key><dict>
  <key>installed_size</key><integer>36429</integer>
</dict>
</dict></plist>"#;
        let map = parse_pkgdb(plist).unwrap();
        assert_eq!(
            map.get("7zip"),
            Some(&InstalledPackage {
                installed_size: 2_802_302,
                preserve: true,
            })
        );
        assert_eq!(
            map.get("sl"),
            Some(&InstalledPackage { installed_size: 36_429, preserve: false })
        );
    }

    #[test]
    fn sums_download_and_install_sizes_like_xbps() {
        let packages = [
            package("sl-5.06_1", "install", 36_429, 9_469),
            package("vim-9.2_1", "install", 2_000, 1_000),
        ];
        let missing =
            compute_sizes(&packages, |_| false, &HashMap::new(), 100_000);
        assert_eq!(
            missing,
            TransactionSizes {
                download: 9_469 + 1_000 + 2 * 512,
                required: 38_429,
                freed: 0,
                available: 100_000,
            }
        );
        let cached =
            compute_sizes(&packages, |_| true, &HashMap::new(), 100_000);
        assert_eq!(cached.download, 0);
        assert_eq!(cached.required, 38_429);
    }

    #[test]
    fn updates_credit_the_old_installed_size_unless_preserved() {
        let packages = [package("sl-5.06_1", "update", 20, 10)];
        let normal = compute_sizes(
            &packages,
            |_| true,
            &installed(&[("sl", 50, false)]),
            0,
        );
        assert_eq!((normal.required, normal.freed), (0, 30));
        let grown = compute_sizes(
            &packages,
            |_| true,
            &installed(&[("sl", 10, false)]),
            0,
        );
        assert_eq!((grown.required, grown.freed), (10, 0));
        let preserved = compute_sizes(
            &packages,
            |_| true,
            &installed(&[("sl", 50, true)]),
            0,
        );
        assert_eq!((preserved.required, preserved.freed), (20, 0));
        let reinstall = compute_sizes(
            &[package("sl-5.06_1", "reinstall", 20, 10)],
            |_| true,
            &installed(&[("sl", 50, false)]),
            0,
        );
        assert_eq!((reinstall.required, reinstall.freed), (20, 0));
    }

    #[test]
    fn renders_the_xbps_size_block() {
        let sizes = TransactionSizes {
            download: 9_981,
            required: 36_429,
            freed: 0,
            available: 23_516_257,
        };
        assert_eq!(
            sizes.render(),
            "\
Size to download:              9981B
Size required on disk:          36KB
Space available on disk:        22MB"
        );
    }

    #[test]
    fn omits_zero_size_lines() {
        let sizes = TransactionSizes {
            download: 0,
            required: 36_429,
            freed: 0,
            available: 0,
        };
        assert_eq!(sizes.render(), "Size required on disk:          36KB");
    }
}
