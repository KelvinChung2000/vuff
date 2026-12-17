//! SystemVerilog formatter. Tokens are written as they are; only the
//! whitespace between them changes. Masks derived from the CST decide
//! spacing, indentation and line breaks, and [`verbatim`] applies them
//! in one pass. [`preservation`] rejects output that changes more.

mod align;
mod attribute;
mod context;
mod expr;
mod extent;
mod format_ext;
mod gap;
mod indent_map;
mod list;
mod module;
mod preservation;
mod punctuation;
mod source_text;
mod stmt;
mod tokens;
mod trivia;
mod unformatted;
mod verbatim;

use std::path::PathBuf;

use vuff_config::FormatOptions;
use vuff_formatter::print;
use vuff_sv_ast::{assert_roundtrip, parse, tokens};

use crate::context::{print_options_from, FormatCtx, FormatCtxMasks, Formatter};
use crate::expr::build_macro_calls;
use crate::extent::token_extents;
use crate::format_ext::Format;
use crate::preservation::assert_preserved;
pub use crate::preservation::PreservationError;
use crate::source_text::SourceTextRoot;
use crate::unformatted::restore_regions;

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
///
/// The line ending of the first line is used for the whole output. A
/// leading byte-order mark is kept.
pub fn format_source(src: &str, opts: &FormatOptions) -> Result<String, FormatError> {
    if let Some(text) = src.strip_prefix(BYTE_ORDER_MARK) {
        return Ok(format!("{BYTE_ORDER_MARK}{}", format_source(text, opts)?));
    }
    let uses_crlf = src
        .split_once('\n')
        .is_some_and(|(first_line, _)| first_line.ends_with('\r'));
    let formatted = format_lf_source(&src.replace("\r\n", "\n"), opts)?;
    Ok(if uses_crlf {
        formatted.replace('\n', "\r\n")
    } else {
        formatted
    })
}

fn format_lf_source(src: &str, opts: &FormatOptions) -> Result<String, FormatError> {
    let parsed = parse(src, &PathBuf::from("<input>"))?;
    assert_roundtrip(&parsed.text, &parsed.tree)?;

    let toks = tokens(&parsed.tree);
    let macro_calls = build_macro_calls(&parsed, &toks);
    let extents = token_extents(&parsed, &toks, &macro_calls);
    let trivia_map = trivia::build(&parsed, &extents);
    let masks = FormatCtxMasks::build(&parsed, &toks, &extents, &trivia_map, macro_calls);
    let ctx = FormatCtx::new(opts, &parsed, &toks, &extents, &trivia_map, &masks);
    let mut f = Formatter::new(opts, toks.len() * 2 + 4);
    SourceTextRoot.fmt(&ctx, &mut f);
    f.align_columns();

    let print_options = print_options_from(opts);
    let source_only = print(&f.without_insertions(), &print_options);
    assert_preserved(src, &restore_regions(src, source_only))?;
    Ok(restore_regions(src, print(&f.out, &print_options)))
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
