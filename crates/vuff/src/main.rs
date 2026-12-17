//! `vuff`, the SystemVerilog formatter, linter and language server CLI.

mod lint;
mod report;

use std::collections::{HashMap, HashSet};
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use rayon::prelude::*;
use similar::TextDiff;
use vuff_config::{load_config, BeginStyle, ConfigSource, IndentStyle, PathFilter, ResolvedConfig};
use vuff_linter::{LintSettings, Overrides, DEFAULT_RULES};
use vuff_sv_formatter::format_source;

mod exit {
    pub const OK: u8 = 0;
    pub const WOULD_CHANGE: u8 = 1;
    pub const ERROR: u8 = 2;
}

pub(crate) const WORKER_STACK_BYTES: usize = 64 << 20;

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
    Server {
        /// Write debug logs to `vuff-server.log`.
        #[arg(short, long)]
        debug: bool,
    },
    /// Show the resolved configuration.
    Config {
        #[command(subcommand)]
        action: ConfigCmd,
    },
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
    /// Write formatted output to this path instead of stdout.
    #[arg(short = 'o', long = "output")]
    output: Option<PathBuf>,
    /// Filename associated with stdin (used for config discovery).
    #[arg(long)]
    stdin_filename: Option<PathBuf>,
    /// Explicit path to `vuff.toml`.
    #[arg(long)]
    config: Option<PathBuf>,
    /// Fail if a format pass does not parse-round-trip.
    #[arg(long)]
    assert_stable: bool,
}

