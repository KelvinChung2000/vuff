//! The rule set, macros and include directories for one lint run.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use svlint::linter::Linter;
use vuff_config::{
    ConfigSource, MacroDefinition, PathFilter, ResolvedConfig, RuleSwitches, VerilogSection,
};
use vuff_sv_ast::{Define, DefineText, ParseInputs};

pub const DEFAULT_RULES: [&str; 13] = [
    "action_block_with_side_effect",
    "blocking_assignment_in_always_at_edge",
    "blocking_assignment_in_always_ff",
    "enum_with_type",
    "explicit_brackets_for_confusing_precedence",
    "function_same_as_system_function",
    "function_with_automatic",
    "general_always_level_sensitive",
    "interface_port_with_modport",
    "non_blocking_assignment_in_always_comb",
    "non_blocking_assignment_in_always_no_edge",
    "parameter_default_value",
    "procedural_continuous_assignment",
];

const RULE_SECTIONS: [&str; 2] = ["textrules", "syntaxrules"];
const SET_BY_VUFF: [&str; 3] = ["textwidth", "indent", "exclude_paths"];

struct BaseSvlint {
    table: toml::Table,
    known_rules: BTreeSet<String>,
}

fn base_svlint() -> &'static BaseSvlint {
    static CACHE: OnceLock<BaseSvlint> = OnceLock::new();
    CACHE.get_or_init(|| {
        let table = toml::Table::try_from(svlint::config::Config::new())
            .expect("svlint config is a TOML table");
        let known_rules = RULE_SECTIONS
            .iter()
            .filter_map(|s| table[*s].as_table())
            .flat_map(|r| r.keys().cloned())
            .collect();
        BaseSvlint { table, known_rules }
    })
}

