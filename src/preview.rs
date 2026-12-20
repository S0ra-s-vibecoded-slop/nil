use crate::colors::{BCYAN, BDIM, RESET, YELLOW};

pub fn colorize(output: &str, color: bool) -> String {
    if !color {
        return output.to_string();
    }
    let mut rendered = String::new();
    for line in output.lines() {
        rendered.push_str(&colorize_line(line));
        rendered.push('\n');
    }
    rendered
}

fn colorize_line(line: &str) -> String {
    if let Some((key, value)) = line.split_once(':') {
        let (whitespace, value) = split_leading_whitespace(value);
        let rendered_value = match key {
            "pkgname" | "pkgver" => {
                format!("{YELLOW}{value}{RESET}")
            }
            "short_desc" => format!("{BDIM}{value}{RESET}"),
            _ => value.to_string(),
        };
        format!("{BCYAN}{key}:{RESET}{whitespace}{rendered_value}")
    } else {
        let (whitespace, value) = split_leading_whitespace(line);
        if whitespace.is_empty() || value.is_empty() {
            line.to_string()
        } else {
            format!("{whitespace}{YELLOW}{value}{RESET}")
        }
    }
}

fn split_leading_whitespace(value: &str) -> (&str, &str) {
    let trimmed = value.trim_start();
    let whitespace_len = value.len() - trimmed.len();
    value.split_at(whitespace_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colorize_highlights_keys_values_and_lists() {
        let output = "\
pkgname: sl
short_desc: Steam locomotive
run_depends:
\tglibc>=2.36_1
";
        let rendered = colorize(output, true);
        assert!(rendered.contains(&format!("{BCYAN}pkgname:{RESET}")));
        assert!(rendered.contains(&format!("{YELLOW}sl{RESET}")));
        assert!(rendered.contains(&format!("{BDIM}Steam locomotive{RESET}")));
        assert!(rendered.contains(&format!("\t{YELLOW}glibc>=2.36_1{RESET}")));
    }

    #[test]
    fn colorize_disabled_returns_output_unchanged() {
        let output = "pkgname: sl\nshort_desc: Steam locomotive\n";
        assert_eq!(colorize(output, false), output);
    }
}
