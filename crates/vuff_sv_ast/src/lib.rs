//! Thin ergonomic wrapper over `sv-parser`.
//!
//! sv-parser is a two-step pipeline: preprocess → parse. Token `Locate`
//! offsets are into the **preprocessed** text, not the caller-provided
//! source. This module exposes a `Parsed` struct carrying both the tree
//! and the preprocessed text so the formatter can extract inter-token
//! trivia consistently with the offsets.
//!
//! [`Parsed::original`] keeps the caller's text, and [`DirectiveSpan`]
//! links the two, so conditional branches and macro calls can be printed
//! as written. `` `include `` directives are never expanded.

pub use sv_parser::{
    ClassConstructorDeclaration, ConditionalExpression, ConstraintExpression, ConstraintSet,
    DirectiveDetail, DirectiveKind, DirectiveSpan, FunctionStatementOrNull, GenerateBlock,
    GenerateItem, IfGenerateConstruct, IfdefBranch, IfdefBranchKind, IfdefChain, IncludeDirective,
    Locate, MacroDef, MacroDefArg, MacroUsage, ModuleItem, NodeEvent, PackageImportDeclaration,
    Paren, PpRange, PreprocessedText, RefNode, Statement, StatementItem, StatementOrNull,
    SyntaxTree,
};

mod opaque_macro;

use opaque_macro::StandIns;

use std::fmt;
use std::path::{Path, PathBuf};

use sv_parser::{parse_sv_pp, preprocess_str};

pub use sv_parser::{Define, DefineText, Defines};

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error(transparent)]
    Syntax(SyntaxError),
    #[error(transparent)]
    Parser(sv_parser::Error),
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub struct SyntaxError {
    pub position: Option<SourcePosition>,
    /// Macros that the source calls but does not define.
    pub undefined_macros: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourcePosition {
    /// Line number, from 1.
    pub line: usize,
    /// Column in characters, from 1.
    pub column: usize,
    /// Byte offset into the source.
    pub offset: usize,
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const NAMED_MACROS: usize = 5;
        match self.position {
            Some(SourcePosition { line, column, .. }) => {
                write!(f, "line {line}, column {column}: syntax error")?;
            }
            None => f.write_str("syntax error; the parser reported no position")?,
        }
        if self.undefined_macros.is_empty() {
            return Ok(());
        }
        let named: Vec<String> = self
            .undefined_macros
            .iter()
            .take(NAMED_MACROS)
            .map(|name| format!("`{name}`"))
            .collect();
        let unnamed = self.undefined_macros.len() - named.len();
        write!(f, " (macros not defined in this file: {}", named.join(", "))?;
        if unnamed > 0 {
            write!(f, " and {unnamed} more")?;
        }
        f.write_str(")")
    }
}

impl ParseError {
    /// The `` `include `` file that no include directory has.
    #[must_use]
    pub fn missing_include(&self) -> Option<&Path> {
        let Self::Parser(sv_parser::Error::Include { source }) = self else {
            return None;
        };
        let mut source = source.as_ref();
        while let sv_parser::Error::Include { source: inner } = source {
            source = inner;
        }
        match source {
            sv_parser::Error::File { path, .. } => Some(path),
            _ => None,
        }
    }

    fn new(
        error: sv_parser::Error,
        source: &str,
        path: &Path,
        undefined_macros: Vec<String>,
    ) -> Self {
        let position = match error {
            sv_parser::Error::Parse(Some((failed_path, offset))) if failed_path == path => {
                Some(LineIndex::new(source).position(source, offset))
            }
            sv_parser::Error::Parse(None) => None,
            error => return Self::Parser(error),
        };
        Self::Syntax(SyntaxError {
            position,
            undefined_macros,
        })
    }
}

