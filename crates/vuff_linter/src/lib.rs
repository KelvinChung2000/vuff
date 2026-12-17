//! The `vuff` linter: `svlint` rules run over one file at a time.

mod fixes;
mod settings;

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
use vuff_sv_ast::{ParseError, SyntaxError};

pub const SYNTAX_ERROR: &str = "syntax_error";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule: String,
    pub severity: Severity,
    pub message: String,
    pub reason: Option<String>,
    pub range: Range<usize>,
    pub fix: Option<Fix>,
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

pub fn lint(src: &str, path: &Path, settings: &LintSettings) -> Result<Vec<Finding>, LintError> {
    let mut linter = settings.linter()?;
    let mut findings = text_findings(&mut linter, src, path);
    match vuff_sv_ast::parse_with(src, path, &settings.parse_inputs(path)) {
        Ok(parsed) => findings.extend(syntax_findings(&mut linter, src, path, &parsed.tree)),
        Err(ParseError::Syntax(error)) => findings.push(syntax_error(src, &error)),
        Err(error) => {
            return Err(match error.missing_include() {
                Some(p) => LintError::MissingInclude(p.to_path_buf()),
                None => LintError::Parse(error),
            })
        }
    }
    let mut seen = HashSet::new();
    findings.retain(|f| seen.insert((f.rule.clone(), f.range.clone())));
    findings.sort_by_key(|f| f.range.start);
    Ok(findings)
}

fn text_findings(linter: &mut Linter, src: &str, path: &Path) -> Vec<Finding> {
    linter.textrules_check(TextRuleEvent::StartOfFile, path, &0);
    let mut findings = Vec::new();
    let mut begin = 0;
    for line in src.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        for failure in linter.textrules_check(TextRuleEvent::Line(text), path, &begin) {
            findings.push(finding(failure, None, None));
        }
        begin += line.len();
    }
    findings
}

fn syntax_findings(linter: &mut Linter, src: &str, path: &Path, tree: &SyntaxTree) -> Vec<Finding> {
    let mut continuation_starts: Option<HashSet<usize>> = None;
    let origins = Origins::new(src, path, tree);
    let mut precedence = ConfusingPrecedence::default();
    let mut findings = Vec::new();
    for event in tree.into_iter().event() {
        for failure in linter.syntaxrules_check(tree, &event) {
            if failure.path != path {
                continue;
            }
            if failure.name == "style_indent" {
                let starts = continuation_starts
                    .get_or_insert_with(|| ternary_continuation_line_starts(src, path, tree));
                if is_ternary_continuation_indent(src, starts, failure.beg) {
                    continue;
                }
            }
            let (NodeEvent::Enter(node) | NodeEvent::Leave(node)) = &event;
            let fix = match (failure.name.as_str(), node) {
                ("explicit_brackets_for_confusing_precedence", RefNode::ExpressionBinary(bin)) => {
                    match precedence.check(bin, &origins) {
                        Precedence::Clear => continue,
                        Precedence::Confusing(fix) => fix,
                    }
                }
                ("function_with_automatic", RefNode::FunctionDeclaration(f))
                    if is_out_of_class_method(f) =>
                {
                    continue;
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
        Some(pos) => {
            let rest = &src[pos.offset..];
            (
                pos.offset..pos.offset + rest.find('\n').unwrap_or(rest.len()),
                "syntax error".to_owned(),
            )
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

#[derive(Debug)]
pub struct Fixed {
    pub text: String,
    pub remaining: Vec<Finding>,
}

pub fn lint_and_fix(src: &str, path: &Path, settings: &LintSettings) -> Result<Fixed, LintError> {
    let mut text = src.to_owned();
    for pass in 0..10 {
        let remaining = lint(&text, path, settings)?;
        if pass > 0 && remaining.iter().any(|f| f.rule == SYNTAX_ERROR) {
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

#[must_use]
pub fn safe_edits(findings: &[Finding]) -> Vec<&Edit> {
    let mut fixes: Vec<&Fix> = findings
        .iter()
        .filter_map(|f| f.fix.as_ref())
        .filter(|fix| fix.applicability == Applicability::Safe)
        .collect();
    fixes.sort_by_key(|fix| fix.edits.iter().map(|e| e.range.start).min());
    let mut edits: Vec<&Edit> = Vec::new();
    for fix in fixes {
        let free_from = edits.last().map_or(0, |e| e.range.end);
        if fix.edits.iter().all(|e| e.range.start >= free_from) {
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

fn ternary_continuation_line_starts(src: &str, path: &Path, tree: &SyntaxTree) -> HashSet<usize> {
    let mut chains: Vec<(Vec<usize>, bool)> = Vec::new();
    let mut depth = 0u32;
    let mut root: Option<usize> = None;
    for ev in tree.into_iter().event() {
        match ev {
            NodeEvent::Enter(RefNode::ConditionalExpression(ce)) => {
                depth += 1;
                let Some((_, colon)) = tree
                    .get_origin(&ce.nodes.4.nodes.0)
                    .filter(|(o, _)| o.as_path() == path)
                else {
                    continue;
                };
                let has_nl = src
                    .get(colon + 1..)
                    .unwrap_or("")
                    .chars()
                    .take_while(|c| c.is_whitespace())
                    .any(|c| c == '\n');
                let idx = *root.get_or_insert_with(|| {
                    chains.push((Vec::new(), false));
                    chains.len() - 1
                });
                chains[idx].0.push(colon);
                chains[idx].1 |= has_nl;
            }
            NodeEvent::Leave(RefNode::ConditionalExpression(_)) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    root = None;
                }
            }
            _ => {}
        }
    }
    chains
        .into_iter()
        .filter(|(_, ml)| *ml)
        .flat_map(|(colons, _)| colons)
        .filter_map(|c| src.get(c..)?.find('\n').map(|nl| c + nl + 1))
        .collect()
}

fn is_ternary_continuation_indent(src: &str, starts: &HashSet<usize>, pos: usize) -> bool {
    let bytes = src.as_bytes();
    let mut p = pos.min(bytes.len());
    while p < bytes.len() && matches!(bytes[p], b'\n' | b'\r') {
        p += 1;
    }
    starts.contains(&p)
}

#[cfg(test)]
mod tests;
