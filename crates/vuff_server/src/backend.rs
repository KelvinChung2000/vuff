//! The LSP requests that `vuff server` answers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use log::debug;
use tower_lsp::jsonrpc::{Error, Result};
use tower_lsp::lsp_types::{
    CodeActionKind, CodeActionOptions, CodeActionOrCommand, CodeActionParams,
    CodeActionProviderCapability, CodeActionResponse, Diagnostic, DidChangeTextDocumentParams,
    DidChangeWatchedFilesParams, DidChangeWatchedFilesRegistrationOptions,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DidSaveTextDocumentParams,
    DocumentFormattingParams, DocumentRangeFormattingParams, FileSystemWatcher, GlobPattern,
    InitializeParams, InitializeResult, InitializedParams, MessageType, OneOf, Range, Registration,
    ServerCapabilities, ServerInfo, TextDocumentSyncCapability, TextDocumentSyncKind, TextEdit,
    Url, WorkspaceFoldersServerCapabilities, WorkspaceServerCapabilities,
};
use tower_lsp::{async_trait, Client, LanguageServer};
use vuff_linter::{Finding, LintError};

use crate::workspace::{whole_file_error, Snapshot, FIX_ALL};

#[derive(Debug, Clone)]
struct OpenDocument {
    snapshot: Arc<Snapshot>,
    /// The findings of this version, once a lint run has finished.
    findings: Option<Vec<Finding>>,
}

#[derive(Default)]
struct State {
    documents: HashMap<Url, OpenDocument>,
    watches_files: bool,
    /// The last reason why linting was impossible, so it is shown once.
    last_failure: Option<String>,
}

pub struct Backend {
    client: Client,
    state: Mutex<State>,
    /// Held while a file is linted. Versions that arrive meanwhile wait here
    /// and all but the newest are dropped.
    lint_turn: tokio::sync::Mutex<()>,
}

impl Backend {
    pub fn new(client: Client) -> Self {
        Backend {
            client,
            state: Mutex::default(),
            lint_turn: tokio::sync::Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn document(&self, uri: &Url) -> Result<OpenDocument> {
        let document = self.state().documents.get(uri).cloned();
        document.ok_or_else(|| Error::invalid_params(format!("{uri} is not open")))
    }

    fn store(&self, snapshot: Snapshot) -> Arc<Snapshot> {
        let snapshot = Arc::new(snapshot);
        let document = OpenDocument {
            snapshot: Arc::clone(&snapshot),
            findings: None,
        };
        let uri = snapshot.uri.clone();
        self.state().documents.insert(uri, document);
        snapshot
    }

    fn is_current(&self, snapshot: &Arc<Snapshot>) -> bool {
        let state = self.state();
        let document = state.documents.get(&snapshot.uri);
        document.is_some_and(|document| Arc::ptr_eq(&document.snapshot, snapshot))
    }

    async fn lint(&self, snapshot: Arc<Snapshot>) {
        let _turn = self.lint_turn.lock().await;
        if !self.is_current(&snapshot) {
            return;
        }
        let worker = Arc::clone(&snapshot);
        let (findings, diagnostics, failure) = match in_worker(move || worker.lint()).await {
            Ok(Ok(findings)) => {
                let diagnostics = snapshot.diagnostics(&findings);
                (findings, diagnostics, None)
            }
            Ok(Err(error @ (LintError::Parse(_) | LintError::MissingInclude(_)))) => {
                (Vec::new(), vec![whole_file_error(&error.to_string())], None)
            }
            Ok(Err(error)) => {
                let message = format!("{}: {error}", snapshot.path.display());
                (Vec::new(), Vec::new(), Some(message))
            }
            Err(error) => (Vec::new(), Vec::new(), Some(error.message.into_owned())),
        };
        if !self.is_current(&snapshot) {
            return;
        }
        let is_news = {
            let mut state = self.state();
            if let Some(document) = state.documents.get_mut(&snapshot.uri) {
                document.findings = Some(findings);
            }
            let is_news = state.last_failure != failure;
            state.last_failure.clone_from(&failure);
            is_news
        };
        self.publish(&snapshot, diagnostics).await;
        if let Some(message) = failure.filter(|_| is_news) {
            self.client.show_message(MessageType::ERROR, message).await;
        }
    }

    async fn publish(&self, snapshot: &Snapshot, diagnostics: Vec<Diagnostic>) {
        let uri = snapshot.uri.clone();
        self.client
            .publish_diagnostics(uri, diagnostics, Some(snapshot.version))
            .await;
    }

    async fn lint_every_document(&self) {
        let snapshots: Vec<Arc<Snapshot>> = {
            let state = self.state();
            let documents = state.documents.values();
            documents
                .map(|document| Arc::clone(&document.snapshot))
                .collect()
        };
        for snapshot in snapshots {
            self.lint(snapshot).await;
        }
    }

    async fn format(&self, uri: &Url, within: Option<Range>) -> Result<Option<Vec<TextEdit>>> {
        let snapshot = self.document(uri)?.snapshot;
        let edits = in_worker(move || snapshot.format(within)).await?;
        edits.map(Some).map_err(request_failed)
    }
}

/// Parsing blocks for seconds on a large file, so it runs beside the reader.
async fn in_worker<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| request_failed(error.to_string()))
}

