//! Post-format whitespace-only assertion and `// vuff: off` region restoration.

use std::ops::Range;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "source not preserved at line {line}, column {column}: \
     expected `{expected}`, formatter produced `{produced}`"
)]
pub struct PreservationError {
    pub line: usize,
    pub column: usize,
    pub expected: String,
    pub produced: String,
}

/// Both texts must hold the same lexemes; comments compare line-trimmed.
pub(crate) fn assert_preserved(original: &str, formatted: &str) -> Result<(), PreservationError> {
    let mut source = Lexemes::new(original);
    let mut output = Lexemes::new(formatted);
    loop {
        let (expected, produced) = (source.next(), output.next());
        let same = match (&expected, &produced) {
            (Some((_, a)), Some((_, b))) => {
                a == b
                    || (is_comment(a)
                        && is_comment(b)
                        && a.lines().map(str::trim).eq(b.lines().map(str::trim)))
            }
            (None, None) => return Ok(()),
            _ => false,
        };
        if !same {
            let source_at = expected.map_or(original.len(), |(o, _)| o);
            let output_at = produced.map_or(formatted.len(), |(o, _)| o);
            let (before, after) = original.split_at(source_at);
            let line_start = before.rfind('\n').map_or(0, |n| n + 1);
            return Err(PreservationError {
                line: before.bytes().filter(|&b| b == b'\n').count() + 1,
                column: before[line_start..].chars().count() + 1,
                expected: excerpt(after),
                produced: excerpt(&formatted[output_at..]),
            });
        }
    }
}

fn is_comment(s: &str) -> bool {
    s.starts_with("//") || s.starts_with("/*")
}

fn excerpt(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(32)
        .collect()
}

pub(crate) struct Lexemes<'a> {
    text: &'a str,
    offset: usize,
    names_macro: bool,
}

impl<'a> Lexemes<'a> {
    pub(crate) const fn new(text: &'a str) -> Self {
        Self {
            text,
            offset: 0,
            names_macro: false,
        }
    }
}

impl<'a> Iterator for Lexemes<'a> {
    type Item = (usize, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        let bytes = self.text.as_bytes();
        let mut start = self.offset;
        while start < bytes.len() && bytes[start].is_ascii_whitespace() {
            start += 1;
        }
        if start < bytes.len() && !bytes[start].is_ascii() {
            let rest = &self.text[start..];
            start += rest.find(|c: char| !c.is_whitespace())?;
        }
        if start >= bytes.len() {
            return None;
        }
        let rest = &self.text[start..];
        let mut len = lexeme_length(rest);
        if self.names_macro && rest.as_bytes().get(len) == Some(&b'(') {
            len += 1;
        }
        let lexeme = &rest[..len];
        self.names_macro = lexeme == "`define";
        self.offset = start + len;
        Some((start, lexeme))
    }
}

fn is_ascii_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn word_len(text: &str, skip: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = skip;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 128 {
            if !is_ascii_word(b) {
                return i;
            }
            i += 1;
        } else {
            return text[i..]
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                .map_or(text.len(), |end| i + end);
        }
    }
    bytes.len()
}

fn lexeme_length(text: &str) -> usize {
    let bytes = text.as_bytes();
    let b0 = bytes[0];
    match b0 {
        b'"' => string_length(text),
        b'`' => word_len(text, 1),
        b'\\' => text[1..]
            .find(char::is_whitespace)
            .map_or(text.len(), |end| 1 + end),
        b if b < 128 && is_ascii_word(b) => word_len(text, 0),
        b'/' if bytes.get(1) == Some(&b'/') => bytes
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(bytes.len()),
        b'/' if bytes.get(1) == Some(&b'*') => text.find("*/").map_or(text.len(), |end| end + 2),
        b if b >= 128 => {
            let c = text.chars().next().unwrap();
            if c.is_alphanumeric() {
                word_len(text, c.len_utf8())
            } else {
                c.len_utf8()
            }
        }
        _ => operator_len(bytes),
    }
}

