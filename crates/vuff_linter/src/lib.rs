//! Thin `svlint` compatibility layer for `vuff`.
//!
//! The upstream API is re-exported so callers can keep using `svlint` types
//! directly. The additions here are limited to loading lint configuration from
//! `vuff.toml` and translating the shared `[option]` fields into the names
//! expected by `svlint`.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::Path;

use sv_parser::{NodeEvent, RefNode, SyntaxTree};
pub use svlint::*;
use vuff_config::{ConfigSource, PathFilter};

#[derive(Debug, thiserror::Error)]
pub enum LinterConfigError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error(transparent)]
    TomlSerialize(#[from] toml::ser::Error),
    #[error(transparent)]
    VuffConfig(#[from] vuff_config::ConfigError),
    #[error("unknown option `{0}` under [option]")]
    UnknownOption(String),
}

#[derive(Debug, Clone)]
pub struct ResolvedLintConfig {
    pub config: svlint::config::Config,
    pub exclude: PathFilter,
    pub source: ConfigSource,
}

pub fn load_config(
    explicit: Option<&Path>,
    env_override: Option<&OsStr>,
    search_start: &Path,
) -> Result<ResolvedLintConfig, LinterConfigError> {
    let shared = vuff_config::load_config(explicit, env_override, search_start)?;
    check_lint_options(&shared.lint_options)?;
    let config = match &shared.source {
        ConfigSource::Defaults => config_from_vuff_toml("")?,
        ConfigSource::File(path) => config_from_vuff_toml(&std::fs::read_to_string(path)?)?,
    };
    Ok(ResolvedLintConfig {
        config,
        exclude: shared.exclude,
        source: shared.source,
    })
}

/// Reject an `[option]` key that neither `svlint` nor the language server
/// reads. `svlint` names that `vuff` sets itself are rejected too.
pub fn check_lint_options(keys: &[String]) -> Result<(), LinterConfigError> {
    const SERVER_OPTION: &str = "linter";
    const SET_BY_VUFF: [&str; 3] = ["textwidth", "indent", "exclude_paths"];

    let known = toml::Table::try_from(svlint::config::Config::new().option)?;
    let unknown = keys.iter().find(|key| {
        *key != SERVER_OPTION && (SET_BY_VUFF.contains(&key.as_str()) || !known.contains_key(*key))
    });
    unknown.map_or(Ok(()), |key| {
        Err(LinterConfigError::UnknownOption(key.clone()))
    })
}

/// Run the syntax rules over `tree` and return the failures located in
/// `path` itself. `src` is the text of `path`.
pub fn syntax_failures(
    linter: &mut linter::Linter,
    src: &str,
    path: &Path,
    tree: &SyntaxTree,
) -> Vec<linter::LintFailed> {
    let continuation_starts = ternary_continuation_line_starts(src, path, tree);
    tree.into_iter()
        .event()
        .flat_map(|event| linter.syntaxrules_check(tree, &event))
        .filter(|failure| failure.path == path)
        .filter(|failure| {
            failure.name != "style_indent"
                || !is_ternary_continuation_indent(src, &continuation_starts, failure.beg)
        })
        .collect()
}

/// Byte offsets at which a multi-line ternary chain `:` is followed by
/// a newline in `src`. The line that begins right after each such
/// newline is a chain continuation: its leading indent is anchored to
/// the column right after the chain's `=` / `<=` (a non-grid column),
/// so `style_indent` should not flag it.
fn ternary_continuation_line_starts(src: &str, path: &Path, tree: &SyntaxTree) -> HashSet<usize> {
    struct Chain {
        colons: Vec<usize>,
        multiline: bool,
    }
    let mut chains: Vec<Chain> = Vec::new();
    let mut depth: u32 = 0;
    let mut root_chain_idx: Option<usize> = None;

    for ev in tree.into_iter().event() {
        match ev {
            NodeEvent::Enter(RefNode::ConditionalExpression(ce)) => {
                depth += 1;
                let Some((_, colon_offset)) = tree
                    .get_origin(&ce.nodes.4.nodes.0)
                    .filter(|(origin, _)| origin.as_path() == path)
                else {
                    continue;
                };
                let trailing = src.get(colon_offset + 1..).unwrap_or("");
                let has_newline = trailing
                    .chars()
                    .take_while(|c| c.is_whitespace())
                    .any(|c| c == '\n');

                let idx = *root_chain_idx.get_or_insert_with(|| {
                    chains.push(Chain {
                        colons: Vec::new(),
                        multiline: false,
                    });
                    chains.len() - 1
                });
                chains[idx].colons.push(colon_offset);
                chains[idx].multiline |= has_newline;
            }
            NodeEvent::Leave(RefNode::ConditionalExpression(_)) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    root_chain_idx = None;
                }
            }
            _ => {}
        }
    }

    let mut starts: HashSet<usize> = HashSet::new();
    for chain in chains {
        if !chain.multiline {
            continue;
        }
        for colon in chain.colons {
            // First newline after `:`; the byte right after it is the
            // continuation line's start.
            if let Some(rel_nl) = src.get(colon..).and_then(|s| s.find('\n')) {
                starts.insert(colon + rel_nl + 1);
            }
        }
    }
    starts
}

