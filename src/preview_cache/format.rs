use std::fmt::Write as _;

use crate::plist::Value;

pub(super) fn render_package(
    pkgname: &str,
    repository: &str,
    fields: &[(String, Value)],
) -> Option<(String, String)> {
    let pkgver = fields.iter().find_map(|(key, value)| {
        if key != "pkgver" {
            return None;
        }
        match value {
            Value::String(text) => Some(text.clone()),
            _ => None,
        }
    })?;
    let mut rows = fields
        .iter()
        .map(|(key, value)| (key.as_str(), RenderValue::Borrowed(value)))
        .collect::<Vec<_>>();
    if !fields.iter().any(|(key, _)| key == "pkgname") {
        rows.push(("pkgname", RenderValue::Text(pkgname)));
    }
    if !fields.iter().any(|(key, _)| key == "repository") {
        rows.push(("repository", RenderValue::Text(repository)));
    }
    rows.sort_by(|left, right| left.0.cmp(right.0));
    let mut rendered = String::new();
    for (key, value) in rows {
        render_field(&mut rendered, key, value, "");
    }
    Some((pkgver, rendered))
}

#[derive(Clone, Copy)]
enum RenderValue<'a> {
    Borrowed(&'a Value),
    Text(&'a str),
}

fn render_field(
    out: &mut String,
    key: &str,
    value: RenderValue<'_>,
    indent: &str,
) {
    match value {
        RenderValue::Text(text) => {
            let _ = writeln!(out, "{indent}{key}: {text}");
        }
        RenderValue::Borrowed(Value::String(text)) => {
            let _ = writeln!(out, "{indent}{key}: {text}");
        }
        RenderValue::Borrowed(Value::Integer(number)) => {
            let _ =
                writeln!(out, "{indent}{key}: {}", humanize_number(*number));
        }
        RenderValue::Borrowed(Value::Bool(value)) => {
            let text = if *value { "yes" } else { "no" };
            let _ = writeln!(out, "{indent}{key}: {text}");
        }
        RenderValue::Borrowed(Value::Data(size)) => {
            let size = i64::try_from(*size).unwrap_or(i64::MAX);
            let _ = writeln!(out, "{indent}{key}: {}", humanize_number(size));
        }
        RenderValue::Borrowed(Value::Array(items)) => {
            let _ = writeln!(out, "{indent}{key}:");
            for item in items {
                match item {
                    Value::String(text) => {
                        let _ = writeln!(out, "{indent}\t{text}");
                    }
                    other => {
                        render_field(
                            out,
                            key,
                            RenderValue::Borrowed(other),
                            "  ",
                        );
                    }
                }
            }
        }
        RenderValue::Borrowed(Value::Dict(entries)) => {
            let _ = writeln!(out, "{indent}{key}:");
            let mut sorted = entries.iter().collect::<Vec<_>>();
            sorted.sort_by(|left, right| left.0.cmp(&right.0));
            for (child_key, child_value) in sorted {
                render_field(
                    out,
                    child_key,
                    RenderValue::Borrowed(child_value),
                    "  ",
                );
            }
        }
    }
}

pub(crate) fn humanize_number(number: i64) -> String {
    if number < 0 {
        return format!("{number}B");
    }
    let prefixes = ["", "K", "M", "G", "T", "P", "E"];
    let suffix = "B";
    let base_len = 2 + suffix.len();
    let max_scale = 7;
    let mut bytes = i128::from(number) * 100;
    let mut max = 100_i128;
    for _ in 0..(7 - base_len) {
        max *= 10;
    }
    let mut scale = 0_usize;
    while bytes >= max - 50 && scale < max_scale {
        bytes /= 1024;
        scale += 1;
    }
    let prefix = prefixes.get(scale).copied().unwrap_or("");
    if bytes < 995 && scale > 0 {
        let rounded = (bytes + 5) / 10;
        format!("{}.{}{prefix}{suffix}", rounded / 10, rounded % 10)
    } else {
        format!("{}{prefix}{suffix}", (bytes + 50) / 100)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(key: &str, value: Value) -> (String, Value) {
        (key.to_string(), value)
    }

    #[test]
    fn humanizes_sizes_like_xbps_query() {
        assert_eq!(humanize_number(9469), "9469B");
        assert_eq!(humanize_number(36429), "36KB");
        assert_eq!(humanize_number(1_232_079), "1203KB");
        assert_eq!(humanize_number(23_516_257), "22MB");
        assert_eq!(humanize_number(123_165_079), "117MB");
        assert_eq!(humanize_number(10_000), "9.8KB");
    }

    #[test]
    fn renders_package_fields_sorted_and_nested() {
        let fields = vec![
            field("short_desc", Value::String("Steam locomotive".into())),
            field("pkgver", Value::String("sl-5.05_1".into())),
            field("filename-size", Value::Integer(9469)),
            field(
                "run_depends",
                Value::Array(vec![Value::String("glibc>=2.36_1".into())]),
            ),
            field(
                "alternatives",
                Value::Dict(vec![field(
                    "7z",
                    Value::Array(vec![Value::String(
                        "7z:/usr/bin/7zip".into(),
                    )]),
                )]),
            ),
            field("preserve", Value::Bool(true)),
            field("install-msg", Value::Data(18)),
        ];
        let (pkgver, rendered) =
            render_package("sl", "https://example.org/repo", &fields).unwrap();
        assert_eq!(pkgver, "sl-5.05_1");
        let expected = "\
alternatives:
  7z:
  \t7z:/usr/bin/7zip
filename-size: 9469B
install-msg: 18B
pkgname: sl
pkgver: sl-5.05_1
preserve: yes
repository: https://example.org/repo
run_depends:
\tglibc>=2.36_1
short_desc: Steam locomotive
";
        assert_eq!(rendered, expected);
    }
}