/// Fast first-byte dispatch for the 50 multi-char SystemVerilog operators.
fn operator_len(b: &[u8]) -> usize {
    let b1 = b.get(1).copied().unwrap_or(0);
    let b2 = b.get(2).copied().unwrap_or(0);
    let b3 = b.get(3).copied().unwrap_or(0);
    match (b[0], b1, b2, b3) {
        (b'<', b'<', b'<', b'=') | (b'>', b'>', b'>', b'=') => 4,
        (b'<', b'<', b'<' | b'=', _)
        | (b'>', b'>', b'>' | b'=', _)
        | (b'=' | b'!', b'=', b'=' | b'?', _)
        | (b'|', b'-' | b'=', b'>', _)
        | (b'<', b'-', b'>', _)
        | (b'-', b'>', b'>', _)
        | (b'&', b'&', b'&', _)
        | (b'#', b'-' | b'=', b'#', _) => 3,
        (b':', b'/', _, _) if !matches!(b2, b'/' | b'*') => 2,
        (
            b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^' | b'=' | b'!' | b'<' | b'>',
            b'=',
            _,
            _,
        )
        | (b'<', b'<', _, _)
        | (b'>' | b'=', b'>', _, _)
        | (b'&', b'&', _, _)
        | (b'|', b'|', _, _)
        | (b'*', b'*' | b'>', _, _)
        | (b'+', b'+' | b':', _, _)
        | (b'-', b'-' | b'>' | b':', _, _)
        | (b':', b':' | b'=', _, _)
        | (b'#', b'#', _, _)
        | (b'~', b'&' | b'|' | b'^', _, _)
        | (b'^', b'~', _, _)
        | (b'\'', b'{', _, _) => 2,
        _ => 1,
    }
}

fn string_length(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut escaped = false;
    let mut i = 1;
    while i < bytes.len() {
        match bytes[i] {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return i + 1,
            b'\n' => return i,
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

// -------- `// vuff: off` / `// verilog_format: off` regions --------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Switch {
    Off,
    On,
}

fn switch(lexeme: &str) -> Option<Switch> {
    let comment = lexeme.strip_prefix("//")?.trim_start();
    let setting = comment
        .strip_prefix("vuff:")
        .or_else(|| comment.strip_prefix("verilog_format:"))?;
    match setting.split_whitespace().next()? {
        "off" => Some(Switch::Off),
        "on" => Some(Switch::On),
        _ => None,
    }
}

pub(crate) fn is_switch(comment: &str) -> bool {
    switch(comment).is_some()
}

fn regions(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut open = None;
    for (offset, lexeme) in Lexemes::new(text) {
        match (switch(lexeme), open) {
            (Some(Switch::Off), None) => open = Some(offset),
            (Some(Switch::On), Some(start)) => {
                out.push(start..offset + lexeme.len());
                open = None;
            }
            _ => {}
        }
    }
    out.extend(open.map(|start| start..text.len()));
    out
}

pub(crate) fn restore_regions(original: &str, formatted: String) -> String {
    if !original.contains("vuff:") && !original.contains("verilog_format:") {
        return formatted;
    }
    let sources = regions(original);
    if sources.is_empty() {
        return formatted;
    }
    let mut restored = String::with_capacity(formatted.len());
    let mut end = 0;
    for (output, source) in regions(&formatted).into_iter().zip(sources) {
        restored.push_str(&formatted[end..output.start]);
        restored.push_str(&original[source]);
        end = output.end;
    }
    restored.push_str(&formatted[end..]);
    if !restored.ends_with('\n') {
        restored.push('\n');
    }
    restored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_whitespace_only_changes() {
        assert_eq!(assert_preserved("a  b\n;", "a b;\n"), Ok(()));
    }

    #[test]
    fn rejects_a_changed_separator() {
        for (original, formatted) in [
            ("int a;", "inta;"),
            ("a = - -b;", "a = --b;"),
            ("a & &b;", "a && b;"),
            ("a ^ ~b;", "a ^~ b;"),
            ("\\a+b c;", "\\a+bc;"),
            ("\"a b\";", "\"a  b\";"),
            ("`define F(x) x", "`define F (x) x"),
            ("`define F (x)", "`define F(x)"),
            ("a // b\nc;", "a // b c;"),
        ] {
            assert!(
                assert_preserved(original, formatted).is_err(),
                "{original:?}"
            );
        }
    }

    #[test]
    fn accepts_a_comment_that_moves() {
        for (original, formatted) in [
            ("a;\n/* b\n   c */", "a;\n  /* b\n     c */"),
            ("x:/* why */y;", "x: /* why */ y;"),
            ("a;  // b  \n", "a; // b\n"),
        ] {
            assert_eq!(
                assert_preserved(original, formatted),
                Ok(()),
                "{original:?}"
            );
        }
    }

    #[test]
    fn reports_where_the_source_was_altered() {
        for (original, formatted) in [
            ("a;\n  b, c;", "a;\nc;"),
            ("a;\n  b", "a;\n"),
            ("a;\n  b", "a;\n`b"),
        ] {
            let error = assert_preserved(original, formatted).unwrap_err();
            assert_eq!((error.line, error.column), (2, 3), "{original:?}");
        }
        assert!(assert_preserved("a;\n", "a; a;\n").is_err());
    }
}