fn request_failed(message: String) -> Error {
    const REQUEST_FAILED: i64 = -32803;

    let mut error = Error::new(REQUEST_FAILED.into());
    error.message = message.into();
    error
}

#[async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        debug!("capabilities: {:?}", params.capabilities);
        self.state().watches_files = params
            .capabilities
            .workspace
            .and_then(|workspace| workspace.did_change_watched_files)
            .and_then(|watched| watched.dynamic_registration)
            .unwrap_or(false);
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                document_formatting_provider: Some(OneOf::Left(true)),
                document_range_formatting_provider: Some(OneOf::Left(true)),
                code_action_provider: Some(CodeActionProviderCapability::Options(
                    CodeActionOptions {
                        code_action_kinds: Some(vec![CodeActionKind::QUICKFIX, FIX_ALL]),
                        ..CodeActionOptions::default()
                    },
                )),
                workspace: Some(WorkspaceServerCapabilities {
                    workspace_folders: Some(WorkspaceFoldersServerCapabilities {
                        supported: Some(true),
                        change_notifications: None,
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
        if !self.state().watches_files {
            return;
        }
        let options = DidChangeWatchedFilesRegistrationOptions {
            watchers: vec![FileSystemWatcher {
                glob_pattern: GlobPattern::String(format!("**/{}", vuff_config::CONFIG_FILE_NAME)),
                kind: None,
            }],
        };
        let registration = Registration {
            id: "vuff-config".to_owned(),
            method: "workspace/didChangeWatchedFiles".to_owned(),
            register_options: serde_json::to_value(options).ok(),
        };
        if let Err(error) = self.client.register_capability(vec![registration]).await {
            let message = format!("cannot watch {}: {error}", vuff_config::CONFIG_FILE_NAME);
            self.client.show_message(MessageType::ERROR, message).await;
        }
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let document = params.text_document;
        let snapshot = self.store(Snapshot::new(document.uri, document.version, document.text));
        self.lint(snapshot).await;
    }

    async fn did_change(&self, mut params: DidChangeTextDocumentParams) {
        let Some(change) = params.content_changes.pop() else {
            return;
        };
        let document = params.text_document;
        let snapshot = self.store(Snapshot::new(document.uri, document.version, change.text));
        self.lint(snapshot).await;
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        if let Ok(document) = self.document(&params.text_document.uri) {
            self.lint(document.snapshot).await;
        }
    }

    async fn did_change_watched_files(&self, _: DidChangeWatchedFilesParams) {
        self.lint_every_document().await;
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        self.state().documents.remove(&uri);
        self.client.publish_diagnostics(uri, Vec::new(), None).await;
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        self.format(&params.text_document.uri, None).await
    }

    async fn range_formatting(
        &self,
        params: DocumentRangeFormattingParams,
    ) -> Result<Option<Vec<TextEdit>>> {
        self.format(&params.text_document.uri, Some(params.range))
            .await
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        let document = self.document(&params.text_document.uri)?;
        let Some(findings) = document.findings else {
            return Ok(None);
        };
        let is_wanted = |kind: Option<&CodeActionKind>| {
            params.context.only.as_ref().map_or(true, |only| {
                kind.is_some_and(|kind| only.iter().any(|wanted| includes(wanted, kind)))
            })
        };
        let actions = document.snapshot.code_actions(&findings, params.range);
        Ok(Some(
            actions
                .into_iter()
                .filter(|action| is_wanted(action.kind.as_ref()))
                .map(CodeActionOrCommand::CodeAction)
                .collect(),
        ))
    }
}

/// Code action kinds are a tree: `source.fixAll` includes
/// `source.fixAll.vuff`.
fn includes(wanted: &CodeActionKind, kind: &CodeActionKind) -> bool {
    let rest = kind.as_str().strip_prefix(wanted.as_str());
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.') || wanted.as_str().is_empty())
}
