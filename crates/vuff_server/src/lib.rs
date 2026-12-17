//! The `vuff` language server: findings, formatting and fixes over stdio.

mod text;
mod workspace;

use std::collections::HashMap;
use std::fs::File;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use log::debug;
use simplelog::{Config as LogConfig, LevelFilter, WriteLogger};
use tower_lsp::jsonrpc::{Error, Result};
use tower_lsp::lsp_types::{
    CodeActionKind, CodeActionOptions, CodeActionOrCommand, CodeActionParams,
    CodeActionProviderCapability, CodeActionResponse, DidChangeTextDocumentParams,
    DidChangeWatchedFilesParams, DidChangeWatchedFilesRegistrationOptions,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DidSaveTextDocumentParams,
    DocumentFormattingParams, DocumentRangeFormattingParams, FileSystemWatcher, GlobPattern,
    InitializeParams, InitializeResult, InitializedParams, MessageType, OneOf, Range, Registration,
    ServerCapabilities, ServerInfo, TextDocumentSyncCapability, TextDocumentSyncKind, TextEdit,
    Url, WorkspaceFoldersServerCapabilities, WorkspaceServerCapabilities,
};
use tower_lsp::{async_trait, Client, LanguageServer, LspService, Server};
use vuff_linter::{Finding, LintError};

use crate::workspace::{whole_file_error, Snapshot, FIX_ALL};

const WORKER_STACK_BYTES: usize = 64 << 20;

pub async fn serve_stdio(debug: bool) -> std::io::Result<()> {
    if debug {
        let _ = WriteLogger::init(
            LevelFilter::Debug,
            LogConfig::default(),
            File::create("vuff-server.log")?,
        );
    }
    debug!("start");
    let (service, messages) = LspService::new(Backend::new);
    Server::new(tokio::io::stdin(), tokio::io::stdout(), messages)
        .serve(service)
        .await;
    Ok(())
}

pub fn run_stdio(debug: bool) -> std::io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .thread_stack_size(WORKER_STACK_BYTES)
        .build()?
        .block_on(serve_stdio(debug))
}

#[derive(Clone)]
struct OpenDocument {
    snapshot: Arc<Snapshot>,
    findings: Option<Vec<Finding>>,
}

#[derive(Default)]
struct State {
    documents: HashMap<Url, OpenDocument>,
    watches_files: bool,
    last_failure: Option<String>,
}

struct Backend {
    client: Client,
    state: Mutex<State>,
    lint_turn: tokio::sync::Mutex<()>,
}

impl Backend {
    fn new(client: Client) -> Self {
        Self {
            client,
            state: Mutex::default(),
            lint_turn: tokio::sync::Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn document(&self, uri: &Url) -> Result<OpenDocument> {
        self.state()
            .documents
            .get(uri)
            .cloned()
            .ok_or_else(|| Error::invalid_params(format!("{uri} is not open")))
    }

    fn store(&self, snapshot: Snapshot) -> Arc<Snapshot> {
        let snapshot = Arc::new(snapshot);
        self.state().documents.insert(
            snapshot.uri.clone(),
            OpenDocument {
                snapshot: Arc::clone(&snapshot),
                findings: None,
            },
        );
        snapshot
    }

    fn is_current(&self, snapshot: &Arc<Snapshot>) -> bool {
        self.state()
            .documents
            .get(&snapshot.uri)
            .is_some_and(|doc| Arc::ptr_eq(&doc.snapshot, snapshot))
    }

    async fn lint(&self, snapshot: Arc<Snapshot>) {
        let _turn = self.lint_turn.lock().await;
        if !self.is_current(&snapshot) {
            return;
        }
        let worker = Arc::clone(&snapshot);
        let (findings, diagnostics, failure) = match in_worker(move || worker.lint()).await {
            Ok(Ok(f)) => {
                let d = snapshot.diagnostics(&f);
                (f, d, None)
            }
            Ok(Err(e @ (LintError::Parse(_) | LintError::MissingInclude(_)))) => {
                (Vec::new(), vec![whole_file_error(&e.to_string())], None)
            }
            Ok(Err(e)) => (
                Vec::new(),
                Vec::new(),
                Some(format!("{}: {e}", snapshot.path.display())),
            ),
            Err(e) => (Vec::new(), Vec::new(), Some(e.message.into_owned())),
        };
        if !self.is_current(&snapshot) {
            return;
        }
        let is_news = {
            let mut state = self.state();
            if let Some(doc) = state.documents.get_mut(&snapshot.uri) {
                doc.findings = Some(findings);
            }
            let news = state.last_failure != failure;
            state.last_failure.clone_from(&failure);
            news
        };
        self.client
            .publish_diagnostics(snapshot.uri.clone(), diagnostics, Some(snapshot.version))
            .await;
        if let Some(msg) = failure.filter(|_| is_news) {
            self.client.show_message(MessageType::ERROR, msg).await;
        }
    }

    async fn format(&self, uri: &Url, within: Option<Range>) -> Result<Option<Vec<TextEdit>>> {
        let snapshot = self.document(uri)?.snapshot;
        in_worker(move || snapshot.format(within))
            .await?
            .map(Some)
            .map_err(request_failed)
    }
}

async fn in_worker<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| request_failed(e.to_string()))
}

fn request_failed(message: String) -> Error {
    let mut error = Error::new((-32803).into());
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
            .and_then(|w| w.did_change_watched_files)
            .and_then(|w| w.dynamic_registration)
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
        let reg = Registration {
            id: "vuff-config".to_owned(),
            method: "workspace/didChangeWatchedFiles".to_owned(),
            register_options: serde_json::to_value(options).ok(),
        };
        if let Err(e) = self.client.register_capability(vec![reg]).await {
            self.client
                .show_message(
                    MessageType::ERROR,
                    format!("cannot watch {}: {e}", vuff_config::CONFIG_FILE_NAME),
                )
                .await;
        }
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let d = params.text_document;
        self.lint(self.store(Snapshot::new(d.uri, d.version, d.text)))
            .await;
    }

    async fn did_change(&self, mut params: DidChangeTextDocumentParams) {
        let Some(change) = params.content_changes.pop() else {
            return;
        };
        let d = params.text_document;
        self.lint(self.store(Snapshot::new(d.uri, d.version, change.text)))
            .await;
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        if let Ok(doc) = self.document(&params.text_document.uri) {
            self.lint(doc.snapshot).await;
        }
    }

    async fn did_change_watched_files(&self, _: DidChangeWatchedFilesParams) {
        let snapshots: Vec<Arc<Snapshot>> = self
            .state()
            .documents
            .values()
            .map(|d| Arc::clone(&d.snapshot))
            .collect();
        for s in snapshots {
            self.lint(s).await;
        }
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
        let doc = self.document(&params.text_document.uri)?;
        let Some(findings) = doc.findings else {
            return Ok(None);
        };
        let actions = doc.snapshot.code_actions(&findings, params.range);
        Ok(Some(
            actions
                .into_iter()
                .filter(|a| {
                    params.context.only.as_ref().map_or(true, |only| {
                        a.kind
                            .as_ref()
                            .is_some_and(|k| only.iter().any(|w| includes(w, k)))
                    })
                })
                .map(CodeActionOrCommand::CodeAction)
                .collect(),
        ))
    }
}

fn includes(wanted: &CodeActionKind, kind: &CodeActionKind) -> bool {
    kind.as_str()
        .strip_prefix(wanted.as_str())
        .is_some_and(|r| r.is_empty() || r.starts_with('.') || wanted.as_str().is_empty())
}
