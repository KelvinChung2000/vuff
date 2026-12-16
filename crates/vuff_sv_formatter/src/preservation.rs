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

pub(crate) fn assert_preserved(original: &str, formatted: &str) -> Result<(), PreservationError> {
    let mut source = visible_chars(original);
    let mut output = visible_chars(formatted);
    loop {
        let (expected, produced) = (source.next(), output.next());
        if expected.map(|(_, c)| c) != produced.map(|(_, c)| c) {
            let source_at = expected.map_or(original.len(), |(offset, _)| offset);
            let output_at = produced.map_or(formatted.len(), |(offset, _)| offset);
            return Err(mismatch(original, source_at, &formatted[output_at..]));
        }
        if expected.is_none() {
            return Ok(());
        }
    }
}

fn visible_chars(text: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    text.char_indices().filter(|(_, c)| !c.is_whitespace())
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