/// Finds the line and column of many offsets in one text.
#[derive(Debug)]
pub struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    #[must_use]
    pub fn new(source: &str) -> Self {
        let after_newlines = source.match_indices('\n').map(|(position, _)| position + 1);
        Self {
            starts: std::iter::once(0).chain(after_newlines).collect(),
        }
    }

    /// `offset` must lie in the `source` that the index was built from.
    #[must_use]
    pub fn position(&self, source: &str, offset: usize) -> SourcePosition {
        let line = self.starts.partition_point(|&start| start <= offset);
        SourcePosition {
            line,
            column: source[self.starts[line - 1]..offset].chars().count() + 1,
            offset,
        }
    }

    /// Byte offset at which the line that contains `offset` starts.
    #[must_use]
    pub fn line_start(&self, offset: usize) -> usize {
        self.starts[self.starts.partition_point(|&start| start <= offset) - 1]
    }
}

/// What the caller knows about the code around one source file.
#[derive(Debug, Default)]
pub struct ParseInputs {
    pub defines: Defines,
    /// Directories searched for `` `include `` files. When this is empty,
    /// the directives stay in the text as written.
    pub include_paths: Vec<PathBuf>,
}

/// The result of parsing — tree plus the preprocessed source used as the
/// basis for token offsets, and the untouched caller-supplied source
/// kept alongside for directive re-splicing.
pub struct Parsed {
    pub tree: SyntaxTree,
    pub text: String,
    pub original: String,
    pub original_path: std::path::PathBuf,
}

impl Parsed {
    /// Map a byte position in [`Self::text`] (the preprocessed source) to
    /// the corresponding byte in [`Self::original`]. `None` if the pp
    /// byte was synthesized or came from an `` `include `` of a different
    /// file.
    #[must_use]
    pub fn origin_in_original(&self, pp_pos: usize) -> Option<usize> {
        let loc = Locate {
            offset: pp_pos,
            line: 0,
            len: 1,
        };
        let (path, orig_pos) = self.tree.get_origin(&loc)?;
        if path.as_path() == self.original_path {
            Some(orig_pos)
        } else {
            None
        }
    }
}

/// Parse `source` without reading any other file.
pub fn parse(source: &str, path: &Path) -> Result<Parsed, ParseError> {
    parse_with(source, path, &ParseInputs::default())
}

/// Parse `source`. A call to a macro that neither `source` nor `inputs`
/// defines stands for whatever the grammar accepts at that place.
pub fn parse_with(source: &str, path: &Path, inputs: &ParseInputs) -> Result<Parsed, ParseError> {
    const ALLOW_INCOMPLETE: bool = false;

    let StandIns {
        defines,
        undefined_macros,
    } = opaque_macro::stand_ins(source, path, inputs)
        .map_err(|error| ParseError::new(error, source, path, Vec::new()))?;
    let (pp, defines) = preprocess(source, path, &defines, &inputs.include_paths, false)
        .map_err(|error| ParseError::new(error, source, path, undefined_macros.clone()))?;
    let text = pp.text().to_owned();
    let (tree, _) = parse_sv_pp(pp, defines, ALLOW_INCOMPLETE)
        .map_err(|error| ParseError::new(error, source, path, undefined_macros))?;
    Ok(Parsed {
        tree,
        text,
        original: source.to_owned(),
        original_path: path.to_owned(),
    })
}

fn preprocess(
    source: &str,
    path: &Path,
    defines: &Defines,
    include_paths: &[PathBuf],
    strip_comments: bool,
) -> Result<(PreprocessedText, Defines), sv_parser::Error> {
    preprocess_str(
        source,
        path,
        defines,
        include_paths,
        include_paths.is_empty(),
        strip_comments,
        0,
        0,
    )
}

/// A single token seen by the parser, in source order.
#[derive(Debug, Clone, Copy)]
pub struct Token<'a> {
    /// Byte offset into the **preprocessed** source.
    pub offset: usize,
    /// Byte length of the token text.
    pub len: usize,
    /// Token text (== preprocessed[offset..offset+len]).
    pub text: &'a str,
}

