use std::{
    collections::HashMap,
    fmt::{self, Display},
};

use super::run_output;

/// Transaction actions xbps dry-runs can report. The first four fetch a
/// binary archive; the rest only touch packages already on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Install,
    Update,
    Reinstall,
    Downgrade,
    Remove,
    Configure,
    Hold,
    Download,
    /// Anything a newer xbps adds later, printed as it came.
    Other(String),
}

impl Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let word = match self {
            Self::Install => "install",
            Self::Update => "update",
            Self::Reinstall => "reinstall",
            Self::Downgrade => "downgrade",
            Self::Remove => "remove",
            Self::Configure => "configure",
            Self::Hold => "hold",
            Self::Download => "download",
            Self::Other(word) => word,
        };
        f.write_str(word)
    }
}

fn parse_action(word: &str) -> Action {
    match word {
        "install" => Action::Install,
        "update" => Action::Update,
        "reinstall" => Action::Reinstall,
        "downgrade" => Action::Downgrade,
        "remove" => Action::Remove,
        "configure" => Action::Configure,
        "hold" => Action::Hold,
        "download" => Action::Download,
        other => Action::Other(other.to_string()),
    }
}

/// Splits a pkgver into pkgname and version at the last dash, the same rule
/// xbps applies in `xbps_pkg_version` (strrchr).
#[must_use]
pub fn split_pkgver(pkgver: &str) -> Option<(&str, &str)> {
    pkgver.rsplit_once('-')
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransactionPackage {
    pub pkgver: String,
    pub action: Action,
    pub arch: String,
    pub repo: String,
    pub installed_size: u64,
    pub download_size: u64,
}

impl TransactionPackage {
    pub fn url(&self) -> String {
        let repo = self.repo.trim_end_matches('/');
        format!("{repo}/{}.{}.xbps", self.pkgver, self.arch)
    }

    pub fn filename(&self) -> String {
        format!("{}.{}.xbps", self.pkgver, self.arch)
    }

    pub fn signature_filename(&self) -> String {
        format!("{}.sig2", self.filename())
    }

    pub fn signature_url(&self) -> String {
        format!("{}.sig2", self.url())
    }

    /// Whether the package comes from a remote repository we can fetch from.
    pub fn remote(&self) -> bool {
        self.repo.starts_with("http://") || self.repo.starts_with("https://")
    }

    /// xbps fetches a binary for every action but remove, configure, and hold,
    /// and only from a remote repository.
    pub fn downloads(&self) -> bool {
        !matches!(
            self.action,
            Action::Remove | Action::Configure | Action::Hold
        ) && self.remote()
    }
}

/// Parses every dry-run line, keeping removals and local-repository packages so
/// the confirmation shows the whole transaction. `TransactionPackage::downloads`
/// filters the prefetch list.
pub fn parse_dry_run(output: &str) -> Vec<TransactionPackage> {
    output.lines().filter_map(parse_dry_run_line).collect()
}

fn parse_dry_run_line(line: &str) -> Option<TransactionPackage> {
    let fields = line.split_whitespace().collect::<Vec<_>>();
    let [pkgver, action, arch, repo, installed_size, download_size] =
        fields.as_slice()
    else {
        return None;
    };
    Some(TransactionPackage {
        pkgver: (*pkgver).to_string(),
        action: parse_action(action),
        arch: (*arch).to_string(),
        repo: (*repo).to_string(),
        installed_size: installed_size.parse().unwrap_or(0),
        download_size: download_size.parse().unwrap_or(0),
    })
}

/// Maps pkgname to the installed version using `xbps-query -l`
/// ("ii <pkgver> <description>" lines); an empty map when it fails, so the
/// transaction table just shows "-" for the installed column.
#[must_use]
pub fn installed_versions(verbose: bool) -> HashMap<String, String> {
    let args = vec!["-l".to_string()];
    match run_output("xbps-query", &args, verbose) {
        Ok(output) => parse_installed(&output),
        Err(err) => {
            eprintln!(
                "[nil] warning: cannot read installed versions: {}",
                err.message
            );
            HashMap::new()
        }
    }
}

fn parse_installed(output: &str) -> HashMap<String, String> {
    let mut versions = HashMap::new();
    for line in output.lines() {
        let Some(pkgver) = line.split_whitespace().nth(1) else {
            continue;
        };
        if let Some((name, version)) = split_pkgver(pkgver) {
            versions.insert(name.to_string(), version.to_string());
        }
    }
    versions
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTALL_LINE: &str = "sl-5.05_1 install x86_64 \
https://void.voidbr.org/voidlinux/current 36429 9469";

    #[test]
    fn parses_install_line() {
        let packages = parse_dry_run(INSTALL_LINE);
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].action, Action::Install);
        assert_eq!(packages[0].installed_size, 36429);
        assert_eq!(packages[0].download_size, 9469);
        assert_eq!(
            packages[0].url(),
            "https://void.voidbr.org/voidlinux/current/sl-5.05_1.x86_64.xbps"
        );
        assert_eq!(packages[0].filename(), "sl-5.05_1.x86_64.xbps");
    }

    #[test]
    fn parses_update_and_reinstall_lines() {
        let output = "\
bash-5.3_2 update x86_64 https://example.org/repo 10 20
vim-9.1_1 reinstall x86_64 https://example.org/repo/ 30 40";
        let packages = parse_dry_run(output);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].action, Action::Update);
        assert_eq!(packages[1].action, Action::Reinstall);
        assert_eq!(packages[0].installed_size, 10);
        assert_eq!(packages[1].installed_size, 30);
        assert_eq!(packages[1].download_size, 40);
        assert_eq!(
            packages[0].url(),
            "https://example.org/repo/bash-5.3_2.x86_64.xbps"
        );
        assert_eq!(
            packages[1].url(),
            "https://example.org/repo/vim-9.1_1.x86_64.xbps"
        );
    }

    #[test]
    fn keeps_every_action_and_local_repository() {
        let output = "\
foo-1.0_1 remove x86_64 https://example.org/repo 10 20
foo-1.0_1 configure x86_64 https://example.org/repo 10 20
bar-1.0_1 install x86_64 /var/hostdir/binpackages 10 20
baz-1.0_1 install x86_64 - 10 20
qux-1.0_1 install x86_64 https://example.org/repo 10 20 extra
garbage";
        let packages = parse_dry_run(output);
        // Malformed lines are the only ones dropped.
        assert_eq!(packages.len(), 4);
        assert_eq!(packages[0].action, Action::Remove);
        assert_eq!(packages[1].action, Action::Configure);
        assert_eq!(packages[2].repo, "/var/hostdir/binpackages");
        assert_eq!(packages[3].repo, "-");
    }

    #[test]
    fn downloads_only_remote_binaries() {
        let packages = parse_dry_run(
            "\
sl-5.05_1 install x86_64 https://example.org/repo 10 20
vim-9.1_1 update x86_64 https://example.org/repo 10 20
zstd-1.6_1 remove x86_64 https://example.org/repo 10 20
sl-5.05_1 configure x86_64 https://example.org/repo 10 20
sl-5.05_1 install x86_64 /var/hostdir/binpackages 10 20",
        );
        let downloading =
            packages.iter().filter(|package| package.downloads()).count();
        assert_eq!(downloading, 2);
        assert!(
            packages
                .iter()
                .all(|package| package.action != Action::Other(String::new()))
        );
    }

    #[test]
    fn keeps_unknown_actions_verbatim() {
        let packages = parse_dry_run("foo-1.0_1 wobble x86_64 - 10 20");
        assert_eq!(packages[0].action, Action::Other("wobble".into()));
        assert_eq!(packages[0].action.to_string(), "wobble");
    }

    #[test]
    fn splits_pkgver_at_the_last_dash() {
        assert_eq!(
            split_pkgver("libgomp-32bit-14.2.1+20250405_4"),
            Some(("libgomp-32bit", "14.2.1+20250405_4"))
        );
        assert_eq!(split_pkgver("sl-5.05_1"), Some(("sl", "5.05_1")));
        assert_eq!(split_pkgver("nodash"), None);
    }

    #[test]
    fn parses_installed_list_lines() {
        let output = "\
ii  7zip-26.06_1                     File archiver with high compression
ii  libgomp-32bit-14.2.1+20250405_4  GCC support library
hr  broken-1.0_1                     Half removed";
        let versions = parse_installed(output);
        assert_eq!(versions.get("7zip").map(String::as_str), Some("26.06_1"));
        assert_eq!(
            versions.get("libgomp-32bit").map(String::as_str),
            Some("14.2.1+20250405_4")
        );
        assert_eq!(versions.len(), 3);
    }
}
