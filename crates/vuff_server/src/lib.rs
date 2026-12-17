//! The `vuff` language server: findings, formatting and fixes over stdio.
//!
//! The stdio loop and the request skeleton come from `svls`.

mod backend;
mod text;
mod workspace;

use backend::Backend;
use simplelog::{Config as LogConfig, LevelFilter, WriteLogger};
use std::fs::File;
use tower_lsp::{LspService, Server};

/// The parser recurses once for each nesting level of the source.
const WORKER_STACK_BYTES: usize = 64 << 20;

pub async fn serve_stdio(debug: bool) -> std::io::Result<()> {
    if debug {
        let _ = WriteLogger::init(
            LevelFilter::Debug,
            LogConfig::default(),
            File::create("vuff-server.log")?,
        );
    }

    log::debug!("start");

    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();

    let (service, messages) = LspService::new(Backend::new);
    Server::new(stdin, stdout, messages).serve(service).await;
    Ok(())
}

pub fn run_stdio(debug: bool) -> std::io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .thread_stack_size(WORKER_STACK_BYTES)
        .build()?
        .block_on(serve_stdio(debug))
}
