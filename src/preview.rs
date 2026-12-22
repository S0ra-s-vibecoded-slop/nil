use crate::colors::{BCYAN, BDIM, RESET, YELLOW};

const DESCRIPTION_FIELDS: [&str; 3] = ["pkgname", "pkgver", "short_desc"];

pub fn render(output: &str, color: bool) -> String {
    let reordered = reorder_fields(output);
    colorize(&reordered, color)
}

fn reorder_fields(output: &str) -> String {
    let lines = output.lines().collect::<Vec<_>>();
    let blocks = top_level_blocks(&lines);
    let mut order = Vec::with_capacity(blocks.len());
    for field in DESCRIPTION_FIELDS {
        for (index, block) in blocks.iter().enumerate() {
            if let Some(name) = block_field(lines[block.start])
                && name == field
                && !order.contains(&index)
            {
                order.push(index);
            }
        }
    }
    for index in 0..blocks.len() {
        if !order.contains(&index) {
            order.push(index);
        }
    }
    let mut rendered = String::with_capacity(output.len());
    for index in order {
        let block = &blocks[index];
        for line in &lines[block.start..block.end] {
            rendered.push_str(line);
            rendered.push('\n');
        }
    }
    rendered
}

struct Block {
    start: usize,
    end: usize,
}

fn top_level_blocks(lines: &[&str]) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut start = None;
    for (index, line) in lines.iter().enumerate() {
        let top_level = !line.starts_with(char::is_whitespace);
        if !top_level || block_field(line).is_none() {
            continue;
        }
        if let Some(previous) = start {
            blocks.push(Block { start: previous, end: index });
        }
        start = Some(index);
    }
    if let Some(previous) = start {
        blocks.push(Block { start: previous, end: lines.len() });
    }
    blocks
}

fn block_field(line: &str) -> Option<&str> {
    if line.starts_with(char::is_whitespace) {
        return None;
    }
    line.split_once(':').map(|(key, _)| key)
}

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

    #[test]
    fn render_moves_description_fields_to_top() {
        let output = "\
architecture: x86_64
run_depends:
\tglibc>=2.36_1
short_desc: Steam locomotive
pkgver: sl-5.05_1
pkgname: sl
";
        let rendered = render(output, false);
        assert_eq!(
            rendered,
            "\
pkgname: sl
pkgver: sl-5.05_1
short_desc: Steam locomotive
architecture: x86_64
run_depends:
\tglibc>=2.36_1
"
        );
    }
}
