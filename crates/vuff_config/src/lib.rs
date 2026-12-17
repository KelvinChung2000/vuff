//! `vuff.toml` loader with shared `[option]` settings and a `[format]` section.

use std::ffi::OsStr;
use std::path::{Path, PathBuf, MAIN_SEPARATOR};

use regex::Regex;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IndentStyle {
    Spaces,
    Tabs,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BeginStyle {
    #[serde(alias = "k_and_r", alias = "knr")]
    KAndR,
    Allman,
}

pub const CONFIG_FILE_NAME: &str = "vuff.toml";

/// Raw on-disk shape of `vuff.toml`. Unknown sections (`[textrules]`,
/// `[syntaxrules]`) are captured into `_other` so they do not break
/// deserialization.
#[derive(Debug, Default, Deserialize)]
pub struct VuffConfigFile {
    #[serde(default)]
    pub option: OptionSection,
    #[serde(default)]
    pub format: FormatSection,
    #[serde(flatten)]
    #[allow(dead_code)]
    _other: toml::Table,
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct OptionSection {
    pub line_width: Option<u16>,
    pub indent_width: Option<u8>,
    pub indent_style: Option<IndentStyle>,
    /// Regular expressions matched against each path as the user gave it,
    /// with `/` separators and without a leading `./`.
    /// `vuff format` and `vuff lint` both skip a file that matches one.
    pub exclude: Option<Vec<String>>,
    #[serde(flatten)]
    other: toml::Table,
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct FormatSection {
    pub begin_style: Option<BeginStyle>,
    pub wrap_default_nettype: Option<bool>,
    #[serde(flatten)]
    other: toml::Table,
}

/// Resolved options — every field defaulted, ready for the formatter to read.
#[derive(Debug, Clone, Copy)]
pub struct FormatOptions {
    pub line_width: u16,
    pub indent_width: u8,
    pub indent_style: IndentStyle,
    pub begin_style: BeginStyle,
    /// When true, every `module … endmodule` gets wrapped with
    /// `` `default_nettype none `` above and `` `default_nettype wire ``
    /// below. Idempotent: if the directives are already present the
    /// wrap is skipped.
    pub wrap_default_nettype: bool,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            line_width: 100,
            indent_width: 2,
            indent_style: IndentStyle::Spaces,
            begin_style: BeginStyle::KAndR,
            wrap_default_nettype: false,
        }
    }
}

impl FormatOptions {
    #[must_use]
    pub fn resolve(option: &OptionSection, format: &FormatSection) -> Self {
        let d = Self::default();
        Self {
            line_width: option.line_width.unwrap_or(d.line_width),
            indent_width: option.indent_width.unwrap_or(d.indent_width),
            indent_style: option.indent_style.unwrap_or(d.indent_style),
            begin_style: format.begin_style.unwrap_or(d.begin_style),
            wrap_default_nettype: format
                .wrap_default_nettype
                .unwrap_or(d.wrap_default_nettype),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error("config file not found: {0}")]
    NotFound(PathBuf),
    #[error("cannot search for vuff.toml from {directory}: {reason}")]
    SearchStart {
        directory: PathBuf,
        reason: std::io::Error,
    },
    #[error("shared option `{0}` must be set under [option], not [format]")]
    SharedOptionInFormat(String),
    #[error("unknown option `{0}` under [format]")]
    UnknownFormatOption(String),
    #[error("invalid `exclude` pattern")]
    InvalidExclude(#[from] regex::Error),
}

/// The files that `[option].exclude` removes from a run.
#[derive(Debug, Clone, Default)]
pub struct PathFilter {
    patterns: Vec<Regex>,
}

impl PathFilter {
    pub fn new(patterns: &[String]) -> Result<Self, ConfigError> {
        let patterns = patterns
            .iter()
            .map(|pattern| Regex::new(pattern))
            .collect::<Result<_, _>>()?;
        Ok(Self { patterns })
    }

    #[must_use]
    pub fn excludes(&self, path: &Path) -> bool {
        let path = path.strip_prefix(".").unwrap_or(path);
        let path = path.to_string_lossy().replace(MAIN_SEPARATOR, "/");
        self.patterns.iter().any(|pattern| pattern.is_match(&path))
    }

    pub fn patterns(&self) -> impl Iterator<Item = &str> {
        self.patterns.iter().map(Regex::as_str)
    }
}

/// Resolved view of a config load — the options plus where they came from.
#[derive(Debug, Clone)]
pub struct ResolvedConfig {
    pub options: FormatOptions,
    pub exclude: PathFilter,
    /// `[option]` keys that only the linter can recognise.
    pub lint_options: Vec<String>,
    pub source: ConfigSource,
}

#[derive(Debug, Clone)]
pub enum ConfigSource {
    Defaults,
    File(PathBuf),
}

/// Walk up from `start` looking for `vuff.toml`. If `start` is not a
/// directory, the search begins in its parent directory.
pub fn find_config_file(start: &Path) -> Result<Option<PathBuf>, ConfigError> {
    Ok(search_directory(start)?
        .ancestors()
        .map(|ancestor| ancestor.join(CONFIG_FILE_NAME))
        .find(|candidate| candidate.is_file()))
}

fn search_directory(start: &Path) -> Result<PathBuf, ConfigError> {
    let directory = if start.is_dir() {
        start
    } else {
        match start.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        }
    };
    directory
        .canonicalize()
        .map_err(|reason| ConfigError::SearchStart {
            directory: directory.to_path_buf(),
            reason,
        })
}

/// Decide which config file applies.
///
/// Order: explicit `--config` > `VUFF_CONFIG` env > walk-up discovery > defaults.
/// `search_start` is where walk-up begins (an input path, or the cwd).
pub fn resolve_source(
    explicit: Option<&Path>,
    env_override: Option<&OsStr>,
    search_start: &Path,
) -> Result<ConfigSource, ConfigError> {
    if let Some(path) = explicit.or(env_override.map(Path::new)) {
        return if path.is_file() {
            Ok(ConfigSource::File(path.to_path_buf()))
        } else {
            Err(ConfigError::NotFound(path.to_path_buf()))
        };
    }
    Ok(find_config_file(search_start)?.map_or(ConfigSource::Defaults, ConfigSource::File))
}

/// Parse and validate the text of a `vuff.toml`.
pub fn parse_config(src: &str) -> Result<VuffConfigFile, ConfigError> {
    let cfg: VuffConfigFile = toml::from_str(src)?;
    if let Some(key) = cfg.format.other.keys().next() {
        let key = key.clone();
        return Err(match key.as_str() {
            "line_width" | "indent_width" | "indent_style" => {
                ConfigError::SharedOptionInFormat(key)
            }
            _ => ConfigError::UnknownFormatOption(key),
        });
    }
    Ok(cfg)
}

/// Load the formatter options from the file that [`resolve_source`] picks.
pub fn load_config(
    explicit: Option<&Path>,
    env_override: Option<&OsStr>,
    search_start: &Path,
) -> Result<ResolvedConfig, ConfigError> {
    let source = resolve_source(explicit, env_override, search_start)?;
    let (options, exclude, lint_options) = match &source {
        ConfigSource::Defaults => (FormatOptions::default(), PathFilter::default(), Vec::new()),
        ConfigSource::File(path) => {
            let cfg = parse_config(&std::fs::read_to_string(path)?)?;
            (
                FormatOptions::resolve(&cfg.option, &cfg.format),
                PathFilter::new(cfg.option.exclude.as_deref().unwrap_or_default())?,
                cfg.option.other.keys().cloned().collect(),
            )
        }
    };
    Ok(ResolvedConfig {
        options,
        exclude,
        lint_options,
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tolerates_unknown_sections() {
        let src = r#"
            [option]
            exclude = ["a"]
            line_width = 120
            indent_style = "tabs"

            [textrules]
            style_textwidth = true

            [format]
            begin_style = "allman"
        "#;
        let cfg = parse_config(src).unwrap();
        let opts = FormatOptions::resolve(&cfg.option, &cfg.format);
        assert_eq!(opts.line_width, 120);
        assert_eq!(opts.indent_style, IndentStyle::Tabs);
        assert_eq!(opts.begin_style, BeginStyle::Allman);
    }

    #[test]
    fn unknown_format_options_are_rejected() {
        assert!(matches!(
            parse_config("[format]\nbegin_stile = \"allman\""),
            Err(ConfigError::UnknownFormatOption(key)) if key == "begin_stile"
        ));
    }

    #[test]
    fn exclude_matches_paths_without_the_current_directory() {
        let filter = PathFilter::new(&["^vendor/".to_owned(), r"_gen\.sv$".to_owned()]).unwrap();
        for (path, excluded) in [
            ("vendor/a.sv", true),
            ("./vendor/a.sv", true),
            ("rtl/vendor/a.sv", false),
            ("rtl/regs_gen.sv", true),
            ("rtl/top.sv", false),
        ] {
            assert_eq!(filter.excludes(Path::new(path)), excluded, "{path}");
        }
        assert!(PathFilter::new(&["(".to_owned()]).is_err());
    }

    #[test]
    fn defaults_when_empty() {
        let cfg: VuffConfigFile = toml::from_str("").unwrap();
        let opts = FormatOptions::resolve(&cfg.option, &cfg.format);
        assert_eq!(opts.line_width, 100);
    }

    #[test]
    fn shared_options_apply_to_formatting() {
        let src = r#"
            [option]
            line_width = 88
            indent_width = 4
            indent_style = "tabs"
        "#;
        let cfg: VuffConfigFile = toml::from_str(src).unwrap();
        let opts = FormatOptions::resolve(&cfg.option, &cfg.format);
        assert_eq!(opts.line_width, 88);
        assert_eq!(opts.indent_width, 4);
        assert_eq!(opts.indent_style, IndentStyle::Tabs);
    }

    #[test]
    fn shared_options_are_not_allowed_in_format_section() {
        let src = r#"
            [option]
            line_width = 88
            indent_width = 4
            indent_style = "tabs"

            [format]
            line_width = 120
        "#;
        assert!(matches!(
            parse_config(src),
            Err(ConfigError::SharedOptionInFormat(key)) if key == "line_width"
        ));
    }

    #[test]
    fn walk_up_discovery_finds_nearest() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("a").join("b");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(
            root.path().join(CONFIG_FILE_NAME),
            "[option]\nline_width = 77\n",
        )
        .unwrap();
        let found = find_config_file(&nested).unwrap().unwrap();
        assert_eq!(
            found,
            root.path().canonicalize().unwrap().join(CONFIG_FILE_NAME)
        );
        let resolved = load_config(None, None, &nested).unwrap();
        assert_eq!(resolved.options.line_width, 77);
    }

    #[test]
    fn search_starts_in_an_absolute_directory() {
        let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
        for (start, expected) in [
            (".", cwd.clone()),
            ("not_created.sv", cwd.clone()),
            ("src", cwd.join("src")),
            ("src/lib.rs", cwd.join("src")),
            ("src/../not_created.sv", cwd.clone()),
        ] {
            assert_eq!(
                search_directory(Path::new(start)).unwrap(),
                expected,
                "start: {start}"
            );
        }
    }

    #[test]
    fn explicit_path_wins_over_walk_up() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join(CONFIG_FILE_NAME),
            "[option]\nline_width = 50\n",
        )
        .unwrap();
        let override_file = root.path().join("other.toml");
        std::fs::write(&override_file, "[option]\nline_width = 200\n").unwrap();
        let r = load_config(Some(&override_file), None, root.path()).unwrap();
        assert_eq!(r.options.line_width, 200);
    }

    #[test]
    fn missing_explicit_errors() {
        let r = load_config(
            Some(std::path::Path::new("/does/not/exist.toml")),
            None,
            std::path::Path::new("."),
        );
        assert!(matches!(r, Err(ConfigError::NotFound(_))));
    }

    #[test]
    fn defaults_when_no_file() {
        let root = tempfile::tempdir().unwrap();
        let r = load_config(None, None, root.path()).unwrap();
        assert!(matches!(r.source, ConfigSource::Defaults));
        assert_eq!(r.options.line_width, 100);
    }
}
