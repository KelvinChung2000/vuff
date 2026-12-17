//! `vuff.toml` loader: schema, defaults, and walk-up discovery.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf, MAIN_SEPARATOR};
use std::str::FromStr;

use regex::Regex;
use serde::Deserialize;

pub const CONFIG_FILE_NAME: &str = "vuff.toml";
pub type RuleSwitches = BTreeMap<String, bool>;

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

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VuffConfigFile {
    #[serde(default)]
    pub option: OptionSection,
    #[serde(default)]
    pub format: FormatSection,
    #[serde(default)]
    pub verilog: VerilogSection,
    #[serde(default)]
    pub textrules: RuleSwitches,
    #[serde(default, alias = "rules")]
    pub syntaxrules: RuleSwitches,
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct OptionSection {
    pub line_width: Option<u16>,
    pub indent_width: Option<u8>,
    pub indent_style: Option<IndentStyle>,
    pub exclude: Option<Vec<String>>,
    pub linter: Option<bool>,
    #[serde(flatten)]
    other: toml::Table,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerilogSection {
    #[serde(default)]
    pub include_paths: Vec<PathBuf>,
    #[serde(default)]
    pub defines: Vec<MacroDefinition>,
    #[serde(default)]
    pub plugins: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct MacroDefinition {
    pub name: String,
    pub text: Option<String>,
}

impl FromStr for MacroDefinition {
    type Err = ConfigError;

    fn from_str(definition: &str) -> Result<Self, Self::Err> {
        let (name, text) = definition
            .split_once('=')
            .map_or((definition, None), |(n, t)| (n, Some(t.to_owned())));
        let valid = !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit() || c == '$')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'));
        if !valid {
            return Err(ConfigError::InvalidMacro(definition.to_owned()));
        }
        Ok(Self {
            name: name.to_owned(),
            text,
        })
    }
}

impl fmt::Display for MacroDefinition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)?;
        if let Some(text) = &self.text {
            write!(f, "={text}")?;
        }
        Ok(())
    }
}

impl TryFrom<String> for MacroDefinition {
    type Error = ConfigError;
    fn try_from(definition: String) -> Result<Self, Self::Error> {
        definition.parse()
    }
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct FormatSection {
    pub begin_style: Option<BeginStyle>,
    pub wrap_default_nettype: Option<bool>,
    #[serde(flatten)]
    other: toml::Table,
}

#[derive(Debug, Clone, Copy)]
pub struct FormatOptions {
    pub line_width: u16,
    pub indent_width: u8,
    pub indent_style: IndentStyle,
    pub begin_style: BeginStyle,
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
    #[error("`{0}` does not define a macro. Write `NAME` or `NAME=text`")]
    InvalidMacro(String),
}

#[derive(Debug, Clone, Default)]
pub struct PathFilter {
    patterns: Vec<Regex>,
}

impl PathFilter {
    pub fn new(patterns: &[String]) -> Result<Self, ConfigError> {
        Ok(Self {
            patterns: patterns
                .iter()
                .map(|p| Regex::new(p))
                .collect::<Result<_, _>>()?,
        })
    }

    #[must_use]
    pub fn excludes(&self, path: &Path) -> bool {
        if self.patterns.is_empty() {
            return false;
        }
        let path = path
            .strip_prefix(".")
            .unwrap_or(path)
            .to_string_lossy()
            .replace(MAIN_SEPARATOR, "/");
        self.patterns.iter().any(|p| p.is_match(&path))
    }

