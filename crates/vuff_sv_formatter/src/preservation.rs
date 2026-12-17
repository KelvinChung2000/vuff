//! Post-format assertion that the formatter changed whitespace only.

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

const EXCERPT_CHARS: usize = 32;

const OPERATORS: [&str; 50] = [
    "<<<=", ">>>=", "<<<", ">>>", "===", "!==", "==?", "!=?", "<<=", ">>=", "|->", "|=>", "<->",
    "->>", "&&&", "#-#", "#=#", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "==",
    "!=", "<=", ">=", "&&", "||", "**", "++", "--", "->", "=>", "*>", "::", "+:", "-:", ":=", ":/",
    "##", "~&", "~|", "~^", "^~", "'{",
];

/// Both texts must hold the same lexemes. Comments may move as a block,
/// so only the text of each of their lines is compared.
pub(crate) fn assert_preserved(original: &str, formatted: &str) -> Result<(), PreservationError> {
    let mut source = Lexemes::new(original);
    let mut output = Lexemes::new(formatted);
    loop {
        let (expected, produced) = (source.next(), output.next());
        let is_same = match (&expected, &produced) {
            (Some((_, expected)), Some((_, produced))) => is_same_lexeme(expected, produced),
            (None, None) => return Ok(()),
            _ => false,
        };
        if !is_same {
            let source_at = expected.map_or(original.len(), |(offset, _)| offset);
            let output_at = produced.map_or(formatted.len(), |(offset, _)| offset);
            return Err(mismatch(original, source_at, &formatted[output_at..]));
        }
    }
}

fn is_same_lexeme(a: &str, b: &str) -> bool {
    if is_comment(a) && is_comment(b) {
        a.lines().map(str::trim).eq(b.lines().map(str::trim))
    } else {
        a == b
    }
}

fn is_comment(lexeme: &str) -> bool {
    lexeme.starts_with("//") || lexeme.starts_with("/*")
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
        let rest = &self.text[self.offset..];
        let start = self.offset + rest.find(|c: char| !c.is_whitespace())?;
        let rest = &self.text[start..];
        let mut length = lexeme_length(rest);
        // The `(` of a macro with arguments must touch the macro name.
        if self.names_macro && rest[length..].starts_with('(') {
            length += 1;
        }
        self.names_macro = &rest[..length] == "`define";
        self.offset = start + length;
        Some((start, &rest[..length]))
    }
}

fn lexeme_length(text: &str) -> usize {
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let first = text.chars().next().map_or(0, char::len_utf8);
    let run = |skip: usize, accepts: &dyn Fn(char) -> bool| {
        text[skip..]
            .find(|c| !accepts(c))
            .map_or(text.len(), |end| skip + end)
    };
    match text.as_bytes()[0] {
        b'"' => string_length(text),
        b'`' => run(first, &is_word),
        b'\\' => run(first, &|c| !c.is_whitespace()),
        _ if text.starts_with(is_word) => run(0, &is_word),
        _ if text.starts_with("//") => text.find('\n').unwrap_or(text.len()),
        _ if text.starts_with("/*") => text.find("*/").map_or(text.len(), |end| end + 2),
        _ => OPERATORS
            .iter()
            .find(|operator| text.starts_with(**operator) && !splits_comment(text, operator))
            .map_or(first, |operator| operator.len()),
    }
}

/// The `/` of `x:/* why */` opens a comment.
fn splits_comment(text: &str, operator: &str) -> bool {
    let slash = operator.len() - 1;
    operator.ends_with('/') && is_comment(&text[slash..])
}

fn string_length(text: &str) -> usize {
    let mut is_escaped = false;
    for (offset, c) in text.char_indices().skip(1) {
        match c {
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            '"' => return offset + 1,
            '\n' => return offset,
            _ => {}
        }
    }
    text.len()
}

fn mismatch(original: &str, offset: usize, produced: &str) -> PreservationError {
    let (before, after) = original.split_at(offset);
    let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
    PreservationError {
        line: before.matches('\n').count() + 1,
        column: before[line_start..].chars().count() + 1,
        expected: excerpt(after),
        produced: excerpt(produced),
    }
}

fn excerpt(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(EXCERPT_CHARS)
        .collect()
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
