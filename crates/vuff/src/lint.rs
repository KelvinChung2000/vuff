//! `vuff lint`: choose the files, lint them in parallel and report.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Parser;
use rayon::prelude::*;
use vuff_config::MacroDefinition;
use vuff_linter::{lint, lint_and_fix, Finding, LintSettings, Overrides};
use vuff_sv_formatter::BYTE_ORDER_MARK;

use crate::report::{self, FileReport, OutputFormat};
use crate::{exit, files};

#[derive(Parser, Debug)]
pub struct LintArgs {
    /// Paths to lint.
    #[arg(required = true)]
    paths: Vec<PathBuf>,
    /// Explicit path to `vuff.toml`.
    #[arg(long)]
    config: Option<PathBuf>,
    /// Run these rules only, in place of the rules of the config file.
    #[arg(long, value_delimiter = ',', value_name = "RULE")]
    select: Vec<String>,
    /// Do not run these rules.
    #[arg(long, value_delimiter = ',', value_name = "RULE")]
    ignore: Vec<String>,
    /// Search this directory for `` `include `` files. Repeatable.
    #[arg(short = 'I', long = "include-path", value_name = "DIR")]
    include_paths: Vec<PathBuf>,
    /// Define a macro as `NAME` or `NAME=text`. Repeatable.
    #[arg(short = 'D', long = "define", value_name = "MACRO")]
    defines: Vec<MacroDefinition>,
    /// Apply the fixes that cannot change what the code means.
    #[arg(long)]
    fix: bool,
    /// How to print the findings on stdout.
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    output_format: OutputFormat,
}

pub fn run(args: &LintArgs) -> Result<u8> {
    let env = std::env::var_os("VUFF_CONFIG");
    let overrides = Overrides {
        select: args.select.clone(),
        ignore: args.ignore.clone(),
        include_paths: args.include_paths.clone(),
        defines: args.defines.clone(),
    };
    let inputs = files::collect(&args.paths, |target| {
        let settings =
            LintSettings::load(args.config.as_deref(), env.as_deref(), target, &overrides)
                .context("load lint config")?;
        let exclude = settings.exclude.clone();
        Ok((settings, exclude))
    })?;

    let results: Vec<Result<FileReport>> = inputs
        .par_iter()
        .map(|(path, settings)| lint_file(path, settings, args.fix))
        .collect();
    let mut reports = Vec::new();
    let mut failed = false;
    for result in results {
        match result {
            Ok(report) => reports.push(report),
            Err(err) => {
                eprintln!("vuff: {err:#}");
                failed = true;
            }
        }
    }

    let mut stdout = std::io::stdout().lock();
    report::write(&mut stdout, args.output_format, &reports).context("write stdout")?;
    stdout.flush().context("write stdout")?;

    let violated = reports.iter().any(|report| !report.findings.is_empty());
    Ok(if failed {
        exit::ERROR
    } else if violated {
        exit::WOULD_CHANGE
    } else {
        exit::OK
    })
}

fn lint_file(path: &Path, settings: &LintSettings, fix: bool) -> Result<FileReport> {
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let (mark, src) = match text.strip_prefix(BYTE_ORDER_MARK) {
        Some(src) => (Some(BYTE_ORDER_MARK), src),
        None => (None, text.as_str()),
    };
    let context = || format!("lint {}", path.display());
    let report = |src: &str, findings: Vec<Finding>| FileReport::new(path, src, findings);
    if !fix {
        return Ok(report(
            src,
            lint(src, path, settings).with_context(context)?,
        ));
    }
    let fixed = lint_and_fix(src, path, settings).with_context(context)?;
    if fixed.text != src {
        let out: String = mark.into_iter().chain(fixed.text.chars()).collect();
        std::fs::write(path, out).with_context(|| format!("write {}", path.display()))?;
    }
    Ok(report(&fixed.text, fixed.remaining))
}
