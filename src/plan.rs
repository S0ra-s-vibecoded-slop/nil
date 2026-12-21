use std::{collections::HashMap, fmt::Write as _};

use crate::{
    colors::{BDIM, BOLD, CYAN, GREEN, MAGENTA, RED, RESET, YELLOW},
    preview_cache::humanize_number,
    xbps::{Action, TransactionPackage, split_pkgver},
};

// Column widths copied from xbps-install's print_trans_colmode: action 10,
// installed version 18, new version 23. The name column has one space past
// the longest package name (min 5), so `find_longest_pkgname` returns
// longest + 1; the table header is that width + 61 and xbps falls back to a
// plain list when the terminal is not wider than that.
const ACTION_WIDTH: usize = 10;
const OLD_WIDTH: usize = 18;
const NEW_WIDTH: usize = 23;
const MIN_NAME_WIDTH: usize = 5;
const HEADER_TAIL: usize = 61;

/// Renders a dry-run transaction for the confirmation prompt: a column table
/// when the terminal is wide enough, otherwise one line per package.
#[must_use]
pub fn render(
    packages: &[TransactionPackage],
    installed: &HashMap<String, String>,
    color: bool,
    cols: usize,
) -> String {
    let raw_name_width = name_width(packages);
    let body = if cols > raw_name_width + HEADER_TAIL {
        let display_width = raw_name_width.max(MIN_NAME_WIDTH);
        render_table(packages, installed, color, display_width)
    } else {
        render_list(packages, installed)
    };
    // The caller appends the final newline; keep the body self-contained.
    body.trim_end_matches('\n').to_string()
}

fn name_width(packages: &[TransactionPackage]) -> usize {
    let longest = packages
        .iter()
        .map(|package| {
            split_pkgver(&package.pkgver)
                .map_or(package.pkgver.len(), |(name, _)| name.len())
        })
        .max()
        .unwrap_or(0);
    longest + 1
}

fn render_table(
    packages: &[TransactionPackage],
    installed: &HashMap<String, String>,
    color: bool,
    pnamelen: usize,
) -> String {
    let mut out = String::new();
    let header = format!(
        "{:<pnamelen$}Action    Version           New version            Download size",
        "Name",
    );
    let header = if color { format!("{BOLD}{header}{RESET}") } else { header };
    let _ = writeln!(out, "{header}");
    for package in packages {
        let (name, version) =
            split_pkgver(&package.pkgver).unwrap_or((&package.pkgver, ""));
        let old = installed.get(name).map_or("-", String::as_str);
        let size = download_size(package.download_size);
        // rustc 1.99 silently drops implicit `$` widths when the positional
        // target has a custom Display impl, so pad the pre-rendered word.
        let action_word = package.action.to_string();
        let action = cell(
            &format!("{action_word:<ACTION_WIDTH$}"),
            action_color(&package.action, color),
        );
        let old =
            cell(&format!("{old:<OLD_WIDTH$}"), if color { BDIM } else { "" });
        let row = format!(
            "{name:<pnamelen$}{action}{old}{version:<NEW_WIDTH$}{size} "
        );
        let _ = writeln!(out, "{row}");
    }
    out
}

fn cell(text: &str, style: &str) -> String {
    if style.is_empty() {
        text.to_string()
    } else {
        format!("{style}{text}{RESET}")
    }
}

fn action_color(action: &Action, color: bool) -> &'static str {
    if !color {
        return "";
    }
    match action {
        Action::Install => GREEN,
        Action::Update => YELLOW,
        Action::Reinstall => CYAN,
        Action::Downgrade => MAGENTA,
        Action::Remove => RED,
        Action::Configure
        | Action::Hold
        | Action::Download
        | Action::Other(_) => BDIM,
    }
}

fn download_size(size: u64) -> String {
    if size == 0 {
        return "-".to_string();
    }
    humanize_number(i64::try_from(size).unwrap_or(i64::MAX))
}

