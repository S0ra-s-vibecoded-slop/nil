#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    String(String),
    Integer(i64),
    Bool(bool),
    Data(usize),
    Array(Vec<Value>),
    Dict(Vec<(String, Value)>),
}

/// index.plist nests a couple of levels at most. A hostile archive could
/// otherwise drive the recursive descent deep enough to blow the stack.
const MAX_DEPTH: usize = 64;

pub fn parse_index_packages(
    input: &str,
    mut visit: impl FnMut(&str, &[(String, Value)]),
) -> Result<(), String> {
    let mut parser = Parser::new(input);
    let plist = parser.read_tag()?;
    if plist.name != "plist" || plist.closing {
        return Err("expected <plist>".into());
    }
    if plist.self_closing {
        return Ok(());
    }
    let dict = parser.read_tag()?;
    if dict.name != "dict" || dict.closing {
        return Err("expected top-level <dict>".into());
    }
    if !dict.self_closing {
        loop {
            if parser.consume_closing_if("dict")? {
                break;
            }
            let key = parser.parse_key()?;
            let Some(fields) = parser.parse_dict_value()? else {
                return Err(format!("expected dictionary for package {key}"));
            };
            visit(&key, &fields);
        }
    }
    parser.consume_closing_if("plist")?;
    Ok(())
}

struct Parser<'a> {
    input: &'a str,
    pos: usize,
    depth: usize,
}