#[derive(Subcommand, Debug)]
enum ConfigCmd {
    /// Print the resolved configuration as TOML.
    Show {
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
    match Cli::parse().command {
        Cmd::Format(args) => run_format(&args),
        Cmd::Lint(args) => lint::run(&args),
        Cmd::Server { debug } => {
            vuff_server::run_stdio(debug).context("run language server")?;
            Ok(exit::OK)
        }
        Cmd::Config {
            action: ConfigCmd::Show { config },
        } => run_config_show(config.as_deref()).map(|()| exit::OK),
    }
}

/// Run `f` over `items` with 64 MiB stacks: inline/single worker for ≤1 item,
/// rayon pool only when multiple files benefit from parallelism.
pub(crate) fn run_parallel<T: Sync, R: Send>(
    items: &[T],
    f: impl Fn(&T) -> R + Sync + Send,
) -> Result<Vec<R>> {
    match items {
        [] => Ok(Vec::new()),
        [one] => std::thread::scope(|s| {
            let h = std::thread::Builder::new()
                .stack_size(WORKER_STACK_BYTES)
                .spawn_scoped(s, || f(one))
                .context("start worker thread")?;
            Ok(vec![h.join().expect("worker panicked")])
        }),
        many => {
            let _ = rayon::ThreadPoolBuilder::new()
                .stack_size(WORKER_STACK_BYTES)
                .build_global();
            Ok(many.par_iter().map(f).collect())
        }
    }
}

pub(crate) fn collect_inputs<S>(
    targets: &[PathBuf],
    mut settings_for: impl FnMut(&Path) -> Result<(S, PathFilter)>,
) -> Result<Vec<(PathBuf, Arc<S>)>> {
    let mut seen = HashSet::new();
    let mut dir_cache: HashMap<PathBuf, (Arc<S>, PathFilter)> = HashMap::new();
    let mut inputs = Vec::new();
    for target in targets {
        let dir_key = if target.is_dir() {
            target.clone()
        } else {
            target
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        };
        let (settings, exclude) = if let Some(cached) = dir_cache.get(&dir_key) {
            (Arc::clone(&cached.0), cached.1.clone())
        } else {
            let (s, ex) = settings_for(target)?;
            let s = Arc::new(s);
            dir_cache.insert(dir_key, (Arc::clone(&s), ex.clone()));
            (s, ex)
        };
        for file in sv_files(target)? {
            let id = file
                .canonicalize()
                .with_context(|| format!("read {}", file.display()))?;
            if !exclude.excludes(&file) && seen.insert(id) {
                inputs.push((file, Arc::clone(&settings)));
            }
        }
    }
    Ok(inputs)
}

fn sv_files(target: &Path) -> Result<Vec<PathBuf>> {
    if target.is_file() {
        return Ok(vec![target.to_path_buf()]);
    }
    let mut files = Vec::new();
    for entry in ignore::WalkBuilder::new(target)
        .follow_links(false)
        .sort_by_file_path(Path::cmp)
        .build()
    {
        let entry = entry.context("walk")?;
        let is_sv = entry
            .path()
            .extension()
            .is_some_and(|ext| matches!(ext.to_str(), Some("sv" | "svh" | "v" | "vh")));
        if is_sv && entry.file_type().is_some_and(|k| k.is_file()) {
            files.push(entry.into_path());
        }
    }
    Ok(files)
}

fn resolve_config(explicit: Option<&Path>, start: &Path) -> Result<ResolvedConfig> {
    let resolved = load_config(explicit, std::env::var_os("VUFF_CONFIG").as_deref(), start)
        .context("load config")?;
    LintSettings::validate(&resolved).context("load config")?;
    Ok(resolved)
}

fn run_format(args: &FormatArgs) -> Result<u8> {
    if args.paths.is_empty() {
        if args.inplace {
            anyhow::bail!("--inplace requires file paths");
        }
        return run_stdin(args);
    }

    let inputs = collect_inputs(&args.paths, |target| {
        let config = resolve_config(args.config.as_deref(), target)?;
        Ok((config.options, config.exclude))
    })?;
    if args.output.is_some() && inputs.len() != 1 {
        anyhow::bail!(
            "--output requires exactly one input file (got {})",
            inputs.len()
        );
    }

    let results = run_parallel(&inputs, |(path, options)| {
        let src =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let out =
            format_source(&src, options).with_context(|| format!("format {}", path.display()))?;
        emit(Some(path), &src, &out, args)
    })?;
    let (mut any_change, mut failed) = (false, false);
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
    let excluded = args
        .stdin_filename
        .as_deref()
        .is_some_and(|p| config.exclude.excludes(p));
    let out = if excluded {
        src.clone()
    } else {
        let options = config.options;
        std::thread::scope(|s| {
            let h = std::thread::Builder::new()
                .stack_size(WORKER_STACK_BYTES)
                .spawn_scoped(s, || format_source(&src, &options))
                .context("start worker thread")?;
            h.join().expect("worker panicked").context("format stdin")
        })?
    };
    let changed = emit(args.stdin_filename.as_deref(), &src, &out, args)?.print()?;
    Ok(if (args.check || args.diff) && changed {
        exit::WOULD_CHANGE
    } else {
        exit::OK
    })
}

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
    println!(
        "indent_style = {:?}",
        match opts.indent_style {
            IndentStyle::Spaces => "spaces",
            IndentStyle::Tabs => "tabs",
        }
    );
    let exclude: Vec<&str> = resolved.exclude.patterns().collect();
    println!("exclude = {exclude:?}");
    println!("linter = {}", resolved.linter);
    for (k, v) in &resolved.lint_options {
        println!("{k} = {v}");
    }
    println!("\n[format]");
    println!(
        "begin_style = {:?}",
        match opts.begin_style {
            BeginStyle::KAndR => "k_and_r",
            BeginStyle::Allman => "allman",
        }
    );
    println!("wrap_default_nettype = {}", opts.wrap_default_nettype);
    println!("\n[verilog]");
    let v = settings.verilog();
    println!("include_paths = {:?}", v.include_paths);
    let defines: Vec<String> = v.defines.iter().map(ToString::to_string).collect();
    println!("defines = {defines:?}");
    println!("plugins = {:?}", v.plugins);
    if settings.rules().next().is_none() {
        println!("\n[syntaxrules]");
        for rule in DEFAULT_RULES {
            println!("{rule} = false");
        }
    }
    for (section, rules) in settings.rules() {
        println!("\n[{section}]");
        for rule in rules {
            println!("{rule} = true");
        }
    }
    Ok(())
}
