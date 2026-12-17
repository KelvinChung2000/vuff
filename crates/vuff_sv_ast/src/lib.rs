//! Thin wrapper over `sv-parser` (preprocess → parse) keeping both
//! preprocessed and original source for trivia and directive re-splicing.

pub use sv_parser::{
    ClassConstructorDeclaration, ConditionalExpression, ConstraintExpression, ConstraintSet,
    Define, DefineText, Defines, DirectiveDetail, DirectiveKind, DirectiveSpan,
    FunctionStatementOrNull, GenerateBlock, GenerateItem, IfGenerateConstruct, IfdefBranch,
    IfdefBranchKind, IfdefChain, IncludeDirective, Locate, MacroDef, MacroDefArg, MacroUsage,
    ModuleItem, NodeEvent, PackageImportDeclaration, Paren, PpRange, PreprocessedText, RefNode,
    Statement, StatementItem, StatementOrNull, SyntaxTree,
};

mod opaque_macro;

use std::fmt;
use std::path::{Path, PathBuf};

use sv_parser::{parse_sv_pp, preprocess_str};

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
    pub undefined_macros: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourcePosition {
    pub line: usize,
    pub column: usize,
    pub offset: usize,
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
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
            .take(5)
            .map(|n| format!("`{n}`"))
            .collect();
        write!(f, " (macros not defined in this file: {}", named.join(", "))?;
        let unnamed = self.undefined_macros.len() - named.len();
        if unnamed > 0 {
            write!(f, " and {unnamed} more")?;
        }
        f.write_str(")")
    }
}

impl ParseError {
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

/// Maps byte offsets to 1-based line/column positions.
#[derive(Debug)]
pub struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    #[must_use]
    pub fn new(source: &str) -> Self {
        let mut starts = vec![0];
        starts.extend(
            source
                .bytes()
                .enumerate()
                .filter_map(|(i, b)| (b == b'\n').then_some(i + 1)),
        );
        Self { starts }
    }

    #[must_use]
    pub fn position(&self, source: &str, offset: usize) -> SourcePosition {
        let line = self.starts.partition_point(|&start| start <= offset);
        SourcePosition {
            line,
            column: source[self.starts[line - 1]..offset].chars().count() + 1,
            offset,
        }
    }

    #[must_use]
    pub fn line_start(&self, offset: usize) -> usize {
        self.starts[self.starts.partition_point(|&start| start <= offset) - 1]
    }
}

#[derive(Debug, Default)]
pub struct ParseInputs {
    pub defines: Defines,
    pub include_paths: Vec<PathBuf>,
}

pub struct Parsed {
    pub tree: SyntaxTree,
    pub text: String,
    pub original: String,
    pub original_path: PathBuf,
}

impl Parsed {
    #[must_use]
    pub fn origin_in_original(&self, pp_pos: usize) -> Option<usize> {
        let loc = Locate {
            offset: pp_pos,
            line: 0,
            len: 1,
        };
        let (path, orig_pos) = self.tree.get_origin(&loc)?;
        (path.as_path() == self.original_path).then_some(orig_pos)
    }
}

pub fn parse(source: &str, path: &Path) -> Result<Parsed, ParseError> {
    parse_with(source, path, &ParseInputs::default())
}

pub fn parse_with(source: &str, path: &Path, inputs: &ParseInputs) -> Result<Parsed, ParseError> {
    let (pp, defines, undefined_macros) =
        match preprocess(source, path, &inputs.defines, &inputs.include_paths, false) {
            Ok((pp, defines)) => (pp, defines, Vec::new()),
            Err(sv_parser::Error::DefineNotFound(_)) => {
                let stand = opaque_macro::stand_ins(source, path, inputs)
                    .map_err(|e| ParseError::new(e, source, path, Vec::new()))?;
                let (pp, defines) =
                    preprocess(source, path, &stand.defines, &inputs.include_paths, false)
                        .map_err(|e| {
                            ParseError::new(e, source, path, stand.undefined_macros.clone())
                        })?;
                (pp, defines, stand.undefined_macros)
            }
            Err(e) => return Err(ParseError::new(e, source, path, Vec::new())),
        };
    let text = pp.text().to_owned();
    let (tree, _) = parse_sv_pp(pp, defines, false)
        .map_err(|e| ParseError::new(e, source, path, undefined_macros))?;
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

#[derive(Debug, Clone, Copy)]
pub struct Token<'a> {
    pub offset: usize,
    pub len: usize,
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
    let mut out: Vec<Token<'_>> = Vec::new();
    let mut sorted = true;
    let mut prev_offset = 0usize;
    for node in tree {
        let RefNode::Locate(loc) = node else {
            continue;
        };
        let Some(text) = tree.get_str(loc) else {
            continue;
        };
        let trimmed = text.trim_start();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") {
            continue;
        }
        if loc.offset < prev_offset {
            sorted = false;
        }
        prev_offset = loc.offset;
        out.push(Token {
            offset: loc.offset,
            len: text.len(),
            text,
        });
    }
    if !sorted {
        out.sort_by_key(|t| t.offset);
    }
    out.dedup_by_key(|t| (t.offset, t.len));
    out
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

pub fn assert_roundtrip(text: &str, tree: &SyntaxTree) -> Result<(), RoundTripError> {
    assert_roundtrip_tokens(text, &tokens(tree))
}

pub fn assert_roundtrip_tokens(text: &str, toks: &[Token<'_>]) -> Result<(), RoundTripError> {
    let mut cursor = 0usize;
    for t in toks {
        if t.offset < cursor {
            continue;
        }
        let Some(actual) = text.get(t.offset..t.end()) else {
            return Err(RoundTripError::LengthMismatch {
                reconstructed: t.end(),
                original: text.len(),
            });
        };
        if actual != t.text {
            return Err(RoundTripError::TokenMismatch {
                offset: t.offset,
                token: t.text.to_owned(),
                actual: actual.to_owned(),
            });
        }
        cursor = t.end();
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