/// Whether the `style_indent` failure at byte offset `pos` lands on a
/// ternary continuation line. svlint's `style_indent` rule reports the
/// start of the matched `\n[ ]*` region, so the offending indent lives
/// just after the run of newline bytes — skip past them, then check
/// against the precomputed chain-continuation line starts.
fn is_ternary_continuation_indent(
    src: &str,
    chain_continuation_starts: &HashSet<usize>,
    pos: usize,
) -> bool {
    let bytes = src.as_bytes();
    let mut p = pos.min(bytes.len());
    while p < bytes.len() && matches!(bytes[p], b'\n' | b'\r') {
        p += 1;
    }
    chain_continuation_starts.contains(&p)
}

pub fn config_from_vuff_toml(src: &str) -> Result<svlint::config::Config, LinterConfigError> {
    let cfg = vuff_config::parse_config(src)?;
    let format_options = vuff_config::FormatOptions::resolve(&cfg.option, &cfg.format);
    let mut value: toml::Value = toml::from_str(src)?;

    let Some(root) = value.as_table_mut() else {
        return Ok(toml::from_str("")?);
    };

    root.remove("format");
    let option = root
        .entry("option".to_owned())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));

    if let Some(option) = option.as_table_mut() {
        option.remove("line_width");
        option.remove("indent_width");
        option.remove("indent_style");
        option.insert(
            "textwidth".to_owned(),
            toml::Value::Integer(i64::from(format_options.line_width)),
        );
        option.insert(
            "indent".to_owned(),
            toml::Value::Integer(i64::from(format_options.indent_width)),
        );
        if let Some(exclude) = option.get("exclude").cloned() {
            option.insert("exclude_paths".to_owned(), exclude);
        }
    }

    Ok(toml::from_str(&toml::to_string(&value)?)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use svlint::linter::Linter;
    use vuff_config::CONFIG_FILE_NAME;

    #[test]
    fn translates_shared_vuff_options_for_svlint() {
        let cfg = config_from_vuff_toml(
            r#"
                [option]
                line_width = 120
                indent_width = 4
                exclude = ["target/.*"]

                [format]
                begin_style = "allman"

                [syntaxrules]
                module_nonansi_forbidden = true
            "#,
        )
        .unwrap();

        assert_eq!(cfg.option.textwidth, 120);
        assert_eq!(cfg.option.indent, 4);
        assert_eq!(cfg.option.exclude_paths.len(), 1);
    }

    #[test]
    fn unknown_shared_options_are_rejected() {
        for (key, accepted) in [
            ("prefix_input", true),
            ("linter", true),
            ("line_widht", false),
            ("textwidth", false),
        ] {
            let checked = check_lint_options(&[key.to_owned()]);
            assert_eq!(checked.is_ok(), accepted, "{key}");
        }
    }

    #[test]
    fn defaults_match_vuff_shared_format_options() {
        let cfg = config_from_vuff_toml("").unwrap();
        assert_eq!(cfg.option.textwidth, 100);
        assert_eq!(cfg.option.indent, 2);
    }

    #[test]
    fn discovers_vuff_toml() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("rtl");
        std::fs::create_dir(&nested).unwrap();
        std::fs::write(
            root.path().join(CONFIG_FILE_NAME),
            "[option]\nline_width = 90\n",
        )
        .unwrap();

        let cfg = load_config(None, None, &nested).unwrap();
        assert_eq!(cfg.config.option.textwidth, 90);
    }

    #[test]
    fn ternary_continuation_lines_are_exempt_from_style_indent() {
        let chain =
            "module m;\n  assign y = a ? b :\n             c ? d :\n             e;\nendmodule\n";
        for prefix in [
            "",
            "`ifdef ABSENT\nlogic dropped;\n`endif\n",
            "`define LONG 123456\n",
        ] {
            let src = format!("{prefix}{chain}");
            let path = PathBuf::from("m.sv");
            let include_paths: [PathBuf; 0] = [];
            let (tree, _) =
                sv_parser::parse_sv_str(&src, &path, &HashMap::new(), &include_paths, false, false)
                    .unwrap();
            let config =
                config_from_vuff_toml("[textrules]\n[syntaxrules]\nstyle_indent = true").unwrap();
            let failures = syntax_failures(&mut Linter::new(config), &src, &path, &tree);
            assert!(failures.is_empty(), "prefix {prefix:?}: {failures:?}");
        }
    }
}
