//! Thin `svlint` compatibility layer for `vuff`.
//!
//! The upstream API is re-exported so callers can keep using `svlint` types
//! directly. The additions here are limited to loading lint configuration from
//! `vuff.toml` and translating the shared `[option]` fields into the names
//! expected by `svlint`.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub use svlint::*;
use sv_parser::{NodeEvent, RefNode, SyntaxTree};

pub const CONFIG_FILE_NAME: &str = vuff_config::CONFIG_FILE_NAME;

#[derive(Debug, thiserror::Error)]
pub enum LinterConfigError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("toml parse error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("toml serialize error: {0}")]
    TomlSerialize(#[from] toml::ser::Error),
    #[error("config error: {0}")]
    VuffConfig(#[from] vuff_config::ConfigError),
    #[error("config file not found: {0}")]
    NotFound(PathBuf),
}

#[derive(Debug, Clone)]
pub struct ResolvedLintConfig {
    pub config: svlint::config::Config,
    pub source: vuff_config::ConfigSource,
}

#[must_use]
pub fn find_config_file(start: &Path) -> Option<PathBuf> {
    vuff_config::find_config_file(start)
}

pub fn load_file(path: &Path) -> Result<svlint::config::Config, LinterConfigError> {
    let src = std::fs::read_to_string(path)?;
    config_from_vuff_toml(&src)
}

pub fn load_config(
    explicit: Option<&Path>,
    env_override: Option<&OsStr>,
    search_start: &Path,
) -> Result<ResolvedLintConfig, LinterConfigError> {
    if let Some(p) = explicit {
        if !p.is_file() {
            return Err(LinterConfigError::NotFound(p.to_path_buf()));
        }
        return Ok(ResolvedLintConfig {
            config: load_file(p)?,
            source: vuff_config::ConfigSource::File(p.to_path_buf()),
        });
    }

    if let Some(env) = env_override {
        let p = PathBuf::from(env);
        if !p.is_file() {
            return Err(LinterConfigError::NotFound(p));
        }
        return Ok(ResolvedLintConfig {
            config: load_file(&p)?,
            source: vuff_config::ConfigSource::File(p),
        });
    }

    if let Some(found) = find_config_file(search_start) {
        return Ok(ResolvedLintConfig {
            config: load_file(&found)?,
            source: vuff_config::ConfigSource::File(found),
        });
    }

    Ok(ResolvedLintConfig {
        config: config_from_vuff_toml("")?,
        source: vuff_config::ConfigSource::Defaults,
    })
}

/// Byte offsets at which a multi-line ternary chain `:` is followed by
/// a newline in `src`. The line that begins right after each such
/// newline is a chain continuation: its leading indent is anchored to
/// the column right after the chain's `=` / `<=` (a non-grid column),
/// so `style_indent` should not flag it.
#[must_use]
pub fn ternary_continuation_line_starts(src: &str, tree: &SyntaxTree) -> HashSet<usize> {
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
                let colon_offset = ce.nodes.4.nodes.0.offset;
                let trailing = src.get(colon_offset + 1..).unwrap_or("");
                let has_newline = trailing
                    .chars()
                    .take_while(|c| c.is_whitespace())
                    .any(|c| c == '\n');

                let idx = if let Some(idx) = root_chain_idx {
                    chains[idx].colons.push(colon_offset);
                    if has_newline {
                        chains[idx].multiline = true;
                    }
                    idx
                } else {
                    chains.push(Chain {
                        colons: vec![colon_offset],
                        multiline: has_newline,
                    });
                    let idx = chains.len() - 1;
                    root_chain_idx = Some(idx);
                    idx
                };
                let _ = idx;
                depth += 1;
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
#[must_use]
pub fn is_ternary_continuation_indent(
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
    let cfg: vuff_config::VuffConfigFile = toml::from_str(src)?;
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
}
