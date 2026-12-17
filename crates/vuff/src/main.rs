//! `vuff`, the SystemVerilog formatter, linter and language server CLI.

mod files;
mod lint;
mod report;

use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use rayon::prelude::*;
use similar::TextDiff;
use vuff_config::{
    load_config, BeginStyle, ConfigSource, FormatOptions, IndentStyle, ResolvedConfig,
};
use vuff_linter::{LintSettings, Overrides, DEFAULT_RULES};
use vuff_sv_formatter::format_source;

/// Standard Unix-ish exit codes.
mod exit {
    pub const OK: u8 = 0;
    pub const WOULD_CHANGE: u8 = 1;
    pub const ERROR: u8 = 2;
}

/// The parser recurses once for each nesting level of the source. The default
/// of 2 MiB for a thread is less than the main thread has on Linux.
const WORKER_STACK_BYTES: usize = 64 << 20;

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
    Lint(lint::LintArgs),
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
    rayon::ThreadPoolBuilder::new()
        .stack_size(WORKER_STACK_BYTES)
        .build_global()
        .context("start the worker threads")?;
    match cli.command {
        Cmd::Format(args) => run_format(&args),
        Cmd::Lint(args) => lint::run(&args),
        Cmd::Server(args) => run_server(args),
        Cmd::Config {
            action: ConfigCmd::Show { config },
        } => run_config_show(config.as_deref()).map(|()| exit::OK),
    }
}

fn run_server(args: ServerArgs) -> Result<u8> {
    vuff_server::run_stdio(args.debug).context("run language server")?;
    Ok(exit::OK)
}

fn resolve_config(explicit: Option<&Path>, start: &Path) -> Result<ResolvedConfig> {
    let env = std::env::var_os("VUFF_CONFIG");
    let resolved = load_config(explicit, env.as_deref(), start).context("load config")?;
    LintSettings::resolve(resolved.clone(), &Overrides::default()).context("load config")?;
    Ok(resolved)
}

fn run_format(args: &FormatArgs) -> Result<u8> {
    if args.paths.is_empty() {
        if args.inplace {
            anyhow::bail!("--inplace requires file paths");
        }
        return run_stdin(args);
    }

    let inputs = files::collect(&args.paths, |target| {
        let config = resolve_config(args.config.as_deref(), target)?;
        Ok((config.options, config.exclude))
    })?;
    if args.output.is_some() && inputs.len() != 1 {
        anyhow::bail!(
            "--output requires exactly one input file (got {})",
            inputs.len()
        );
    }

    let results: Vec<Result<Emitted>> = inputs
        .par_iter()
        .map(|(path, options)| {
            let (src, out) = format_file(path, options)?;
            emit(Some(path), &src, &out, args)
        })
        .collect();
    let mut any_change = false;
    let mut failed = false;
    for result in results {
        match result {
            Ok(emitted) => any_change |= emitted.print()?,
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
    let changed = emit(args.stdin_filename.as_deref(), &src, &out, args)?.print()?;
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

/// The outcome for one input, kept until the inputs before it are printed.
struct Emitted {
    changed: bool,
    stdout: String,
    stderr: String,
}

impl Emitted {
    fn print(&self) -> Result<bool> {
        eprint!("{}", self.stderr);
        std::io::stdout()
            .write_all(self.stdout.as_bytes())
            .context("write stdout")?;
        Ok(self.changed)
    }
}

fn emit(path: Option<&Path>, src: &str, out: &str, args: &FormatArgs) -> Result<Emitted> {
    let mut emitted = Emitted {
        changed: out != src,
        stdout: String::new(),
        stderr: String::new(),
    };
    if args.check || args.diff {
        let label = path.map_or_else(|| "<stdin>".to_owned(), |p| p.display().to_string());
        if args.check && emitted.changed {
            emitted.stderr = format!("would reformat: {label}\n");
        }
        if args.diff && emitted.changed {
            emitted.stdout = TextDiff::from_lines(src, out)
                .unified_diff()
                .header(&label, &label)
                .to_string();
        }
        return Ok(emitted);
    }
    let target = if args.inplace {
        path.filter(|_| emitted.changed)
    } else {
        args.output.as_deref()
    };
    match target {
        Some(target) => {
            std::fs::write(target, out).with_context(|| format!("write {}", target.display()))?;
        }
        None if !args.inplace => out.clone_into(&mut emitted.stdout),
        None => {}
    }
    Ok(emitted)
}

fn run_config_show(explicit: Option<&Path>) -> Result<()> {
    let resolved = resolve_config(explicit, Path::new("."))?;
    let settings = LintSettings::resolve(resolved.clone(), &Overrides::default())?;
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
    println!("linter = {}", resolved.linter);
    for (key, value) in &resolved.lint_options {
        println!("{key} = {value}");
    }
    println!();
    println!("[format]");
    println!("begin_style = {:?}", begin_style_name(opts.begin_style));
    println!("wrap_default_nettype = {}", opts.wrap_default_nettype);
    println!();
    println!("[verilog]");
    let verilog = settings.verilog();
    println!("include_paths = {:?}", verilog.include_paths);
    let defines: Vec<String> = verilog.defines.iter().map(ToString::to_string).collect();
    println!("defines = {defines:?}");
    println!("plugins = {:?}", verilog.plugins);
    if settings.rules().next().is_none() {
        println!();
        println!("[syntaxrules]");
        for rule in DEFAULT_RULES {
            println!("{rule} = false");
        }
    }
    for (section, rules) in settings.rules() {
        println!();
        println!("[{section}]");
        for rule in rules {
            println!("{rule} = true");
        }
    }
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
