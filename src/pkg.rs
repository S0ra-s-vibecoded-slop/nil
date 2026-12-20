use std::fmt::Display;

use crate::{
    NilError, Res,
    colors::{BDIM, RED, RESET, YELLOW},
};

/// Patterns:
/// installed:     [*] package-name-with-version description
/// not installed: [-] package-name-with-version description
#[derive(Debug)]
pub struct Package {
    pub name: String,
    pub description: String,
    pub installed: bool,
}

const PARSE_FAIL: &str = "[fatal] nil failed to parse xbps-query -Rs";

impl Package {
    pub fn new(package_str: &str) -> Res<Self> {
        let raw = package_str.trim().replacen('[', "", 1).replacen(']', "", 1);
        let mut raw = raw.split_whitespace();
        let installed = raw
            .next()
            .map(|s| s == "*")
            .ok_or_else(|| NilError::xbps(PARSE_FAIL))?;
        let name =
            raw.next().ok_or_else(|| NilError::xbps(PARSE_FAIL))?.to_string();
        let description = raw.collect::<Vec<_>>().join(" ");

        Ok(Self { name, description, installed })
    }
}

impl Package {
    pub fn render_name(&self, color: bool) -> String {
        if color {
            format!("{YELLOW}{}{RESET}", self.name)
        } else {
            self.name.clone()
        }
    }

    pub fn render(&self, color: bool) -> String {
        let flag = if self.installed { "*" } else { "-" };
        let description = clamp_str(&self.description, 70);
        if color {
            format!(
                "[{RED}{flag}{RESET}] {YELLOW}{:<40}{RESET}{BDIM}{description}{RESET}",
                self.name
            )
        } else {
            format!("[{flag}] {:<40}{description}", self.name)
        }
    }
}

impl Display for Package {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.render(true))
    }
}

pub fn sort_matches(packages: &mut [Package], term: &str) {
    packages.sort_by_key(|package| {
        (package.name != term, !package.name.contains(term), package.name.len())
    });
}

fn clamp_str(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        s.to_string()
    } else if max_len > 3 {
        format!("{}...", &s[..max_len - 3])
    } else {
        s[..max_len.min(s.len())].to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_installed_and_remote_lines() {
        let installed = Package::new("[*] 7zip-26.06_1 File archiver").unwrap();
        assert!(installed.installed);
        assert_eq!(installed.name, "7zip-26.06_1");
        assert_eq!(installed.description, "File archiver");

        let remote = Package::new("[-] sl-5.05_1 Steam locomotive").unwrap();
        assert!(!remote.installed);
        assert_eq!(remote.name, "sl-5.05_1");
    }

    #[test]
    fn render_name_respects_color_flag() {
        let package = Package {
            name: "foo-1.0_1".into(),
            description: "bar".into(),
            installed: false,
        };
        assert_eq!(package.render_name(false), "foo-1.0_1");
        assert_eq!(
            package.render_name(true),
            format!("{YELLOW}foo-1.0_1{RESET}")
        );
    }

    #[test]
    fn render_respects_color_flag() {
        let package = Package {
            name: "foo".into(),
            description: "bar".into(),
            installed: false,
        };
        let colored = package.render(true);
        assert!(colored.contains("\x1b[31m"));
        let plain = package.render(false);
        assert_eq!(plain, format!("[-] {:<40}bar", "foo"));
    }
}