// Mirrors xbps-install's narrow fallback: updates show "name (old -> new)",
// everything else the plain pkgver.
fn render_list(
    packages: &[TransactionPackage],
    installed: &HashMap<String, String>,
) -> String {
    let mut out = String::new();
    for package in packages {
        let (name, version) =
            split_pkgver(&package.pkgver).unwrap_or((&package.pkgver, ""));
        if package.action == Action::Update {
            let old = installed.get(name).map_or("-", String::as_str);
            let _ = writeln!(out, "{name} ({old} -> {version})");
        } else {
            let _ = writeln!(out, "{}", package.pkgver);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xbps::parse_dry_run;

    fn package(
        pkgver: &str,
        action: &str,
        download_size: u64,
    ) -> TransactionPackage {
        let line = format!(
            "{pkgver} {action} x86_64 https://example.org/repo 100 {download_size}"
        );
        parse_dry_run(&line).into_iter().next().expect("one package")
    }

    fn installed(entries: &[(&str, &str)]) -> HashMap<String, String> {
        entries
            .iter()
            .map(|(name, version)| {
                ((*name).to_string(), (*version).to_string())
            })
            .collect()
    }

    #[test]
    fn table_uses_xbps_column_widths() {
        let packages = [package("sl-5.05_1", "install", 9469)];
        let map = installed(&[]);
        let table = render(&packages, &map, false, 100);
        let mut lines = table.lines();
        assert_eq!(
            lines.next(),
            Some(
                "Name Action    Version           New version            Download size"
            )
        );
        // Widths as in xbps-install's print_trans_colmode: name padded to
        // the 5-char minimum, action 10, installed version 18 ("-" when
        // absent), new version 23, then the humanized size and a space.
        let row = format!(
            "{:<5}{:<10}{:<18}{:<23}9469B ",
            "sl", "install", "-", "5.05_1"
        );
        assert_eq!(lines.next(), Some(row.as_str()));
        assert_eq!(lines.next(), None);
    }

    #[test]
    fn table_colorizes_header_and_action() {
        let packages = [package("sl-5.05_1", "update", 9469)];
        let map = installed(&[("sl", "5.04_1")]);
        let table = render(&packages, &map, true, 100);
        // The header is one bold span covering the whole line.
        assert!(table.starts_with(&format!("{BOLD}Name ")));
        assert!(
            table.contains(&format!(
                "{YELLOW}{:<ACTION_WIDTH$}{RESET}",
                "update"
            ))
        );
        assert!(
            table.contains(&format!("{BDIM}{:<OLD_WIDTH$}{RESET}", "5.04_1"))
        );
    }

    #[test]
    fn narrow_terminal_falls_back_to_list() {
        let packages = [
            package("sl-5.05_1", "install", 9469),
            package("vim-9.1_1", "update", 9469),
        ];
        let map = installed(&[("vim", "9.0_1")]);
        let list = render(&packages, &map, false, 10);
        assert_eq!(
            list.lines().collect::<Vec<_>>(),
            vec!["sl-5.05_1", "vim (9.0_1 -> 9.1_1)"]
        );
        // cols == longest pkgname + 1 + 61 is still too narrow, like xbps.
        assert_eq!(render(&packages, &map, false, 65).lines().count(), 2);
        assert!(render(&packages, &map, false, 66).contains("Action"));
    }

    #[test]
    fn leaves_a_space_after_the_longest_name() {
        let packages =
            [package("postgresql-libs-32bit-18.1_1", "install", 100)];
        let table = render(&packages, &installed(&[]), false, 100);
        let mut lines = table.lines();
        let header = lines.next().expect("header");
        assert_eq!(header[..22].trim_end(), "Name");
        let row = lines.next().expect("row");
        // Regression: the action must not touch the longest package name.
        assert!(row.starts_with("postgresql-libs-32bit install   "));
        // 22 + 61 is the narrowest table threshold for this longest name.
        assert!(
            !render(&packages, &installed(&[]), false, 83).contains("Action")
        );
        assert!(
            render(&packages, &installed(&[]), false, 84).contains("Action")
        );
    }

    #[test]
    fn zero_download_size_shows_dash() {
        let packages = [package("sl-5.05_1", "install", 0)];
        let table = render(&packages, &installed(&[]), false, 100);
        assert!(table.ends_with("- "));
    }
}
