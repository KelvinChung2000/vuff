//! Conversion between byte offsets and LSP positions, and line edits.

use std::ops::Range;

use tower_lsp::lsp_types::{Position, TextEdit};
use vuff_linter::Edit;
use vuff_sv_ast::LineIndex;

/// One text with the index of its lines. LSP columns count UTF-16 units.
pub struct Document<'a> {
    text: &'a str,
    lines: LineIndex,
}

impl<'a> Document<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            lines: LineIndex::new(text),
        }
    }

    pub fn position(&self, offset: usize) -> Position {
        let line = self.lines.position(self.text, offset).line - 1;
        let before = &self.text[self.lines.line_start(offset)..offset];
        let column = before.encode_utf16().count();
        Position::new(line as u32, column as u32)
    }

    pub fn range(&self, range: Range<usize>) -> tower_lsp::lsp_types::Range {
        tower_lsp::lsp_types::Range::new(self.position(range.start), self.position(range.end))
    }

    pub fn text_edit(&self, edit: &Edit) -> TextEdit {
        TextEdit::new(self.range(edit.range.clone()), edit.replacement.clone())
    }

    /// The start of the line that contains `offset` and the start of the
    /// next one.
    pub fn line_around(&self, offset: usize) -> Range<usize> {
        let rest = &self.text[offset..];
        let end = rest
            .find('\n')
            .map_or(self.text.len(), |length| offset + length + 1);
        self.lines.line_start(offset)..end
    }
}

/// The edits that turn `old` into `new`, as whole lines. Formatting keeps
/// every character that is not white space, so both texts are cut where the
/// same number of those characters ends a line. A client can then apply any
/// subset without losing a token. Texts that differ in more than white space
/// give one edit.
pub fn line_edits(old: &str, new: &str) -> Vec<Edit> {
    let cuts = if ink(old).eq(ink(new)) {
        shared_line_ends(old, new)
    } else {
        Vec::new()
    };
    let mut edits = Vec::new();
    let mut begin = (0, 0);
    for end in cuts.into_iter().chain([(old.len(), new.len())]) {
        let (before, after) = (&old[begin.0..end.0], &new[begin.1..end.1]);
        if before != after {
            edits.push(Edit {
                range: begin.0..end.0,
                replacement: after.to_owned(),
            });
        }
        begin = end;
    }
    edits
}

/// Offsets in both texts after lines that end with the same amount of ink.
fn shared_line_ends(old: &str, new: &str) -> Vec<(usize, usize)> {
    let mut new_ends = line_ends(new).peekable();
    let mut cuts = Vec::new();
    for (old_end, amount) in line_ends(old) {
        while new_ends.next_if(|&(_, other)| other < amount).is_some() {}
        if let Some((new_end, _)) = new_ends.next_if(|&(_, other)| other == amount) {
            cuts.push((old_end, new_end));
        }
    }
    cuts
}

/// The end offset of each line with the number of ink characters before it.
fn line_ends(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    text.split_inclusive('\n')
        .scan((0, 0), |(end, amount), line| {
            *end += line.len();
            *amount += ink(line).count();
            Some((*end, *amount))
        })
}

/// The characters that formatting keeps.
fn ink(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().filter(|c| !c.is_whitespace())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_utf16_code_units() {
        let source = "// \u{e9}\u{1f600}x\nlogic a;";
        let document = Document::new(source);
        for (marker, expected) in [
            ("\u{e9}", Position::new(0, 3)),
            ("x", Position::new(0, 6)),
            ("logic", Position::new(1, 0)),
            ("a;", Position::new(1, 6)),
        ] {
            let offset = source.find(marker).unwrap();
            assert_eq!(document.position(offset), expected, "marker: {marker}");
        }
    }

    #[test]
    fn every_line_edit_keeps_the_characters() {
        for (old, new, expected) in [
            ("a\n b\n c\nd\n", "a\nb\nc\nd\n", 2),
            (" a\nb\n c\n", "a\nb\nc\n", 2),
            ("a; end\nend\n", "a;\nend\nend\n", 1),
            ("a\n\n\nb\n", "a\n\nb\n", 1),
            ("a b", "a\nb\n", 1),
            ("a\n", "a\n", 0),
        ] {
            let edits = line_edits(old, new);
            assert_eq!(edits.len(), expected, "{old:?}: {edits:?}");
            let mut applied = old.to_owned();
            for edit in edits.iter().rev() {
                let replaced = &old[edit.range.clone()];
                assert!(
                    ink(replaced).eq(ink(&edit.replacement)),
                    "{old:?}: {edit:?}"
                );
                applied.replace_range(edit.range.clone(), &edit.replacement);
            }
            assert_eq!(applied, new);
        }
    }
}
