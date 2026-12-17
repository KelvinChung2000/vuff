//! The `vuff` linter: `svlint` rules run over one file at a time.
//!
//! [`LintSettings`] is built from `vuff.toml` and shared by the command line
//! and the language server, so both report the same findings.

mod fixes;
mod settings;
mod ternary;

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

pub use fixes::{Applicability, Edit, Fix};
pub use settings::{LintConfigError, LintSettings, Overrides, DEFAULT_RULES};

use fixes::{fix_for, ConfusingPrecedence, Origins, Precedence};
use sv_parser::{
    unwrap_node, FunctionDeclaration, InterfaceIdentifierOrClassScope, NodeEvent, RefNode,
    SyntaxTree,
};
use svlint::linter::{LintFailed, Linter, TextRuleEvent};
use ternary::{is_ternary_continuation_indent, ternary_continuation_line_starts};
use vuff_sv_ast::{ParseError, SyntaxError};

/// The rule name under which a syntax error is reported.
pub const SYNTAX_ERROR: &str = "syntax_error";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// An `svlint` rule name, or [`SYNTAX_ERROR`].
    pub rule: String,
    pub severity: Severity,
    pub message: String,
    pub reason: Option<String>,
    /// Byte range in the linted text.
    pub range: Range<usize>,
    pub fix: Option<Fix>,
    /// Where `/* svlint off rule */` must come before to waive this finding.
    /// `None` for the findings that a comment cannot waive.
    pub waiver_anchor: Option<usize>,
}

#[derive(Debug, thiserror::Error)]
pub enum LintError {
    #[error(transparent)]
    Config(#[from] LintConfigError),
    #[error(
        "cannot find the include file `{}`. Add its directory with `-I` or \
         with `include_paths` under [verilog]", .0.display()
    )]
    MissingInclude(PathBuf),
    #[error(transparent)]
    Parse(ParseError),
    #[error("the fixes do not settle or break the syntax. The file is unchanged")]
    Fix,
}

/// Lint `src`, the text of `path`. Findings are in source order. A syntax
/// error is a finding; a file that cannot be preprocessed is an error.
pub fn lint(src: &str, path: &Path, settings: &LintSettings) -> Result<Vec<Finding>, LintError> {
    let mut linter = settings.linter()?;
    let mut findings = text_findings(&mut linter, src, path);
    match vuff_sv_ast::parse_with(src, path, &settings.parse_inputs(path)) {
        Ok(parsed) => findings.extend(syntax_findings(&mut linter, src, path, &parsed.tree)),
        Err(ParseError::Syntax(error)) => findings.push(syntax_error(src, &error)),
        Err(error) => {
            return Err(match error.missing_include() {
                Some(path) => LintError::MissingInclude(path.to_path_buf()),
                None => LintError::Parse(error),
            })
        }
    }
    let mut seen = HashSet::new();
    findings.retain(|finding| seen.insert((finding.rule.clone(), finding.range.clone())));
    findings.sort_by_key(|finding| finding.range.start);
    Ok(findings)
}

fn text_findings(linter: &mut Linter, src: &str, path: &Path) -> Vec<Finding> {
    linter.textrules_check(TextRuleEvent::StartOfFile, path, &0);
    let mut findings = Vec::new();
    let mut begin = 0;
    for line in src.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        let failures = linter.textrules_check(TextRuleEvent::Line(text), path, &begin);
        findings.extend(
            failures
                .into_iter()
                .map(|failure| finding(failure, None, None)),
        );
        begin += line.len();
    }
    findings
}

