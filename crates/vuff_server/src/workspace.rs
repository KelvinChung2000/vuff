//! The open documents and what `vuff` says about each of them.
//!
//! The config is read again for every request, so an edit of `vuff.toml`
//! takes effect without a restart.

use std::collections::HashMap;
use std::path::PathBuf;

use tower_lsp::lsp_types::{
    CodeAction, CodeActionKind, Diagnostic, DiagnosticSeverity, NumberOrString, Range, TextEdit,
    Url, WorkspaceEdit,
};
use vuff_config::{ConfigSource, ResolvedConfig};
use vuff_linter::{Applicability, Edit, Finding, LintError, LintSettings, Overrides, Severity};
use vuff_sv_formatter::format_source;

use crate::text::{line_edits, Document};

pub const FIX_ALL: CodeActionKind = CodeActionKind::new("source.fixAll.vuff");

/// One version of an open file.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub uri: Url,
    pub path: PathBuf,
    pub version: i32,
    pub text: String,
}

impl Snapshot {
    /// A document without a file, such as an unsaved one, gets the config of
    /// the current directory.
    pub fn new(uri: Url, version: i32, text: String) -> Self {
        let path = uri
            .to_file_path()
            .unwrap_or_else(|()| PathBuf::from("untitled.sv"));
        Self {
            uri,
            path,
            version,
            text,
        }
    }

    fn config(&self) -> Result<ResolvedConfig, vuff_config::ConfigError> {
        let env = std::env::var_os("VUFF_CONFIG");
        vuff_config::load_config(None, env.as_deref(), &self.path)
    }

    /// Findings, or the reason why this file cannot be linted.
    pub fn lint(&self) -> Result<Vec<Finding>, LintError> {
        let config = self.config().map_err(vuff_linter::LintConfigError::from)?;
        let is_excluded = config.exclude.excludes(&self.path_from_config(&config));
        let settings = LintSettings::resolve(config, &Overrides::default())?;
        if !settings.enabled || is_excluded {
            return Ok(Vec::new());
        }
        vuff_linter::lint(&self.text, &self.path, &settings)
    }

    /// Edits for the whole file, or for the lines of `within` only.
    pub fn format(&self, within: Option<Range>) -> Result<Vec<TextEdit>, String> {
        let config = self.config().map_err(|error| error.to_string())?;
        if config.exclude.excludes(&self.path_from_config(&config)) {
            return Ok(Vec::new());
        }
        let mut options = config.options;
        options.wrap_default_nettype &= within.is_none();
        let formatted = format_source(&self.text, &options).map_err(|error| error.to_string())?;
        let document = Document::new(&self.text);
        let edits = line_edits(&self.text, &formatted);
        Ok(edits
            .iter()
            .map(|edit| document.text_edit(edit))
            .filter(|edit| within.map_or(true, |within| touches_lines(edit.range, within)))
            .collect())
    }

    /// `[option].exclude` sees paths as the command line gives them, which is
    /// from the directory of the config file. A file outside that directory
    /// keeps its whole path.
    fn path_from_config(&self, config: &ResolvedConfig) -> PathBuf {
        let inside = match &config.source {
            ConfigSource::File(file) => file.canonicalize().ok().zip(self.canonical_path()),
            ConfigSource::Defaults => None,
        };
        inside
            .and_then(|(file, path)| Some(path.strip_prefix(file.parent()?).ok()?.to_path_buf()))
            .unwrap_or_else(|| self.path.clone())
    }

    /// A new document has a directory on disk before it has a file.
    fn canonical_path(&self) -> Option<PathBuf> {
        let directory = self.path.parent()?.canonicalize().ok()?;
        Some(directory.join(self.path.file_name()?))
    }

    pub fn diagnostics(&self, findings: &[Finding]) -> Vec<Diagnostic> {
        let document = Document::new(&self.text);
        findings
            .iter()
            .map(|finding| diagnostic(&document, finding))
            .collect()
    }

