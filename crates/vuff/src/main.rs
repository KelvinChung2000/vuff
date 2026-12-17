//! `vuff`, the SystemVerilog formatter, linter and language server CLI.

use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use similar::TextDiff;
use svlint::linter::{Linter, TextRuleEvent};
use vuff_config::{
    load_config, BeginStyle, ConfigSource, FormatOptions, IndentStyle, ResolvedConfig,
};
use vuff_sv_ast::{ParseError, ParseInputs, SourcePosition, SyntaxError};
use vuff_sv_formatter::{format_source, BYTE_ORDER_MARK};

/// Standard Unix-ish exit codes.
mod exit {
    pub const OK: u8 = 0;
    pub const WOULD_CHANGE: u8 = 1;
    pub const ERROR: u8 = 2;
}

#[derive(Parser, Debug)]
#[command(name = "vuff", version, about = "SystemVerilog formatter (ruff-style)")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Format one or more SystemVerilog files (or stdin).
    Format(FormatArgs),
    /// Lint one or more SystemVerilog files.
    Lint(LintArgs),
    /// Run the SystemVerilog language server over stdio.
    Server(ServerArgs),
    /// Show the resolved configuration.
    Config {
        #[command(subcommand)]
        action: ConfigCmd,
    },
}

#[derive(Parser, Debug)]
struct ServerArgs {
    /// Write debug logs to `vuff-server.log`.
    #[arg(short, long)]
    debug: bool,
}

#[derive(Parser, Debug)]
#[allow(clippy::struct_excessive_bools)]
struct FormatArgs {
    /// Paths to format. Omit to read from stdin.
    paths: Vec<PathBuf>,
    /// Exit 1 without writing if any file would change.
    #[arg(long)]
    check: bool,
    /// Print a unified diff of would-be changes.
    #[arg(long)]
    diff: bool,
    /// Rewrite each input file in place. Mutually exclusive with `--output`.
    #[arg(short = 'i', long = "inplace", conflicts_with = "output")]
    inplace: bool,
    /// Write formatted output to this path instead of stdout. Only valid with a
    /// single input (one file or stdin). Mutually exclusive with `--inplace`.
    #[arg(short = 'o', long = "output")]
    output: Option<PathBuf>,
    /// Filename associated with stdin (used for config discovery).
    #[arg(long)]
    stdin_filename: Option<PathBuf>,
    /// Explicit path to `vuff.toml`.
    #[arg(long)]
    config: Option<PathBuf>,
    /// Fail if a format pass does not parse-round-trip. Always on; kept for
    /// symmetry with future debug flags.
    #[arg(long)]
    assert_stable: bool,
}

#[derive(Parser, Debug)]
struct LintArgs {
    /// Paths to lint.
    paths: Vec<PathBuf>,
    /// Explicit path to `vuff.toml`.
    #[arg(long)]
    config: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
enum ConfigCmd {
    /// Print the resolved configuration as TOML.
    Show {
        /// Explicit path to `vuff.toml`.
        #[arg(long)]
        config: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            eprintln!("vuff: {err:#}");
            ExitCode::from(exit::ERROR)
        }
    }
}

fn run() -> Result<u8> {
    let cli = Cli::parse();
    match cli.command {
        Cmd::Format(args) => run_format(&args),
        Cmd::Lint(args) => run_lint(&args),
        Cmd::Server(args) => run_server(args),
        Cmd::Config {
            action: ConfigCmd::Show { config },
        } => run_config_show(config.as_deref()).map(|()| exit::OK),
    }
}

fn run_lint(args: &LintArgs) -> Result<u8> {
    if args.paths.is_empty() {
        anyhow::bail!("lint requires at least one path");
    }

    let env = std::env::var_os("VUFF_CONFIG");
    let mut inputs = Vec::new();
    for target in &args.paths {
        let resolved = vuff_linter::load_config(args.config.as_deref(), env.as_deref(), target)
            .context("load lint config")?;
        let lint_config = match resolved.source {
            ConfigSource::Defaults => resolved.config.enable_all(),
            ConfigSource::File(_) => resolved.config,
        };
        let exclude = resolved.exclude;
        let mut files = collect_sv_files(target)?;
        files.retain(|file| !exclude.excludes(file));
        inputs.push((Linter::new(lint_config), files));
    }

    let mut violated = false;
    let mut failed = false;
    for (linter, files) in &mut inputs {
        for file in files.iter() {
            match lint_file(linter, file) {
                Ok(found) => violated |= found,
                Err(err) => {
                    eprintln!("vuff: {err:#}");
                    failed = true;
                }
            }
        }
    }

    Ok(if failed {
        exit::ERROR
    } else if violated {
        exit::WOULD_CHANGE
    } else {
        exit::OK
    })
}