fn syntax_findings(linter: &mut Linter, src: &str, path: &Path, tree: &SyntaxTree) -> Vec<Finding> {
    let continuation_starts = ternary_continuation_line_starts(src, path, tree);
    let origins = Origins { src, path, tree };
    let mut precedence = ConfusingPrecedence::default();
    let mut findings = Vec::new();
    for event in tree.into_iter().event() {
        for failure in linter.syntaxrules_check(tree, &event) {
            let (NodeEvent::Enter(node) | NodeEvent::Leave(node)) = &event;
            if failure.path != path
                || (failure.name == "style_indent"
                    && is_ternary_continuation_indent(src, &continuation_starts, failure.beg))
            {
                continue;
            }
            let fix = match (failure.name.as_str(), node) {
                (
                    "explicit_brackets_for_confusing_precedence",
                    RefNode::ExpressionBinary(binary),
                ) => match precedence.check(binary, &origins) {
                    Precedence::Clear => continue,
                    Precedence::Confusing(fix) => fix,
                },
                ("function_with_automatic", RefNode::FunctionDeclaration(function))
                    if is_out_of_class_method(function) =>
                {
                    continue
                }
                (rule, node) => fix_for(rule, node, &origins),
            };
            let anchor = match &event {
                NodeEvent::Enter(node) => origins.node_start(node.clone()),
                NodeEvent::Leave(_) => None,
            };
            findings.push(finding(failure, fix, anchor));
        }
    }
    findings
}

/// A class method is automatic wherever its body is written, so
/// `function void cls::run();` needs no keyword.
fn is_out_of_class_method(function: &FunctionDeclaration) -> bool {
    matches!(
        unwrap_node!(function, InterfaceIdentifierOrClassScope),
        Some(RefNode::InterfaceIdentifierOrClassScope(
            InterfaceIdentifierOrClassScope::ClassScope(_)
        ))
    )
}

fn finding(failure: LintFailed, fix: Option<Fix>, waiver_anchor: Option<usize>) -> Finding {
    Finding {
        rule: failure.name,
        severity: Severity::Warning,
        message: failure.hint,
        reason: Some(failure.reason),
        range: failure.beg..failure.beg + failure.len,
        fix,
        waiver_anchor,
    }
}

fn syntax_error(src: &str, error: &SyntaxError) -> Finding {
    let (range, message) = match error.position {
        Some(position) => {
            let rest = &src[position.offset..];
            let end = position.offset + rest.find('\n').unwrap_or(rest.len());
            (position.offset..end, "syntax error".to_owned())
        }
        None => (0..0, error.to_string()),
    };
    Finding {
        rule: SYNTAX_ERROR.to_owned(),
        severity: Severity::Error,
        message,
        reason: None,
        range,
        fix: None,
        waiver_anchor: None,
    }
}

/// The text of a file after its safe fixes and the findings that remain.
#[derive(Debug)]
pub struct Fixed {
    pub text: String,
    pub remaining: Vec<Finding>,
}

/// Lint `src` and apply safe fixes until none is left.
pub fn lint_and_fix(src: &str, path: &Path, settings: &LintSettings) -> Result<Fixed, LintError> {
    const MAX_PASSES: usize = 10;

    let mut text = src.to_owned();
    for pass in 0..MAX_PASSES {
        let remaining = lint(&text, path, settings)?;
        let has_syntax_error = remaining.iter().any(|finding| finding.rule == SYNTAX_ERROR);
        if has_syntax_error && pass > 0 {
            break;
        }
        let edits = safe_edits(&remaining);
        if edits.is_empty() {
            return Ok(Fixed { text, remaining });
        }
        text = apply(&text, &edits);
    }
    Err(LintError::Fix)
}

/// The edits of the safe fixes of `findings`, in source order. A fix that
/// overlaps an earlier one is left for the next pass.
#[must_use]
pub fn safe_edits(findings: &[Finding]) -> Vec<&Edit> {
    let mut fixes: Vec<&Fix> = findings
        .iter()
        .filter_map(|finding| finding.fix.as_ref())
        .filter(|fix| fix.applicability == Applicability::Safe)
        .collect();
    fixes.sort_by_key(|fix| fix.edits.iter().map(|edit| edit.range.start).min());

    let mut edits: Vec<&Edit> = Vec::new();
    for fix in fixes {
        let free_from = edits.last().map_or(0, |edit| edit.range.end);
        if fix.edits.iter().all(|edit| edit.range.start >= free_from) {
            edits.extend(&fix.edits);
        }
    }
    edits
}

fn apply(src: &str, edits: &[&Edit]) -> String {
    let mut out = String::with_capacity(src.len());
    let mut copied = 0;
    for edit in edits {
        out.push_str(&src[copied..edit.range.start]);
        out.push_str(&edit.replacement);
        copied = edit.range.end;
    }
    out.push_str(&src[copied..]);
    out
}

#[cfg(test)]
mod tests;