    /// The fixes and waivers of the findings on the lines of `range`.
    pub fn code_actions(&self, findings: &[Finding], range: Range) -> Vec<CodeAction> {
        let document = Document::new(&self.text);
        let mut actions = Vec::new();
        for finding in findings {
            let diagnostic = diagnostic(&document, finding);
            if !touches_lines(diagnostic.range, range) {
                continue;
            }
            if let Some(fix) = &finding.fix {
                let is_safe = fix.applicability == Applicability::Safe;
                let caution = if is_safe { "" } else { " (changes behaviour)" };
                actions.push(CodeAction {
                    title: format!("{}{caution}", fix.title),
                    is_preferred: Some(is_safe),
                    ..self.quick_fix(&document, &fix.edits, &diagnostic)
                });
            }
            if let Some(anchor) = finding.waiver_anchor {
                actions.push(CodeAction {
                    title: format!("Waive `{}` for this line", finding.rule),
                    ..self.quick_fix(
                        &document,
                        &waiver(&self.text, &document, &finding.rule, anchor),
                        &diagnostic,
                    )
                });
            }
        }
        let safe: Vec<Edit> = vuff_linter::safe_edits(findings)
            .into_iter()
            .cloned()
            .collect();
        if !safe.is_empty() {
            actions.push(CodeAction {
                title: "Apply every safe fix of vuff".to_owned(),
                kind: Some(FIX_ALL),
                edit: Some(self.workspace_edit(&document, &safe)),
                ..CodeAction::default()
            });
        }
        actions
    }

    fn quick_fix(
        &self,
        document: &Document<'_>,
        edits: &[Edit],
        diagnostic: &Diagnostic,
    ) -> CodeAction {
        CodeAction {
            kind: Some(CodeActionKind::QUICKFIX),
            diagnostics: Some(vec![diagnostic.clone()]),
            edit: Some(self.workspace_edit(document, edits)),
            ..CodeAction::default()
        }
    }

    fn workspace_edit(&self, document: &Document<'_>, edits: &[Edit]) -> WorkspaceEdit {
        let edits = edits.iter().map(|edit| document.text_edit(edit)).collect();
        WorkspaceEdit::new(HashMap::from([(self.uri.clone(), edits)]))
    }
}

/// Two comment lines around the line of `anchor`, at its indent.
fn waiver(text: &str, document: &Document<'_>, rule: &str, anchor: usize) -> Vec<Edit> {
    let line = document.line_around(anchor);
    let content = &text[line.clone()];
    let indent = &content[..content.len() - content.trim_start().len()];
    let newline = if content.ends_with('\n') { "" } else { "\n" };
    [
        (line.start, format!("{indent}/* svlint off {rule} */\n")),
        (
            line.end,
            format!("{newline}{indent}/* svlint on {rule} */\n"),
        ),
    ]
    .map(|(offset, replacement)| Edit {
        range: offset..offset,
        replacement,
    })
    .to_vec()
}

fn touches_lines(edit: Range, lines: Range) -> bool {
    let is_whole_lines = edit.end.character == 0 && edit.end.line > edit.start.line;
    let last = edit.end.line - u32::from(is_whole_lines);
    edit.start.line <= lines.end.line && last >= lines.start.line
}

fn diagnostic(document: &Document<'_>, finding: &Finding) -> Diagnostic {
    Diagnostic {
        range: document.range(finding.range.clone()),
        severity: Some(match finding.severity {
            Severity::Error => DiagnosticSeverity::ERROR,
            Severity::Warning => DiagnosticSeverity::WARNING,
        }),
        code: Some(NumberOrString::String(finding.rule.clone())),
        source: Some("vuff".to_owned()),
        message: finding.message.clone(),
        ..Diagnostic::default()
    }
}

/// A problem that has no place in the text, such as a missing include file.
pub fn whole_file_error(message: &str) -> Diagnostic {
    Diagnostic {
        severity: Some(DiagnosticSeverity::ERROR),
        source: Some("vuff".to_owned()),
        message: message.to_owned(),
        ..Diagnostic::default()
    }
}