fn lint_file(linter: &mut Linter, path: &Path) -> Result<bool> {
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let src = text.strip_prefix(BYTE_ORDER_MARK).unwrap_or(&text);
    let mut failed = false;
    let mut beg = 0;
    let _ = linter.textrules_check(TextRuleEvent::StartOfFile, path, &0);

    for line in src.split_inclusive('\n') {
        let line_stripped = line.trim_end_matches(['\n', '\r']);
        for failure in linter.textrules_check(TextRuleEvent::Line(line_stripped), path, &beg) {
            print_lint_failure(&failure, src);
            failed = true;
        }
        beg += line.len();
    }

    let inputs = ParseInputs {
        include_paths: path.parent().map(Path::to_path_buf).into_iter().collect(),
        ..ParseInputs::default()
    };
    match vuff_sv_ast::parse_with(src, path, &inputs) {
        Ok(parsed) => {
            for failure in vuff_linter::syntax_failures(linter, src, path, &parsed.tree) {
                print_lint_failure(&failure, src);
                failed = true;
            }
        }
        Err(ParseError::Syntax(SyntaxError {
            position: Some(SourcePosition { line, column, .. }),
            ..
        })) => {
            eprintln!("{}:{line}:{column}: syntax error", path.display());
            failed = true;
        }
        Err(err) => return Err(err).with_context(|| format!("parse {}", path.display())),
    }

    Ok(failed)
}

fn print_lint_failure(failure: &svlint::linter::LintFailed, src: &str) {
    let (line, col) = source_position(src, failure.beg);
    eprintln!(
        "{}:{}:{}: {}: {}",
        failure.path.display(),
        line + 1,
        col + 1,
        failure.name,
        failure.hint
    );
}

