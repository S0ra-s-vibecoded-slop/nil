use crate::colors::{BCYAN, BOLD, BWHT, LGREEN, RESET, YELLOW};

pub const HELP: &str = "\
nil - a parallel xbps helper

Usage:
  nil [OPTIONS]                      Search all packages and install selection
  nil [OPTIONS] <package...>         Search and install packages
  nil [OPTIONS] <command> [args...]
  nil -- <xbps-command> [args...]    Relay to xbps-<command>

Options:
  -y, --yes             Assume yes for xbps-install prompts
  -j, --jobs <N>        Max parallel downloads (default 8; 0/1 disables)
      --no-prefetch     Skip aria2c prefetch stage
      --cachedir <dir>  Package cache directory
  -v, --verbose         Show dry-run output, aria2 output, commands
      --color=<when>    Colorize output: auto|yes|no (default auto)
      --no-color        Disable colorized output
  -h, --help            Show this help
      --version         Show version

Environment:
  NIL_JOBS        Default jobs when --jobs is not set
  NIL_CACHEDIR    Default cachedir when --cachedir is not set
  NIL_ELEVATE     Command prefix used instead of sudo/doas
  NIL_FZF_OPTS    Extra options appended to FZF_DEFAULT_OPTS

Commands:
  install <pkg...>         (i)                 Install the given packages
  devinstall <pkg...>      (di)                Install plus -devel packages
  forceinstall <pkg...>    (fi)                Force install packages
  remove <pkg...>          (rm)                Remove packages
  removerecursive <pkg...> (rr)                Remove with dependencies
  autoremove               (ar)                Remove orphaned packages
  cleanup                  (cl, clean)         Clean outdated cache entries
  reconfigure <pkg...>     (rc)                Reconfigure installed packages
  sync                     (sy)                Sync repository data
  update                   (up, upgrade)       Update the system
  search <term...>         (s)                 Search packages
  searchfile <file>        (sf)                Find local package by file
  remotesearchfile <file>  (rsf)               Find remote package by file
  info <pkg...>            (in)                Show package information
  list                     (ls)                List installed packages
  filelist <pkg>           (fl)                List files in remote package
  deps <pkg>               (dep)               Show package dependencies
  reverse <pkg>            (rv)                Show reverse dependencies
  repolist                 (rl, lr, listrepos) List configured repositories
  addrepo <pkg>                                Install repo package and sync
  listalternatives         (la)                List alternative groups
  setalternative <pkg>     (sa)                Set alternatives for package
  whatprovides <file>      (wp)                Find package providing file
  help                     (-h, --help)        Show this help

Examples:
  nil                              # browse all packages
  nil vim
  nil install sl vim               # no picker, xbps resolves the names
  nil --jobs 4 install vim
  nil -- query -Rs vim
  nil -- remove foo
";

pub fn render_help(color: bool) -> String {
    if !color {
        return HELP.to_string();
    }
    let mut rendered = String::with_capacity(HELP.len() * 2);
    for line in HELP.lines() {
        rendered.push_str(&colorize_help_line(line));
        rendered.push('\n');
    }
    rendered
}

fn colorize_help_line(line: &str) -> String {
    if line.is_empty() {
        return String::new();
    }
    if line.starts_with("nil - ") {
        return format!("{BOLD}{line}{RESET}");
    }
    if !line.starts_with(char::is_whitespace) && line.ends_with(':') {
        return format!("{BCYAN}{line}{RESET}");
    }
    let body = line.trim_start();
    let indent = &line[..line.len() - body.len()];
    if indent.is_empty() {
        return line.to_string();
    }
    let columns = split_help_columns(body);
    let mut rendered = indent.to_string();
    let last = columns.len().saturating_sub(1);
    for (index, (column, separator)) in columns.into_iter().enumerate() {
        let styled = if index == 0 {
            format!("{YELLOW}{column}{RESET}")
        } else if index == last {
            format!("{BWHT}{column}{RESET}")
        } else if column.starts_with('(') {
            format!("{LGREEN}{column}{RESET}")
        } else {
            column.to_string()
        };
        rendered.push_str(&styled);
        rendered.push_str(separator);
    }
    rendered
}

fn split_help_columns(text: &str) -> Vec<(&str, &str)> {
    let mut columns = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut depth = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => {
                // A long name column can abut an alias group on a single
                // space. Split there only when the group is followed by a
                // real description column, so parentheticals inside a
                // description, like "(default auto)", stay put.
                if depth == 0
                    && index > start
                    && bytes[index - 1] == b' '
                    && opens_alias_group(bytes, index)
                {
                    columns.push((
                        &text[start..index - 1],
                        &text[index - 1..index],
                    ));
                    start = index;
                }
                depth += 1;
                index += 1;
            }
            // The description can follow an alias group with a single space,
            // so a closing parenthesis is a column break even on one space.
            b')' if depth > 0 => {
                depth -= 1;
                let mut after = index + 1;
                while after < bytes.len() && bytes[after] == b' ' {
                    after += 1;
                }
                if after > index + 1 && after < bytes.len() {
                    columns
                        .push((&text[start..=index], &text[index + 1..after]));
                    start = after;
                    index = after;
                } else {
                    index += 1;
                }
            }
            b' ' if depth == 0 => {
                let space_start = index;
                while index < bytes.len() && bytes[index] == b' ' {
                    index += 1;
                }
                if index - space_start >= 2 {
                    columns.push((
                        &text[start..space_start],
                        &text[space_start..index],
                    ));
                    start = index;
                }
            }
            _ => {
                index += 1;
            }
        }
    }
    columns.push((&text[start..], ""));
    columns
}

/// Whether the parenthesised group opened at `open` is an alias group: one
/// followed by a run of at least two spaces and more text, the shape every
/// alias column in the help has.
fn opens_alias_group(bytes: &[u8], open: usize) -> bool {
    let mut depth = 0usize;
    let mut index = open;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        index += 1;
    }
    if index == bytes.len() {
        return false;
    }
    let spaces = index + 1;
    let mut after = spaces;
    while after < bytes.len() && bytes[after] == b' ' {
        after += 1;
    }
    after - spaces >= 2 && after < bytes.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_help_respects_color_flag() {
        assert_eq!(render_help(false), HELP);
        let colored = render_help(true);
        assert!(colored.contains(&format!("{BCYAN}Usage:{RESET}")));
        assert!(colored.contains(&format!("{YELLOW}-y, --yes{RESET}")));
        assert!(colored.contains(&format!("{LGREEN}(i){RESET}")));
        // An alias list with spaces stays one green column, not three.
        assert!(
            colored.contains(&format!("{LGREEN}(rl, lr, listrepos){RESET}"))
        );
        // The long name column abuts its alias on one space and still splits.
        assert!(colored.contains(&format!("{LGREEN}(rr){RESET}")));
        // A parenthetical inside a description is not an alias column.
        assert!(colored.contains(&format!(
            "{BWHT}Colorize output: auto|yes|no (default auto){RESET}"
        )));
        assert!(colored.contains(&format!("{BWHT}Show this help{RESET}")));
    }
}
