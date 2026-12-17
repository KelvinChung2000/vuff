#![allow(
    clippy::assigning_clones,
    clippy::default_trait_access,
    clippy::manual_let_else,
    clippy::needless_borrow,
    clippy::needless_borrows_for_generic_args,
    clippy::redundant_else,
    clippy::uninlined_format_args,
    clippy::unnecessary_debug_formatting,
    clippy::unnecessary_semicolon,
    clippy::wildcard_imports
)]

use log::debug;
use std::default::Default;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{async_trait, Client, LanguageServer};
use vuff_linter::{Finding, LintSettings, Overrides, Severity};

pub struct Backend {
    client: Client,
    settings: Arc<RwLock<Option<LintSettings>>>,
}

impl Backend {
    pub fn new(client: Client) -> Self {
        Backend {
            client,
            settings: Default::default(),
        }
    }

    fn lint(&self, s: &str, path: &Path) -> Vec<Diagnostic> {
        let settings = self.settings.read().unwrap();
        let Some(settings) = settings.as_ref().filter(|settings| settings.enabled) else {
            return Vec::new();
        };
        match vuff_linter::lint(s, path, settings) {
            Ok(findings) => findings.iter().map(|f| diagnostic(f, s)).collect(),
            Err(error) => vec![Diagnostic {
                severity: Some(DiagnosticSeverity::ERROR),
                source: Some(String::from("vuff")),
                message: error.to_string(),
                ..Diagnostic::default()
            }],
        }
    }
}

#[async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        debug!("root_uri: {:?}", params.root_uri);
        let search_start = params
            .root_uri
            .as_ref()
            .and_then(|uri| uri.to_file_path().ok())
            .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

        let env = env::var_os("VUFF_CONFIG");
        match LintSettings::load(None, env.as_deref(), &search_start, &Overrides::default()) {
            Ok(settings) => *self.settings.write().unwrap() = Some(settings),
            Err(error) => {
                let message = format!("linting is off: {error}");
                self.client.show_message(MessageType::ERROR, message).await;
            }
        }

        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                workspace: Some(WorkspaceServerCapabilities {
                    workspace_folders: Some(WorkspaceFoldersServerCapabilities {
                        supported: Some(true),
                        change_notifications: Some(OneOf::Left(true)),
                    }),
                    file_operations: None,
                }),
                ..ServerCapabilities::default()
            },
            server_info: Some(ServerInfo {
                name: String::from("vuff"),
                version: Some(String::from(env!("CARGO_PKG_VERSION"))),
            }),
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client
            .log_message(MessageType::INFO, "server initialized")
            .await;
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_change_workspace_folders(&self, _: DidChangeWorkspaceFoldersParams) {}

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        debug!("did_open");
        let path = document_path(&params.text_document.uri);
        let diag = self.lint(&params.text_document.text, &path);
        self.client
            .publish_diagnostics(
                params.text_document.uri,
                diag,
                Some(params.text_document.version),
            )
            .await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        debug!("did_change");
        let path = document_path(&params.text_document.uri);
        let diag = self.lint(&params.content_changes[0].text, &path);
        self.client
            .publish_diagnostics(
                params.text_document.uri,
                diag,
                Some(params.text_document.version),
            )
            .await;
    }
}

fn document_path(uri: &Url) -> PathBuf {
    uri.to_file_path()
        .unwrap_or_else(|()| PathBuf::from(uri.path()))
}

fn diagnostic(finding: &Finding, s: &str) -> Diagnostic {
    Diagnostic {
        range: Range::new(
            position_at(s, finding.range.start),
            position_at(s, finding.range.end),
        ),
        severity: Some(match finding.severity {
            Severity::Error => DiagnosticSeverity::ERROR,
            Severity::Warning => DiagnosticSeverity::WARNING,
        }),
        code: Some(NumberOrString::String(finding.rule.clone())),
        source: Some(String::from("vuff")),
        message: finding.message.clone(),
        ..Diagnostic::default()
    }
}

fn position_at(s: &str, offset: usize) -> Position {
    s.char_indices()
        .take_while(|&(index, _)| index < offset)
        .fold(Position::new(0, 0), |position, (_, c)| match c {
            '\n' => Position::new(position.line + 1, 0),
            _ => Position::new(position.line, position.character + c.len_utf16() as u32),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_utf16_code_units() {
        let source = "// \u{e9}\u{1f600}x\nlogic a;";
        for (marker, expected) in [
            ("\u{e9}", Position::new(0, 3)),
            ("x", Position::new(0, 6)),
            ("logic", Position::new(1, 0)),
            ("a;", Position::new(1, 6)),
        ] {
            let offset = source.find(marker).unwrap();
            assert_eq!(position_at(source, offset), expected, "marker: {marker}");
        }
    }
}