fn source_position(src: &str, pos: usize) -> (usize, usize) {
    let mut line = 0;
    let mut col = 0;
    for (idx, ch) in src.char_indices() {
        if idx >= pos {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
    }
    (line, col)
}

fn run_server(args: ServerArgs) -> Result<u8> {
    vuff_server::run_stdio(args.debug).context("run language server")?;
    Ok(exit::OK)
}

fn resolve_config(explicit: Option<&Path>, start: &Path) -> Result<ResolvedConfig> {
    let env = std::env::var_os("VUFF_CONFIG");
    let resolved = load_config(explicit, env.as_deref(), start).context("load config")?;
    vuff_linter::check_lint_options(&resolved.lint_options).context("load config")?;
    Ok(resolved)
}

fn run_format(args: &FormatArgs) -> Result<u8> {
    if args.paths.is_empty() {
        if args.inplace {
            anyhow::bail!("--inplace requires file paths");
        }
        return run_stdin(args);
    }

    let mut files: Vec<(PathBuf, FormatOptions)> = Vec::new();
    for target in &args.paths {
        let config = resolve_config(args.config.as_deref(), target)?;
        files.extend(
            collect_sv_files(target)?
                .into_iter()
                .filter(|file| !config.exclude.excludes(file))
                .map(|file| (file, config.options)),
        );
    }

    if args.output.is_some() && files.len() != 1 {
        anyhow::bail!(
            "--output requires exactly one input file (got {})",
            files.len()
        );
    }

    let mut any_change = false;
    let mut failed = false;
    for (path, options) in &files {
        match format_file(path, options) {
            Ok((src, out)) => any_change |= emit(Some(path), &src, &out, args)?,
            Err(err) => {
                eprintln!("vuff: {err:#}");
                failed = true;
            }
        }
    }

    Ok(if failed {
        exit::ERROR
    } else if (args.check || args.diff) && any_change {
        exit::WOULD_CHANGE
    } else {
        exit::OK
    })
}

fn run_stdin(args: &FormatArgs) -> Result<u8> {
    if std::io::stdin().is_terminal() {
        anyhow::bail!("stdin is a tty; pass paths or pipe input");
    }
    let anchor = args.stdin_filename.as_deref().unwrap_or(Path::new("."));
    let config = resolve_config(args.config.as_deref(), anchor)?;
    let mut src = String::new();
    std::io::stdin()
        .read_to_string(&mut src)
        .context("read stdin")?;
    let is_excluded = args
        .stdin_filename
        .as_deref()
        .is_some_and(|path| config.exclude.excludes(path));
    let out = if is_excluded {
        src.clone()
    } else {
        format_source(&src, &config.options).context("format stdin")?
    };
    let changed = emit(args.stdin_filename.as_deref(), &src, &out, args)?;
    Ok(if (args.check || args.diff) && changed {
        exit::WOULD_CHANGE
    } else {
        exit::OK
    })
}

fn format_file(path: &Path, options: &FormatOptions) -> Result<(String, String)> {
    let src = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let out = format_source(&src, options).with_context(|| format!("format {}", path.display()))?;
    Ok((src, out))
}

fn emit(path: Option<&Path>, src: &str, out: &str, args: &FormatArgs) -> Result<bool> {
    let changed = out != src;
    if args.check || args.diff {
        if changed {
            let label = path.map_or_else(|| "<stdin>".to_owned(), |p| p.display().to_string());
            if args.check {
                eprintln!("would reformat: {label}");
            }
            if args.diff {
                TextDiff::from_lines(src, out)
                    .unified_diff()
                    .header(&label, &label)
                    .to_writer(std::io::stdout().lock())
                    .context("write stdout")?;
            }
        }
        return Ok(changed);
    }
    let target = if args.inplace {
        if !changed {
            return Ok(false);
        }
        path
    } else {
        args.output.as_deref()
    };
    match target {
        Some(target) => {
            std::fs::write(target, out).with_context(|| format!("write {}", target.display()))?;
        }
        None => std::io::stdout()
            .write_all(out.as_bytes())
            .context("write stdout")?,
    }
    Ok(changed)
}

fn collect_sv_files(target: &Path) -> Result<Vec<PathBuf>> {
    if target.is_file() {
        return Ok(vec![target.to_path_buf()]);
    }
    let walker = ignore::WalkBuilder::new(target).follow_links(false).build();
    let mut files = Vec::new();
    for entry in walker {
        let entry = entry.context("walk")?;
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        let p = entry.path();
        if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            if matches!(ext, "sv" | "svh" | "v" | "vh") {
                files.push(p.to_path_buf());
            }
        }
    }
    Ok(files)
}

fn run_config_show(explicit: Option<&Path>) -> Result<()> {
    let resolved = resolve_config(explicit, Path::new("."))?;
    let opts = resolved.options;
    match resolved.source {
        ConfigSource::Defaults => println!("# source: built-in defaults"),
        ConfigSource::File(p) => println!("# source: {}", p.display()),
    }
    println!("[option]");
    println!("line_width = {}", opts.line_width);
    println!("indent_width = {}", opts.indent_width);
    println!("indent_style = {:?}", indent_style_name(opts.indent_style));
    let exclude: Vec<&str> = resolved.exclude.patterns().collect();
    println!("exclude = {exclude:?}");
    println!();
    println!("[format]");
    println!("begin_style = {:?}", begin_style_name(opts.begin_style));
    println!("wrap_default_nettype = {}", opts.wrap_default_nettype);
    Ok(())
}

fn indent_style_name(value: IndentStyle) -> &'static str {
    match value {
        IndentStyle::Spaces => "spaces",
        IndentStyle::Tabs => "tabs",
    }
}

fn begin_style_name(value: BeginStyle) -> &'static str {
    match value {
        BeginStyle::KAndR => "k_and_r",
        BeginStyle::Allman => "allman",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lint_resolves_an_include_beside_the_linted_file() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("defs.svh"), "`define WIDTH 8\n").unwrap();
        let path = root.path().join("m.sv");
        std::fs::write(
            &path,
            "`include \"defs.svh\"\nmodule m;\n  logic [`WIDTH-1:0] a;\n  always_comb a <= 0;\nendmodule\n",
        )
        .unwrap();
        let config = vuff_linter::config_from_vuff_toml(
            "[textrules]\n[syntaxrules]\nnon_blocking_assignment_in_always_comb = true",
        )
        .unwrap();

        assert!(lint_file(&mut Linter::new(config), &path).unwrap());
    }
}
