//! Open document snapshots, linting, formatting, and LSP code actions.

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

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub uri: Url,
    pub path: PathBuf,
    pub version: i32,
    pub text: String,
}

impl Snapshot {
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
        vuff_config::load_config(None, std::env::var_os("VUFF_CONFIG").as_deref(), &self.path)
    }

    pub fn lint(&self) -> Result<Vec<Finding>, LintError> {
        let config = self.config().map_err(vuff_linter::LintConfigError::from)?;
        let excluded = config.exclude.excludes(&self.path_from_config(&config));
        let settings = LintSettings::resolve(config, &Overrides::default())?;
        if !settings.enabled || excluded {
            return Ok(Vec::new());
        }
        vuff_linter::lint(&self.text, &self.path, &settings)
    }

    pub fn format(&self, within: Option<Range>) -> Result<Vec<TextEdit>, String> {
        let config = self.config().map_err(|e| e.to_string())?;
        if config.exclude.excludes(&self.path_from_config(&config)) {
            return Ok(Vec::new());
        }
        let mut opts = config.options;
        opts.wrap_default_nettype &= within.is_none();
        let formatted = format_source(&self.text, &opts).map_err(|e| e.to_string())?;
        let doc = Document::new(&self.text);
        Ok(line_edits(&self.text, &formatted)
            .iter()
            .map(|e| doc.text_edit(e))
            .filter(|e| within.map_or(true, |w| touches_lines(e.range, w)))
            .collect())
    }

    fn path_from_config(&self, config: &ResolvedConfig) -> PathBuf {
        let canon_self = || {
            Some(
                self.path
                    .parent()?
                    .canonicalize()
                    .ok()?
                    .join(self.path.file_name()?),
            )
        };
        match &config.source {
            ConfigSource::File(file) => file
                .canonicalize()
                .ok()
                .zip(canon_self())
                .and_then(|(f, p)| Some(p.strip_prefix(f.parent()?).ok()?.to_path_buf()))
                .unwrap_or_else(|| self.path.clone()),
            ConfigSource::Defaults => self.path.clone(),
        }
    }

    pub fn diagnostics(&self, findings: &[Finding]) -> Vec<Diagnostic> {
        let doc = Document::new(&self.text);
        findings.iter().map(|f| diagnostic(&doc, f)).collect()
    }

    pub fn code_actions(&self, findings: &[Finding], range: Range) -> Vec<CodeAction> {
        let doc = Document::new(&self.text);
        let mut actions = Vec::new();
        for finding in findings {
            let diag = diagnostic(&doc, finding);
            if !touches_lines(diag.range, range) {
                continue;
            }
            if let Some(fix) = &finding.fix {
                let is_safe = fix.applicability == Applicability::Safe;
                let suffix = if is_safe { "" } else { " (changes behaviour)" };
                actions.push(CodeAction {
                    title: format!("{}{suffix}", fix.title),
                    is_preferred: Some(is_safe),
                    ..self.quick_fix(&doc, &fix.edits, &diag)
                });
            }
            if let Some(anchor) = finding.waiver_anchor {
                actions.push(CodeAction {
                    title: format!("Waive `{}` for this line", finding.rule),
                    ..self.quick_fix(
                        &doc,
                        &waiver(&self.text, &doc, &finding.rule, anchor),
                        &diag,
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
                edit: Some(self.workspace_edit(&doc, &safe)),
                ..CodeAction::default()
            });
        }
        actions
    }

    fn quick_fix(&self, doc: &Document<'_>, edits: &[Edit], diag: &Diagnostic) -> CodeAction {
        CodeAction {
            kind: Some(CodeActionKind::QUICKFIX),
            diagnostics: Some(vec![diag.clone()]),
            edit: Some(self.workspace_edit(doc, edits)),
            ..CodeAction::default()
        }
    }

    fn workspace_edit(&self, doc: &Document<'_>, edits: &[Edit]) -> WorkspaceEdit {
        let edits = edits.iter().map(|e| doc.text_edit(e)).collect();
        WorkspaceEdit::new(HashMap::from([(self.uri.clone(), edits)]))
    }
}

fn waiver(text: &str, doc: &Document<'_>, rule: &str, anchor: usize) -> Vec<Edit> {
    let line = doc.line_around(anchor);
    let content = &text[line.clone()];
    let indent = &content[..content.len() - content.trim_start().len()];
    let nl = if content.ends_with('\n') { "" } else { "\n" };
    vec![
        Edit {
            range: line.start..line.start,
            replacement: format!("{indent}/* svlint off {rule} */\n"),
        },
        Edit {
            range: line.end..line.end,
            replacement: format!("{nl}{indent}/* svlint on {rule} */\n"),
        },
    ]
}

fn touches_lines(edit: Range, lines: Range) -> bool {
    let whole = edit.end.character == 0 && edit.end.line > edit.start.line;
    edit.start.line <= lines.end.line && edit.end.line - u32::from(whole) >= lines.start.line
}

fn diagnostic(doc: &Document<'_>, f: &Finding) -> Diagnostic {
    Diagnostic {
        range: doc.range(f.range.clone()),
        severity: Some(match f.severity {
            Severity::Error => DiagnosticSeverity::ERROR,
            Severity::Warning => DiagnosticSeverity::WARNING,
        }),
        code: Some(NumberOrString::String(f.rule.clone())),
        source: Some("vuff".to_owned()),
        message: f.message.clone(),
        ..Diagnostic::default()
    }
}

pub fn whole_file_error(message: &str) -> Diagnostic {
    Diagnostic {
        severity: Some(DiagnosticSeverity::ERROR),
        source: Some("vuff".to_owned()),
        message: message.to_owned(),
        ..Diagnostic::default()
    }
}
