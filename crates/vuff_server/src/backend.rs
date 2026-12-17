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

use crate::config::Config;
use log::debug;
use std::collections::HashMap;
use std::default::Default;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use svlint::linter::{LintFailed, Linter, TextRuleEvent};
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{async_trait, Client, LanguageServer};
use vuff_sv_ast::{Define, DefineText, ParseError, ParseInputs, SyntaxError};

pub struct Backend {
    client: Client,
    root_uri: Arc<RwLock<Option<Url>>>,
    config: Arc<RwLock<Option<Config>>>,
    linter: Arc<RwLock<Option<Linter>>>,
}

impl Backend {
    pub fn new(client: Client) -> Self {
        Backend {
            client,
            root_uri: Default::default(),
            config: Default::default(),
            linter: Default::default(),
        }
    }

    fn push_failed(failed: LintFailed, src_path: &PathBuf, s: &str, ret: &mut Vec<Diagnostic>) {
        debug!("{:?}", failed);
        if failed.path == *src_path {
            ret.push(Diagnostic::new(
                Range::new(
                    position_at(s, failed.beg),
                    position_at(s, failed.beg + failed.len),
                ),
                Some(DiagnosticSeverity::WARNING),
                Some(NumberOrString::String(failed.name)),
                Some(String::from("vuff")),
                failed.hint,
                None,
                None,
            ));
        }
    }