impl Token<'_> {
    #[must_use]
    pub const fn end(&self) -> usize {
        self.offset + self.len
    }
}

#[must_use]
pub fn tokens(tree: &SyntaxTree) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    for node in tree {
        if let RefNode::Locate(loc) = node {
            if let Some(text) = tree.get_str(loc) {
                if text.is_empty() || text.chars().all(char::is_whitespace) {
                    continue;
                }
                // Comments are surfaced as Locate leaves too; treat them as
                // inter-token trivia (the formatter reconstructs them from
                // src[prev..next]), not as real tokens.
                if is_comment_text(text) {
                    continue;
                }
                out.push(Token {
                    offset: loc.offset,
                    len: text.len(),
                    text,
                });
            }
        }
    }
    out.sort_by_key(|t| t.offset);
    out.dedup_by_key(|t| (t.offset, t.len));
    out
}

fn is_comment_text(s: &str) -> bool {
    let trimmed = s.trim_start();
    trimmed.starts_with("//") || trimmed.starts_with("/*")
}

#[derive(Debug, thiserror::Error)]
pub enum RoundTripError {
    #[error("token at offset {offset} has text {token:?} but preprocessed source has {actual:?}")]
    TokenMismatch {
        offset: usize,
        token: String,
        actual: String,
    },
    #[error(
        "reconstructed ({reconstructed} bytes) differs from preprocessed source ({original} bytes)"
    )]
    LengthMismatch {
        reconstructed: usize,
        original: usize,
    },
}

/// Reconstruct the preprocessed source from tokens + inter-token trivia.
/// Returns `Ok` iff the reconstruction equals the preprocessed source
/// byte-for-byte. Pass `parsed.text` as `text`.
pub fn assert_roundtrip(text: &str, tree: &SyntaxTree) -> Result<(), RoundTripError> {
    let toks = tokens(tree);
    let mut reconstructed = String::with_capacity(text.len());
    let mut cursor: usize = 0;
    for t in &toks {
        if t.offset < cursor {
            continue;
        }
        reconstructed.push_str(&text[cursor..t.offset]);
        let actual = &text[t.offset..t.offset + t.len];
        if actual != t.text {
            return Err(RoundTripError::TokenMismatch {
                offset: t.offset,
                token: t.text.to_owned(),
                actual: actual.to_owned(),
            });
        }
        reconstructed.push_str(t.text);
        cursor = t.end();
    }
    reconstructed.push_str(&text[cursor..]);
    if reconstructed.len() != text.len() || reconstructed != text {
        return Err(RoundTripError::LengthMismatch {
            reconstructed: reconstructed.len(),
            original: text.len(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn parse_ok(src: &str) -> Parsed {
        parse(src, &PathBuf::from("test.sv")).expect("parse ok")
    }

    #[test]
    fn parses_empty_module() {
        let src = "module m; endmodule\n";
        let p = parse_ok(src);
        let toks = tokens(&p.tree);
        assert!(!toks.is_empty());
        assert_eq!(toks.first().map(|t| t.text), Some("module"));
        assert!(toks.iter().any(|t| t.text == "endmodule"));
    }

    #[test]
    fn roundtrip_preserves_source() {
        let src = "module m;\n  initial begin\n    $display(\"hi\");\n  end\nendmodule\n";
        let p = parse_ok(src);
        assert_roundtrip(&p.text, &p.tree).expect("round-trip");
    }

    #[test]
    fn roundtrip_preserves_comments() {
        let src = "// leading\nmodule m; // inline\n  /* block */\nendmodule\n";
        let p = parse_ok(src);
        assert_roundtrip(&p.text, &p.tree).expect("round-trip");
    }

    #[test]
    fn roundtrip_handles_attributes() {
        let src = "(* full_case *)\nmodule m;\nendmodule\n";
        let p = parse_ok(src);
        assert_roundtrip(&p.text, &p.tree).expect("attributes round-trip");
    }
}