#[derive(Debug, thiserror::Error)]
pub enum LintConfigError {
    #[error(transparent)]
    VuffConfig(#[from] vuff_config::ConfigError),
    #[error("unknown option `{0}` under [option]")]
    UnknownOption(String),
    #[error("invalid lint option under [option]")]
    InvalidOption(#[from] toml::de::Error),
    #[error("unknown lint rule `{0}`. `vuff config show` lists the active rules")]
    UnknownRule(String),
    #[error("cannot load the plugin {path}")]
    Plugin {
        path: PathBuf,
        source: libloading::Error,
    },
}

#[derive(Debug, Default, Clone)]
pub struct Overrides {
    pub select: Vec<String>,
    pub ignore: Vec<String>,
    pub include_paths: Vec<PathBuf>,
    pub defines: Vec<MacroDefinition>,
}

#[derive(Debug, Clone)]
pub struct LintSettings {
    pub exclude: PathFilter,
    pub enabled: bool,
    pub source: ConfigSource,
    rules: BTreeMap<&'static str, BTreeSet<String>>,
    config: svlint::config::Config,
    verilog: VerilogSection,
}

impl LintSettings {
    pub fn load(
        explicit: Option<&Path>,
        env_override: Option<&OsStr>,
        search_start: &Path,
        overrides: &Overrides,
    ) -> Result<Self, LintConfigError> {
        Self::resolve(
            vuff_config::load_config(explicit, env_override, search_start)?,
            overrides,
        )
    }

    /// Fast validation of rules and `[option]` keys without building a full `svlint::Config`.
    pub fn validate(config: &ResolvedConfig) -> Result<(), LintConfigError> {
        let base = base_svlint();
        if let Some(rule) = config.rules.keys().find(|r| !base.known_rules.contains(*r)) {
            return Err(LintConfigError::UnknownRule(rule.clone()));
        }
        let opts = base.table["option"].as_table().expect("option table");
        if !config.lint_options.is_empty() {
            let mut copy = opts.clone();
            set_options(&mut copy, config)?;
            let mut full = base.table.clone();
            full.insert("option".to_owned(), toml::Value::Table(copy));
            let _: svlint::config::Config = full.try_into()?;
        }
        Ok(())
    }

    pub fn resolve(config: ResolvedConfig, overrides: &Overrides) -> Result<Self, LintConfigError> {
        let base = base_svlint();
        let active = active_rules(&base.known_rules, &config.rules, overrides)?;
        let mut svlint_config = base.table.clone();
        let mut rules: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
        for section in RULE_SECTIONS {
            for (rule, enabled) in svlint_config[section].as_table_mut().expect("rule table") {
                let on = active.contains(rule);
                *enabled = toml::Value::Boolean(on);
                if on {
                    rules.entry(section).or_default().insert(rule.clone());
                }
            }
        }
        set_options(
            svlint_config["option"]
                .as_table_mut()
                .expect("option table"),
            &config,
        )?;
        let mut verilog = config.verilog;
        verilog
            .include_paths
            .extend_from_slice(&overrides.include_paths);
        verilog.defines.extend_from_slice(&overrides.defines);
        Ok(Self {
            exclude: config.exclude,
            enabled: config.linter,
            source: config.source,
            rules,
            config: svlint_config.try_into()?,
            verilog,
        })
    }

    pub fn rules(&self) -> impl Iterator<Item = (&str, &BTreeSet<String>)> {
        self.rules.iter().map(|(s, r)| (*s, r))
    }

    #[must_use]
    pub fn verilog(&self) -> &VerilogSection {
        &self.verilog
    }

    pub(crate) fn linter(&self) -> Result<Linter, LintConfigError> {
        let mut linter = Linter::new(self.config.clone());
        for path in &self.verilog.plugins {
            linter
                .load(path)
                .map_err(|source| LintConfigError::Plugin {
                    path: path.clone(),
                    source,
                })?;
        }
        Ok(linter)
    }

    pub(crate) fn parse_inputs(&self, path: &Path) -> ParseInputs {
        ParseInputs {
            defines: self
                .verilog
                .defines
                .iter()
                .map(|d| {
                    let text = d.text.clone().map(|t| DefineText::new(t, None));
                    (
                        d.name.clone(),
                        Some(Define::new(d.name.clone(), Vec::new(), text)),
                    )
                })
                .collect(),
            include_paths: path
                .parent()
                .map(Path::to_path_buf)
                .into_iter()
                .chain(self.verilog.include_paths.iter().cloned())
                .collect(),
        }
    }
}

fn active_rules(
    known: &BTreeSet<String>,
    switches: &RuleSwitches,
    overrides: &Overrides,
) -> Result<BTreeSet<String>, LintConfigError> {
    if let Some(rule) = switches
        .keys()
        .chain(&overrides.select)
        .chain(&overrides.ignore)
        .find(|r| !known.contains(*r))
    {
        return Err(LintConfigError::UnknownRule(rule.clone()));
    }
    let mut rules: BTreeSet<String> = if !overrides.select.is_empty() {
        overrides.select.iter().cloned().collect()
    } else if switches.values().any(|&on| on) {
        switches
            .iter()
            .filter(|&(_, &on)| on)
            .map(|(r, _)| r.clone())
            .collect()
    } else {
        DEFAULT_RULES
            .into_iter()
            .filter(|r| !switches.contains_key(*r))
            .map(str::to_owned)
            .collect()
    };
    for rule in &overrides.ignore {
        rules.remove(rule);
    }
    Ok(rules)
}

fn set_options(opts: &mut toml::Table, config: &ResolvedConfig) -> Result<(), LintConfigError> {
    for (k, v) in &config.lint_options {
        if SET_BY_VUFF.contains(&k.as_str()) || !opts.contains_key(k) {
            return Err(LintConfigError::UnknownOption(k.clone()));
        }
        opts.insert(k.clone(), v.clone());
    }
    opts.insert(
        "textwidth".to_owned(),
        toml::Value::Integer(i64::from(config.options.line_width)),
    );
    opts.insert(
        "indent".to_owned(),
        toml::Value::Integer(i64::from(config.options.indent_width)),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(src: &str, overrides: &Overrides) -> Result<LintSettings, LintConfigError> {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(vuff_config::CONFIG_FILE_NAME);
        std::fs::write(&path, src).unwrap();
        LintSettings::load(Some(&path), None, root.path(), overrides)
    }

    #[test]
    fn the_rule_set_follows_the_config_and_the_command_line() {
        let without = |rm: &str| {
            DEFAULT_RULES
                .into_iter()
                .filter(|r| *r != rm)
                .collect::<Vec<_>>()
        };
        for (src, select, ignore, expected) in [
            ("", vec![], vec![], DEFAULT_RULES.to_vec()),
            (
                "[option]\nline_width = 90",
                vec![],
                vec![],
                DEFAULT_RULES.to_vec(),
            ),
            (
                "[syntaxrules]\nenum_with_type = false",
                vec![],
                vec![],
                without("enum_with_type"),
            ),
            (
                "[syntaxrules]\ncase_default = true\nenum_with_type = false",
                vec![],
                vec![],
                vec!["case_default"],
            ),
            (
                "[rules]\ncase_default = true",
                vec![],
                vec![],
                vec!["case_default"],
            ),
            (
                "[textrules]\nstyle_textwidth = true",
                vec![],
                vec![],
                vec!["style_textwidth"],
            ),
            (
                "[syntaxrules]\ncase_default = true",
                vec!["enum_with_type", "eventlist_or"],
                vec!["eventlist_or"],
                vec!["enum_with_type"],
            ),
            (
                "",
                vec![],
                vec!["enum_with_type"],
                without("enum_with_type"),
            ),
        ] {
            let overrides = Overrides {
                select: select.into_iter().map(str::to_owned).collect(),
                ignore: ignore.into_iter().map(str::to_owned).collect(),
                ..Overrides::default()
            };
            let s = settings(src, &overrides).unwrap();
            let rules: Vec<&String> = s.rules().flat_map(|(_, r)| r).collect();
            assert_eq!(rules, expected, "{src}");
        }
    }

    #[test]
    fn unknown_names_are_rejected() {
        let select = Overrides {
            select: vec!["case_defalt".to_owned()],
            ..Overrides::default()
        };
        let ignore = Overrides {
            ignore: vec!["case_defalt".to_owned()],
            ..Overrides::default()
        };
        let none = Overrides::default();
        for (src, ov, msg) in [
            (
                "[syntaxrules]\ncase_defalt = false",
                &none,
                "unknown lint rule `case_defalt`",
            ),
            ("", &select, "unknown lint rule `case_defalt`"),
            ("", &ignore, "unknown lint rule `case_defalt`"),
            (
                "[option]\nline_widht = 1",
                &none,
                "unknown option `line_widht`",
            ),
            (
                "[option]\ntextwidth = 1",
                &none,
                "unknown option `textwidth`",
            ),
        ] {
            let err = settings(src, ov).unwrap_err().to_string();
            assert!(err.starts_with(msg), "{src}: {err}");
        }
    }

    #[test]
    fn shared_options_reach_svlint() {
        let s = settings(
            "[option]\nline_width = 120\nindent_width = 4\nprefix_input = \"in_\"\nlinter = false",
            &Overrides::default(),
        )
        .unwrap();
        assert_eq!(s.config.option.textwidth, 120);
        assert_eq!(s.config.option.indent, 4);
        assert_eq!(s.config.option.prefix_input, "in_");
        assert!(!s.enabled);
    }
}