    pub fn patterns(&self) -> impl Iterator<Item = &str> {
        self.patterns.iter().map(Regex::as_str)
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedConfig {
    pub options: FormatOptions,
    pub exclude: PathFilter,
    pub verilog: VerilogSection,
    pub rules: RuleSwitches,
    pub lint_options: toml::Table,
    pub linter: bool,
    pub source: ConfigSource,
}

#[derive(Debug, Clone)]
pub enum ConfigSource {
    Defaults,
    File(PathBuf),
}

pub fn find_config_file(start: &Path) -> Result<Option<PathBuf>, ConfigError> {
    Ok(search_directory(start)?
        .ancestors()
        .map(|a| a.join(CONFIG_FILE_NAME))
        .find(|p| p.is_file()))
}

fn search_directory(start: &Path) -> Result<PathBuf, ConfigError> {
    let dir = if start.is_dir() {
        start
    } else {
        start
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    };
    dir.canonicalize()
        .map_err(|reason| ConfigError::SearchStart {
            directory: dir.to_path_buf(),
            reason,
        })
}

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

pub fn load_config(
    explicit: Option<&Path>,
    env_override: Option<&OsStr>,
    search_start: &Path,
) -> Result<ResolvedConfig, ConfigError> {
    let source = resolve_source(explicit, env_override, search_start)?;
    let (file, dir) = match &source {
        ConfigSource::Defaults => (VuffConfigFile::default(), PathBuf::new()),
        ConfigSource::File(path) => (
            parse_config(&std::fs::read_to_string(path)?)?,
            path.parent().map(Path::to_path_buf).unwrap_or_default(),
        ),
    };
    let options = FormatOptions::resolve(&file.option, &file.format);
    let mut rules = file.textrules;
    rules.extend(file.syntaxrules);
    let resolve_paths = |ps: Vec<PathBuf>| ps.iter().map(|p| dir.join(p)).collect();
    Ok(ResolvedConfig {
        options,
        exclude: PathFilter::new(file.option.exclude.as_deref().unwrap_or_default())?,
        verilog: VerilogSection {
            include_paths: resolve_paths(file.verilog.include_paths),
            defines: file.verilog.defines,
            plugins: resolve_paths(file.verilog.plugins),
        },
        rules,
        lint_options: file.option.other,
        linter: file.option.linter.unwrap_or(true),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_of_the_linter_are_accepted() {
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
    fn unknown_sections_are_rejected() {
        for section in ["lint", "formatter", "verilog.include"] {
            assert!(
                parse_config(&format!("[{section}]\n")).is_err(),
                "{section}"
            );
        }
    }

    #[test]
    fn macro_definitions_need_a_name() {
        for (definition, expected) in [
            ("SYNTHESIS", Some(("SYNTHESIS", None))),
            ("WIDTH=8", Some(("WIDTH", Some("8")))),
            ("EXPR=a==b", Some(("EXPR", Some("a==b")))),
            ("EMPTY=", Some(("EMPTY", Some("")))),
            ("=8", None),
            ("8BIT", None),
            ("A B", None),
        ] {
            let parsed = definition.parse::<MacroDefinition>().ok();
            let parsed = parsed
                .as_ref()
                .map(|d| (d.name.as_str(), d.text.as_deref()));
            assert_eq!(parsed, expected, "{definition}");
        }
    }

    #[test]
    fn verilog_paths_start_at_the_config_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(CONFIG_FILE_NAME);
        let absolute = root.path().join("absolute");
        let text = format!(
            "[verilog]\ninclude_paths = ['include', '{}']\nplugins = ['lib/extra.so']\n",
            absolute.display()
        );
        std::fs::write(&path, text).unwrap();
        let verilog = load_config(Some(&path), None, root.path()).unwrap().verilog;
        assert_eq!(
            verilog.include_paths,
            [root.path().join("include"), absolute]
        );
        assert_eq!(verilog.plugins, [root.path().join("lib/extra.so")]);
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
        assert_eq!(
            FormatOptions::resolve(&cfg.option, &cfg.format).line_width,
            100
        );
    }

    #[test]
    fn shared_options_apply_to_formatting() {
        let src = "[option]\nline_width = 88\nindent_width = 4\nindent_style = \"tabs\"\n";
        let cfg: VuffConfigFile = toml::from_str(src).unwrap();
        let opts = FormatOptions::resolve(&cfg.option, &cfg.format);
        assert_eq!(opts.line_width, 88);
        assert_eq!(opts.indent_width, 4);
        assert_eq!(opts.indent_style, IndentStyle::Tabs);
    }

    #[test]
    fn shared_options_are_not_allowed_in_format_section() {
        let src = "[option]\nline_width = 88\n[format]\nline_width = 120\n";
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
        assert_eq!(
            find_config_file(&nested).unwrap().unwrap(),
            root.path().canonicalize().unwrap().join(CONFIG_FILE_NAME)
        );
        assert_eq!(
            load_config(None, None, &nested).unwrap().options.line_width,
            77
        );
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
        let other = root.path().join("other.toml");
        std::fs::write(&other, "[option]\nline_width = 200\n").unwrap();
        assert_eq!(
            load_config(Some(&other), None, root.path())
                .unwrap()
                .options
                .line_width,
            200
        );
    }

    #[test]
    fn missing_explicit_errors() {
        assert!(matches!(
            load_config(
                Some(Path::new("/does/not/exist.toml")),
                None,
                Path::new(".")
            ),
            Err(ConfigError::NotFound(_))
        ));
    }

    #[test]
    fn defaults_when_no_file() {
        let root = tempfile::tempdir().unwrap();
        let r = load_config(None, None, root.path()).unwrap();
        assert!(matches!(r.source, ConfigSource::Defaults));
        assert_eq!(r.options.line_width, 100);
    }
}
