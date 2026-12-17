//! `vuff lint`: choose the files, lint them in parallel and report.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Parser;
use vuff_config::MacroDefinition;
use vuff_linter::{lint, lint_and_fix, LintSettings, Overrides};
use vuff_sv_formatter::BYTE_ORDER_MARK;

use crate::report::{self, FileReport, OutputFormat};
use crate::{collect_inputs, exit, run_parallel};

#[derive(Parser, Debug)]
pub struct LintArgs {
    #[arg(required = true)]
    paths: Vec<PathBuf>,
    #[arg(long)]
    config: Option<PathBuf>,
    #[arg(long, value_delimiter = ',', value_name = "RULE")]
    select: Vec<String>,
    #[arg(long, value_delimiter = ',', value_name = "RULE")]
    ignore: Vec<String>,
    #[arg(short = 'I', long = "include-path", value_name = "DIR")]
    include_paths: Vec<PathBuf>,
    #[arg(short = 'D', long = "define", value_name = "MACRO")]
    defines: Vec<MacroDefinition>,
    #[arg(long)]
    fix: bool,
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
    let inputs = collect_inputs(&args.paths, |target| {
        let settings =
            LintSettings::load(args.config.as_deref(), env.as_deref(), target, &overrides)
                .context("load lint config")?;
        let exclude = settings.exclude.clone();
        Ok((settings, exclude))
    })?;

    let results = run_parallel(&inputs, |(path, settings)| {
        lint_file(path, settings, args.fix)
    })?;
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

    Ok(if failed {
        exit::ERROR
    } else if reports.iter().any(|r| !r.findings.is_empty()) {
        exit::WOULD_CHANGE
    } else {
        exit::OK
    })
}

fn lint_file(path: &Path, settings: &LintSettings, fix: bool) -> Result<FileReport> {
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let (mark, src) = match text.strip_prefix(BYTE_ORDER_MARK) {
        Some(s) => (Some(BYTE_ORDER_MARK), s),
        None => (None, text.as_str()),
    };
    let ctx = || format!("lint {}", path.display());
    if !fix {
        return Ok(FileReport::new(
            path,
            src,
            lint(src, path, settings).with_context(ctx)?,
        ));
    }
    let fixed = lint_and_fix(src, path, settings).with_context(ctx)?;
    if fixed.text != src {
        let mut out = String::with_capacity(fixed.text.len() + 3);
        if let Some(m) = mark {
            out.push(m);
        }
        out.push_str(&fixed.text);
        std::fs::write(path, out).with_context(|| format!("write {}", path.display()))?;
    }
    Ok(FileReport::new(path, &fixed.text, fixed.remaining))
}
