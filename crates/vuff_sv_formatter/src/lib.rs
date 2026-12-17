//! SystemVerilog formatter. Tokens are written as they are; only the
//! whitespace between them changes. A single CST pass computes per-token
//! flags, depth, roles, and spans; [`emit`] writes them in one pass and
//! [`preservation`] rejects output that changes anything besides whitespace.

mod align;
mod analyze;
mod attribute;
mod columns;
mod directive_lines;
mod emit;
mod expr;
mod flags;
mod gap;
mod indent_map;
mod list;
mod module_spans;
mod parent;
mod preservation;
mod punctuation;
mod stmt;
mod trivia;

use std::borrow::Cow;
use std::path::PathBuf;

use vuff_config::FormatOptions;
use vuff_sv_ast::{assert_roundtrip_tokens, parse, tokens};

pub use crate::preservation::PreservationError;
use crate::preservation::{assert_preserved, restore_regions};

pub const BYTE_ORDER_MARK: char = '\u{feff}';

#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error(transparent)]
    Parse(#[from] vuff_sv_ast::ParseError),
    #[error(transparent)]
    RoundTrip(#[from] vuff_sv_ast::RoundTripError),
    #[error(transparent)]
    NotPreserved(#[from] PreservationError),
}

/// Format a SystemVerilog source string. Fails rather than returning
/// output that differs from `src` in anything but whitespace.
pub fn format_source(src: &str, opts: &FormatOptions) -> Result<String, FormatError> {
    if let Some(text) = src.strip_prefix(BYTE_ORDER_MARK) {
        return Ok(format!("{BYTE_ORDER_MARK}{}", format_source(text, opts)?));
    }
    let uses_crlf = src
        .split_once('\n')
        .is_some_and(|(first_line, _)| first_line.ends_with('\r'));
    let lf: Cow<'_, str> = if src.contains("\r\n") {
        Cow::Owned(src.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(src)
    };
    let formatted = format_lf_source(&lf, opts)?;
    Ok(if uses_crlf {
        formatted.replace('\n', "\r\n")
    } else {
        formatted
    })
}

fn format_lf_source(src: &str, opts: &FormatOptions) -> Result<String, FormatError> {
    let parsed = parse(src, &PathBuf::from("<input>"))?;
    let toks = tokens(&parsed.tree);
    assert_roundtrip_tokens(&parsed.text, &toks)?;

    let prep = trivia::build(&parsed, &toks);
    let analysis = analyze::analyze(&parsed, &toks, &prep);
    let (source_only, full) = emit::format_file(opts, &parsed, &toks, &prep, &analysis);

    if let Some(source_only) = source_only {
        assert_preserved(src, &restore_regions(src, source_only))?;
        Ok(restore_regions(src, full))
    } else {
        let restored = restore_regions(src, full);
        assert_preserved(src, &restored)?;
        Ok(restored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vuff_config::{BeginStyle, IndentStyle};

    fn fmt(src: &str) -> String {
        format_source(src, &FormatOptions::default()).unwrap()
    }

    #[test]
    fn empty_module_is_preserved() {
        let src = "module m;\nendmodule\n";
        assert_eq!(fmt(src), src);
    }

    #[test]
    fn normalizes_trailing_whitespace() {
        let src = "module m;   \nendmodule\n";
        let out = fmt(src);
        for line in out.lines() {
            assert_eq!(line, line.trim_end(), "trailing ws: {line:?}");
        }
    }

    #[test]
    fn collapses_blank_line_runs() {
        let src = "module m;\n\n\n\nendmodule\n";
        let out = fmt(src);
        assert!(
            !out.contains("\n\n\n"),
            "more than one blank line survived: {out:?}"
        );
    }

    #[test]
    fn reindents_inside_begin() {
        let src = "module m;\ninitial begin\nx = 1;\nend\nendmodule\n";
        let out = fmt(src);
        let lines: Vec<&str> = out.lines().collect();
        let assign = lines
            .iter()
            .find(|l| l.trim() == "x = 1;")
            .expect("x = 1; line present");
        assert!(
            assign.starts_with(' ') || assign.starts_with('\t'),
            "not indented inside begin: {assign:?}"
        );
    }

    #[test]
    fn tab_indent_style() {
        let opts = FormatOptions {
            indent_style: IndentStyle::Tabs,
            ..FormatOptions::default()
        };
        let src = "module m;\ninitial begin\nx = 1;\nend\nendmodule\n";
        let out = format_source(src, &opts).unwrap();
        assert!(out.contains("\tx = 1;"), "expected tab in {out:?}");
    }

    #[test]
    fn ensures_terminating_newline() {
        let src = "module m; endmodule";
        let out = fmt(src);
        assert!(out.ends_with('\n'));
        let nl_count = out.chars().filter(|&c| c == '\n').count();
        assert_eq!(nl_count, 1, "exactly one trailing nl: {out:?}");
    }

    #[test]
    fn line_ending_follows_the_first_line() {
        let lf =
            "module m;\n\n  `define X \\\n    1\n  /* a\n   b */\n  logic a; // c\nendmodule\n";
        let crlf = lf.replace('\n', "\r\n");
        let mixed_crlf = lf.replacen('\n', "\r\n", 1);
        let mixed_lf = crlf.replacen("\r\n", "\n", 1);
        for (input, expected) in [
            (lf, lf),
            (&crlf, &crlf),
            (&mixed_crlf, &crlf),
            (&mixed_lf, lf),
        ] {
            assert_eq!(fmt(input), expected, "input: {input:?}");
        }
    }

    #[test]
    fn byte_order_mark_is_kept() {
        assert_eq!(
            fmt("\u{feff}module m;endmodule"),
            "\u{feff}module m; endmodule\n"
        );
    }

    #[test]
    fn unparsable_source_is_located() {
        for (src, message) in [
            (
                "module m;\n  wire a = ;\nendmodule\n",
                "line 2, column 10: syntax error",
            ),
            (
                "module m;\n  `FOO(a)\n  wire b = ;\nendmodule\n",
                "line 3, column 10: syntax error (macros not defined in this file: `FOO`)",
            ),
        ] {
            let error = format_source(src, &FormatOptions::default()).unwrap_err();
            assert_eq!(error.to_string(), message);
        }
    }

    #[test]
    fn comments_preserved_inline() {
        let src = "module m; // inline\nendmodule\n";
        let out = fmt(src);
        assert!(out.contains("// inline"), "output: {out:?}");
    }

    #[test]
    fn comments_preserved_leading() {
        let src = "// leading\nmodule m;\nendmodule\n";
        let out = fmt(src);
        assert!(out.contains("// leading"), "output: {out:?}");
    }

    #[test]
    fn begin_style_allman_breaks_before_begin() {
        let opts = FormatOptions {
            begin_style: BeginStyle::Allman,
            ..FormatOptions::default()
        };
        let src = "module m;\ninitial begin\nend\nendmodule\n";
        let out = format_source(src, &opts).unwrap();
        let has_begin_on_line = out.lines().any(|l| l.trim() == "begin");
        assert!(
            has_begin_on_line,
            "allman style did not isolate begin: {out:?}"
        );
    }
}