    fn lint(&self, s: &str, path: &Path) -> Vec<Diagnostic> {
        let mut ret = Vec::new();

        let root_uri = self.root_uri.read().unwrap();
        let root_uri = if let Some(ref root_uri) = *root_uri {
            if let Ok(root_uri) = root_uri.to_file_path() {
                root_uri
            } else {
                PathBuf::from("")
            }
        } else {
            PathBuf::from("")
        };
        let mut linter = self.linter.write().unwrap();
        if let Some(ref mut linter) = *linter {
            let config = self.config.read().unwrap();
            let mut include_paths = Vec::new();
            let mut defines = HashMap::new();
            if let Some(ref config) = *config {
                for path in &config.verilog.include_paths {
                    let mut p = root_uri.clone();
                    p.push(PathBuf::from(path));
                    include_paths.push(p);
                }
                for define in &config.verilog.defines {
                    let mut define = define.splitn(2, '=');
                    let ident = String::from(define.next().unwrap());
                    let text = define
                        .next()
                        .and_then(|x| enquote::unescape(x, None).ok())
                        .map(|x| DefineText::new(x, None));
                    let define = Define::new(ident.clone(), vec![], text);
                    defines.insert(ident, Some(define));
                }
            };
            debug!("include_paths: {:?}", include_paths);
            debug!("defines: {:?}", defines);

            let src_path = if let Ok(x) = path.strip_prefix(root_uri) {
                x.to_path_buf()
            } else {
                PathBuf::from("")
            };

            // Signal beginning of file to all TextRules, which *may* be used
            // by textrules to reset their internal state.
            let _ = linter.textrules_check(TextRuleEvent::StartOfFile, &src_path, &0);

            // Iterate over lines in the file, applying each textrule to each line
            // in turn.
            let mut beg: usize = 0;
            for line in s.split_inclusive('\n') {
                let line_stripped = line.trim_end_matches(&['\n', '\r']);

                for failed in
                    linter.textrules_check(TextRuleEvent::Line(&line_stripped), &src_path, &beg)
                {
                    Self::push_failed(failed, &src_path, &s, &mut ret);
                }
                beg += line.len();
            }

            // Iterate over nodes in the concrete syntax tree, applying each
            // syntaxrule to each node in turn.
            let inputs = ParseInputs {
                defines,
                include_paths,
            };
            match vuff_sv_ast::parse_with(&s, &src_path, &inputs) {
                Ok(parsed) => {
                    for failed in vuff_linter::syntax_failures(linter, &s, &src_path, &parsed.tree)
                    {
                        Self::push_failed(failed, &src_path, &s, &mut ret);
                    }
                }
                Err(x) => {
                    debug!("parse_error: {:?}", x);
                    ret.push(parse_diagnostic(&x, s));
                }
            }
        } else {
            debug!("linter initialization failed");
        }
        ret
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

        let config = match generate_config(&search_start) {
            Ok(x) => x,
            Err(x) => {
                self.client.show_message(MessageType::WARNING, &x).await;
                Config::default()
            }
        };

        if config.option.linter {
            let mut linter = match generate_linter(&search_start) {
                Ok(x) => x,
                Err(x) => {
                    self.client.show_message(MessageType::WARNING, &x).await;
                    Linter::new(svlint::config::Config::new().enable_all())
                }
            };

            for plugin in &config.verilog.plugins {
                debug!("plugin: {:?}", plugin);
                if let Err(x) = linter.load(plugin) {
                    let message = format!("Failed to load plugin {}: {x}", plugin.display());
                    self.client.show_message(MessageType::ERROR, message).await;
                }
            }

            let mut w = self.linter.write().unwrap();
            *w = Some(linter);
        }

        let mut w = self.root_uri.write().unwrap();
        *w = params.root_uri.clone();

        let mut w = self.config.write().unwrap();
        *w = Some(config);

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

fn generate_config(search_start: &Path) -> std::result::Result<Config, String> {
    let env = env::var_os("VUFF_CONFIG");
    let source = vuff_config::resolve_source(None, env.as_deref(), search_start)
        .map_err(|err| format!("{err}. Enable all lint rules."))?;
    let path = match source {
        vuff_config::ConfigSource::File(path) => path,
        vuff_config::ConfigSource::Defaults => return Ok(Default::default()),
    };
    let text = std::fs::read_to_string(&path).map_err(|_| {
        format!(
            "Failed to read {}. Enable all lint rules.",
            path.to_string_lossy()
        )
    })?;
    toml::from_str(&text).map_err(|_| {
        format!(
            "Failed to parse {}. Enable all lint rules.",
            path.to_string_lossy()
        )
    })
}

fn generate_linter(search_start: &Path) -> std::result::Result<Linter, String> {
    let env = env::var_os("VUFF_CONFIG");
    let resolved = vuff_linter::load_config(None, env.as_deref(), search_start)
        .map_err(|err| format!("Failed to load vuff lint config: {err}. Enable all lint rules."))?;
    let config = match resolved.source {
        vuff_config::ConfigSource::Defaults => resolved.config.enable_all(),
        vuff_config::ConfigSource::File(_) => resolved.config,
    };
    Ok(Linter::new(config))
}

fn parse_diagnostic(error: &ParseError, s: &str) -> Diagnostic {
    let (range, message) = match error {
        ParseError::Syntax(SyntaxError {
            position: Some(position),
            ..
        }) => {
            let start = position.offset;
            let end = s[start..].find('\n').map_or(s.len(), |len| start + len);
            let range = Range::new(position_at(s, start), position_at(s, end));
            (range, String::from("syntax error"))
        }
        error => (Range::default(), error.to_string()),
    };
    Diagnostic::new(
        range,
        Some(DiagnosticSeverity::ERROR),
        None,
        Some(String::from("vuff")),
        message,
        None,
        None,
    )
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

    #[test]
    fn every_parse_failure_is_reported() {
        let unlocated = ParseError::Syntax(SyntaxError {
            position: None,
            undefined_macros: vec![String::from("FOO")],
        });
        let source = "module m;\n  wire a = ;\nendmodule\n";
        let Err(located) = vuff_sv_ast::parse(source, Path::new("m.sv")) else {
            panic!("the source has a syntax error");
        };
        for (error, start, message) in [
            (located, Position::new(1, 9), "syntax error"),
            (
                unlocated,
                Position::new(0, 0),
                "syntax error; the parser reported no position \
                 (macros not defined in this file: `FOO`)",
            ),
        ] {
            let diagnostic = parse_diagnostic(&error, source);
            assert_eq!(diagnostic.range.start, start);
            assert_eq!(diagnostic.message, message);
        }
    }
}