struct Tag<'a> {
    name: &'a str,
    closing: bool,
    self_closing: bool,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, pos: 0, depth: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn skip_ws(&mut self) {
        while self
            .input
            .as_bytes()
            .get(self.pos)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.pos += 1;
        }
    }

    fn skip_misc(&mut self) -> Result<(), String> {
        loop {
            self.skip_ws();
            let rest = self.rest();
            if rest.starts_with("<?") {
                self.advance_past("?>")?;
            } else if rest.starts_with("<!--") {
                self.advance_past("-->")?;
            } else if rest.starts_with("<!") {
                self.advance_past(">")?;
            } else {
                return Ok(());
            }
        }
    }

    fn advance_past(&mut self, needle: &str) -> Result<(), String> {
        let Some(index) = self.rest().find(needle) else {
            return Err(format!(
                "unterminated XML construct, expected {needle}"
            ));
        };
        self.pos += index + needle.len();
        Ok(())
    }

    fn read_tag(&mut self) -> Result<Tag<'a>, String> {
        self.skip_misc()?;
        if !self.rest().starts_with('<') {
            return Err("expected '<'".into());
        }
        self.pos += 1;
        let closing = if self.rest().starts_with('/') {
            self.pos += 1;
            true
        } else {
            false
        };
        let rest = self.rest();
        let name_end = rest
            .find(|c: char| {
                !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            })
            .unwrap_or(rest.len());
        if name_end == 0 {
            return Err("empty XML tag".into());
        }
        let name = &rest[..name_end];
        self.pos += name_end;

        let mut quote = None;
        let bytes = self.input.as_bytes();
        loop {
            let Some(&byte) = bytes.get(self.pos) else {
                return Err("unterminated XML tag".into());
            };
            if matches!(byte, b'"' | b'\'') {
                quote = if quote == Some(byte) {
                    None
                } else if quote.is_none() {
                    Some(byte)
                } else {
                    quote
                };
            } else if byte == b'>' && quote.is_none() {
                self.pos += 1;
                let self_closing =
                    self.input[..self.pos - 1].trim_end().ends_with('/');
                return Ok(Tag { name, closing, self_closing });
            }
            self.pos += 1;
        }
    }

    fn parse_key(&mut self) -> Result<String, String> {
        let tag = self.read_tag()?;
        if tag.name != "key" || tag.closing {
            return Err(format!("expected <key>, found {}", tag.name));
        }
        let text = self.read_element_text("key", tag.self_closing)?;
        unescape_xml(text).ok_or_else(|| "invalid XML entity".into())
    }

    fn parse_dict_value(
        &mut self,
    ) -> Result<Option<Vec<(String, Value)>>, String> {
        match self.parse_value()? {
            Value::Dict(entries) => Ok(Some(entries)),
            _ => Ok(None),
        }
    }

    fn parse_value(&mut self) -> Result<Value, String> {
        let tag = self.read_tag()?;
        if tag.closing {
            return Err(format!("unexpected closing tag </{}>", tag.name));
        }
        match tag.name {
            "string" => self.parse_string(tag.self_closing),
            "integer" => self.parse_integer(tag.self_closing),
            "data" => self.parse_data(tag.self_closing),
            "true" => {
                self.finish_bool("true", tag.self_closing)?;
                Ok(Value::Bool(true))
            }
            "false" => {
                self.finish_bool("false", tag.self_closing)?;
                Ok(Value::Bool(false))
            }
            "array" => {
                self.enter()?;
                let value = self.parse_array(tag.self_closing);
                self.depth -= 1;
                value
            }
            "dict" => {
                self.enter()?;
                let value = self.parse_dict(tag.self_closing);
                self.depth -= 1;
                value
            }
            other => Err(format!("unsupported plist tag <{other}>")),
        }
    }

    /// Counts a container we are about to descend into.
    fn enter(&mut self) -> Result<(), String> {
        if self.depth >= MAX_DEPTH {
            return Err(format!("plist nesting exceeds {MAX_DEPTH} levels"));
        }
        self.depth += 1;
        Ok(())
    }

    fn parse_string(&mut self, self_closing: bool) -> Result<Value, String> {
        let text = self.read_element_text("string", self_closing)?;
        let value = unescape_xml(text)
            .ok_or_else(|| "invalid XML entity in string".to_string())?;
        Ok(Value::String(value))
    }

    fn parse_integer(&mut self, self_closing: bool) -> Result<Value, String> {
        let text = self.read_element_text("integer", self_closing)?.trim();
        let value = text
            .parse::<i64>()
            .map_err(|_| format!("invalid plist integer: {text}"))?;
        Ok(Value::Integer(value))
    }

    fn parse_data(&mut self, self_closing: bool) -> Result<Value, String> {
        let text = self.read_element_text("data", self_closing)?;
        Ok(Value::Data(base64_decoded_len(text)))
    }

    fn read_element_text(
        &mut self,
        name: &str,
        self_closing: bool,
    ) -> Result<&'a str, String> {
        if self_closing {
            return Ok("");
        }
        let text = self.read_text()?;
        let closing = self.read_tag()?;
        if !closing.closing || closing.name != name {
            return Err(format!("expected </{name}>"));
        }
        Ok(text)
    }

    fn finish_bool(
        &mut self,
        name: &str,
        self_closing: bool,
    ) -> Result<(), String> {
        if self_closing {
            return Ok(());
        }
        let closing = self.read_tag()?;
        if !closing.closing || closing.name != name {
            return Err(format!("expected </{name}>"));
        }
        Ok(())
    }

    fn parse_array(&mut self, self_closing: bool) -> Result<Value, String> {
        if self_closing {
            return Ok(Value::Array(Vec::new()));
        }
        let mut items = Vec::new();
        loop {
            if self.consume_closing_if("array")? {
                break;
            }
            items.push(self.parse_value()?);
        }
        Ok(Value::Array(items))
    }

    fn parse_dict(&mut self, self_closing: bool) -> Result<Value, String> {
        if self_closing {
            return Ok(Value::Dict(Vec::new()));
        }
        let mut entries = Vec::new();
        loop {
            if self.consume_closing_if("dict")? {
                break;
            }
            let key = self.parse_key()?;
            let value = self.parse_value()?;
            entries.push((key, value));
        }
        Ok(Value::Dict(entries))
    }

    fn consume_closing_if(&mut self, name: &str) -> Result<bool, String> {
        let saved = self.pos;
        self.skip_misc()?;
        if !self.rest().starts_with("</") {
            self.pos = saved;
            return Ok(false);
        }
        let tag = self.read_tag()?;
        if !tag.closing || tag.name != name {
            return Err(format!("expected </{name}>"));
        }
        Ok(true)
    }

    fn read_text(&mut self) -> Result<&'a str, String> {
        let start = self.pos;
        let Some(offset) = self.rest().find('<') else {
            return Err("unterminated XML text".into());
        };
        let end = self.pos + offset;
        let text = &self.input[start..end];
        self.pos = end;
        Ok(text)
    }
}

