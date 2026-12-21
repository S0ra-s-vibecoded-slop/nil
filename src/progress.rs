use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};

use crate::{
    colors::{BDIM, GREEN, RESET},
    preview_cache::humanize_number,
};

pub(crate) const POLL_INTERVAL_MS: u64 = 80;
const FILLED_CHAR: &str = "█";
const EMPTY_CHAR: &str = "░";

/// Aggregate download bar drawn in place on stderr while aria2c runs.
pub(crate) struct DownloadBar {
    entries: Vec<(PathBuf, u64)>,
    total: u64,
    cols: usize,
    color: bool,
}

impl DownloadBar {
    pub(crate) fn new(
        entries: Vec<(PathBuf, u64)>,
        cols: usize,
        color: bool,
    ) -> Option<Self> {
        if cols == 0 || entries.is_empty() {
            return None;
        }
        let total = entries
            .iter()
            .map(|(_, expected)| *expected)
            .fold(0_u64, u64::saturating_add);
        Some(Self { entries, total, cols, color })
    }

    pub(crate) fn draw(&self) {
        let line = self.frame(false);
        write_stderr(&format!("\r{line}"));
    }

    pub(crate) fn finish(&self, complete: bool) {
        let line = self.frame(complete);
        write_stderr(&format!("\r{line}\n"));
    }

    fn downloaded_bytes(&self) -> u64 {
        self.entries
            .iter()
            .map(|(path, expected)| {
                let actual = fs::metadata(path).map_or(0, |meta| meta.len());
                if *expected == 0 { 0 } else { actual.min(*expected) }
            })
            .fold(0_u64, u64::saturating_add)
    }

    fn frame(&self, complete: bool) -> String {
        let downloaded =
            if complete { self.total } else { self.downloaded_bytes() };
        let total_text = humanized(self.total);
        let done_text = humanized(downloaded);
        let percent = percent(downloaded, self.total, complete);
        let suffix = format!(
            " {percent:>3}% {done_text:>width$}/{total_text}",
            width = total_text.len()
        );
        let bar_width =
            self.cols.saturating_sub(suffix.chars().count() + 2).max(1);
        let filled = fill_width(bar_width, downloaded, self.total, complete);
        let empty = bar_width - filled;
        let fill = FILLED_CHAR.repeat(filled);
        let rest = EMPTY_CHAR.repeat(empty);
        let bar = if self.color {
            format!("{GREEN}{fill}{RESET}{BDIM}{rest}{RESET}")
        } else {
            format!("{fill}{rest}")
        };
        format!("[{bar}]{suffix}")
    }
}

fn percent(downloaded: u64, total: u64, complete: bool) -> usize {
    if total == 0 {
        return if complete { 100 } else { 0 };
    }
    let scaled = u128::from(downloaded) * 100 / u128::from(total);
    usize::try_from(scaled).unwrap_or(100).min(100)
}

fn fill_width(
    bar_width: usize,
    downloaded: u64,
    total: u64,
    complete: bool,
) -> usize {
    if total == 0 {
        return if complete { bar_width } else { 0 };
    }
    let scaled = u128::try_from(bar_width).unwrap_or(0)
        * u128::from(downloaded)
        / u128::from(total);
    usize::try_from(scaled).unwrap_or(bar_width).min(bar_width)
}

fn humanized(value: u64) -> String {
    humanize_number(i64::try_from(value).unwrap_or(i64::MAX))
}

fn write_stderr(text: &str) {
    let mut stderr = io::stderr().lock();
    let _ = write!(stderr, "{text}");
    let _ = stderr.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xbps::{TransactionPackage, parse_dry_run};
    use std::{env, path::Path, process};

    fn test_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir()
            .join(format!("nil-progress-{name}-{}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn packages() -> Vec<TransactionPackage> {
        parse_dry_run(
            "\
foo-1.0_1 install x86_64 https://example.org/repo 100 100
bar-1.0_1 install x86_64 https://example.org/repo 100 100",
        )
    }

    fn entries(
        dir: &Path,
        packages: &[TransactionPackage],
    ) -> Vec<(PathBuf, u64)> {
        packages
            .iter()
            .map(|package| {
                (dir.join(package.filename()), package.download_size)
            })
            .collect()
    }

    #[test]
    fn tracks_partial_and_oversized_cache_files() {
        let dir = test_dir("sizes");
        let packages = packages();
        let bar =
            DownloadBar::new(entries(&dir, &packages), 60, false).expect("bar");
        fs::write(dir.join(packages[0].filename()), vec![0_u8; 50]).unwrap();
        assert_eq!(bar.downloaded_bytes(), 50);
        let line = bar.frame(false);
        assert!(line.contains(" 25%"), "{line}");
        assert!(line.contains(" 50B/200B"), "{line}");
        assert_eq!(line.chars().count(), 60);

        fs::write(dir.join(packages[0].filename()), vec![0_u8; 150]).unwrap();
        assert_eq!(bar.downloaded_bytes(), 100);
        fs::write(dir.join(packages[1].filename()), vec![0_u8; 100]).unwrap();
        let full = bar.frame(false);
        assert!(full.contains("100%"), "{full}");
        assert!(!full.contains(EMPTY_CHAR), "{full}");
        assert_eq!(full.chars().count(), 60);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn colors_the_fill_and_requires_a_terminal_width() {
        let dir = test_dir("colors");
        let packages = packages();
        fs::write(dir.join(packages[0].filename()), vec![0_u8; 100]).unwrap();
        let colored =
            DownloadBar::new(entries(&dir, &packages), 50, true).expect("bar");
        let line = colored.frame(false);
        assert!(line.contains(GREEN), "{line}");
        assert!(line.contains(BDIM), "{line}");
        assert!(line.contains(" 50%"), "{line}");
        assert!(DownloadBar::new(entries(&dir, &packages), 0, false).is_none());
        assert!(DownloadBar::new(Vec::new(), 50, false).is_none());
        fs::remove_dir_all(&dir).unwrap();
    }
}