fn unescape_xml(text: &str) -> Option<String> {
    if !text.contains('&') {
        return Some(text.to_string());
    }
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        output.push_str(&rest[..index]);
        let after = &rest[index + 1..];
        let semi = after.find(';')?;
        let entity = &after[..semi];
        output.push(decode_entity(entity)?);
        rest = &after[semi + 1..];
    }
    output.push_str(rest);
    Some(output)
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let code = if let Some(hex) =
                entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X"))
            {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                entity.strip_prefix('#')?.parse::<u32>().ok()?
            };
            char::from_u32(code)
        }
    }
}

fn base64_decoded_len(text: &str) -> usize {
    let symbols = text
        .bytes()
        .filter(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/')
        })
        .count();
    (symbols * 6) / 8
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple Computer//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>sl</key>
  <dict>
    <key>architecture</key>
    <string>x86_64</string>
    <key>filename-size</key>
    <integer>9469</integer>
    <key>maintainer</key>
    <string>Orphaned &lt;orphan@voidlinux.org&gt; &amp; friends</string>
    <key>run_depends</key>
    <array>
      <string>glibc&gt;=2.36_1</string>
    </array>
    <key>alternatives</key>
    <dict>
      <key>7z</key>
      <array>
        <string>7z:/usr/bin/7zip</string>
      </array>
    </dict>
    <key>preserve</key>
    <true/>
    <key>install-msg</key>
    <data>UHJldmlvdXMgdmVyc2lvbnM=</data>
  </dict>
</dict>
</plist>
"#;

    #[test]
    fn parses_index_package_fields() {
        let mut seen = Vec::new();
        parse_index_packages(SAMPLE, |name, fields| {
            seen.push((name.to_string(), fields.to_vec()));
        })
        .unwrap();
        assert_eq!(seen.len(), 1);
        let (name, fields) = &seen[0];
        assert_eq!(name, "sl");
        assert!(
            fields.contains(&("filename-size".into(), Value::Integer(9469)))
        );
        assert!(fields.contains(&(
            "maintainer".into(),
            Value::String("Orphaned <orphan@voidlinux.org> & friends".into())
        )));
        assert!(fields.contains(&("preserve".into(), Value::Bool(true))));
        assert!(fields.contains(&("install-msg".into(), Value::Data(17))));
    }

    #[test]
    fn unescapes_numeric_entities() {
        assert_eq!(
            unescape_xml("caf&#233; &#x1f600; &quot;ok&quot;"),
            Some("café 😀 \"ok\"".to_string())
        );
    }

    #[test]
    fn rejects_bad_xml() {
        assert!(
            parse_index_packages("<plist><dict><key>x</key>", |_, _| {})
                .is_err()
        );
        assert!(
            parse_index_packages("<plist><array/></plist>", |_, _| {}).is_err()
        );
    }

    fn nested(depth: usize) -> String {
        let mut text =
            String::from("<plist><dict><key>sl</key><dict><key>arr</key>");
        for _ in 0..depth {
            text.push_str("<array>");
        }
        for _ in 0..depth {
            text.push_str("</array>");
        }
        text.push_str("</dict></dict></plist>");
        text
    }

    #[test]
    fn rejects_excessive_nesting() {
        // The package dict already counts as one level.
        assert!(parse_index_packages(&nested(100), |_, _| {}).is_err());
        parse_index_packages(&nested(MAX_DEPTH - 1), |_, _| {}).unwrap();
    }
}
