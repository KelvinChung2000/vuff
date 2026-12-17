//! The rule set, macros and include directories for one lint run.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use svlint::linter::Linter;
use vuff_config::{
    ConfigSource, MacroDefinition, PathFilter, ResolvedConfig, RuleSwitches, VerilogSection,
};
use vuff_sv_ast::{Define, DefineText, ParseInputs};

/// The rules that run when neither the config file nor the command line
/// names one. Each points at a probable bug, not at a style.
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

/// What the command line adds to `vuff.toml`.
#[derive(Debug, Default, Clone)]
pub struct Overrides {
    /// Replaces the rule set of the config file.
    pub select: Vec<String>,
    /// Removes rules from the set.
    pub ignore: Vec<String>,
    pub include_paths: Vec<PathBuf>,
    pub defines: Vec<MacroDefinition>,
}

#[derive(Debug, Clone)]
pub struct LintSettings {
    pub exclude: PathFilter,
    /// Whether the language server publishes lint findings.
    pub enabled: bool,
    pub source: ConfigSource,
    /// The active rules of `[textrules]` and `[syntaxrules]`.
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
        let config = vuff_config::load_config(explicit, env_override, search_start)?;
        Self::resolve(config, overrides)
    }

    /// Reject a rule or an `[option]` key that `svlint` does not have.
    pub fn resolve(config: ResolvedConfig, overrides: &Overrides) -> Result<Self, LintConfigError> {
        let mut svlint_config = toml::Table::try_from(svlint::config::Config::new())
            .expect("the svlint config is a TOML table");
        let active = active_rules(&known_rules(&svlint_config), &config.rules, overrides)?;
        let mut rules: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
        for section in RULE_SECTIONS {
            for (rule, enabled) in table_mut(&mut svlint_config, section) {
                let is_active = active.contains(rule);
                *enabled = toml::Value::Boolean(is_active);
                if is_active {
                    rules.entry(section).or_default().insert(rule.clone());
                }
            }
        }
        set_options(table_mut(&mut svlint_config, "option"), &config)?;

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

    /// The active rules by the `vuff.toml` section that switches them.
    pub fn rules(&self) -> impl Iterator<Item = (&str, &BTreeSet<String>)> {
        self.rules.iter().map(|(section, rules)| (*section, rules))
    }

    #[must_use]
    pub fn verilog(&self) -> &VerilogSection {
        &self.verilog
    }

    /// A linter with no state from an earlier file. `svlint` keeps the
    /// `/* svlint off */` switches and the rule state between files.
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

    /// The directory of `path` is searched before the configured ones.
    pub(crate) fn parse_inputs(&self, path: &Path) -> ParseInputs {
        ParseInputs {
            defines: self.verilog.defines.iter().map(define).collect(),
            include_paths: path
                .parent()
                .map(Path::to_path_buf)
                .into_iter()
                .chain(self.verilog.include_paths.iter().cloned())
                .collect(),
        }
    }
}

const RULE_SECTIONS: [&str; 2] = ["textrules", "syntaxrules"];

fn table_mut<'a>(config: &'a mut toml::Table, section: &str) -> &'a mut toml::Table {
    config[section]
        .as_table_mut()
        .expect("every svlint section is a table")
}

fn known_rules(svlint_config: &toml::Table) -> BTreeSet<String> {
    RULE_SECTIONS
        .iter()
        .filter_map(|section| svlint_config[*section].as_table())
        .flat_map(|rules| rules.keys().cloned())
        .collect()
}

/// A config file that turns a rule on lists the whole set. One that only
/// turns rules off removes them from [`DEFAULT_RULES`].
fn active_rules(
    known: &BTreeSet<String>,
    switches: &RuleSwitches,
    overrides: &Overrides,
) -> Result<BTreeSet<String>, LintConfigError> {
    let mut named = switches
        .keys()
        .chain(&overrides.select)
        .chain(&overrides.ignore);
    if let Some(rule) = named.find(|rule| !known.contains(*rule)) {
        return Err(LintConfigError::UnknownRule(rule.clone()));
    }
    let mut rules: BTreeSet<String> = if !overrides.select.is_empty() {
        overrides.select.iter().cloned().collect()
    } else if switches.values().any(|&on| on) {
        let on = switches.iter().filter(|(_, &on)| on);
        on.map(|(rule, _)| rule.clone()).collect()
    } else {
        let defaults = DEFAULT_RULES.map(str::to_owned).into_iter();
        defaults
            .filter(|rule| !switches.contains_key(rule))
            .collect()
    };
    for rule in &overrides.ignore {
        rules.remove(rule);
    }
    Ok(rules)
}

/// The names that `vuff` sets itself are rejected like unknown ones.
fn set_options(
    svlint_options: &mut toml::Table,
    config: &ResolvedConfig,
) -> Result<(), LintConfigError> {
    const SET_BY_VUFF: [&str; 3] = ["textwidth", "indent", "exclude_paths"];

    for (key, value) in &config.lint_options {
        if SET_BY_VUFF.contains(&key.as_str()) || !svlint_options.contains_key(key) {
            return Err(LintConfigError::UnknownOption(key.clone()));
        }
        svlint_options.insert(key.clone(), value.clone());
    }
    for (key, value) in [
        ("textwidth", i64::from(config.options.line_width)),
        ("indent", i64::from(config.options.indent_width)),
    ] {
        svlint_options.insert(key.to_owned(), toml::Value::Integer(value));
    }
    Ok(())
}

fn define(definition: &MacroDefinition) -> (String, Option<Define>) {
    let MacroDefinition { name, text } = definition;
    let text = text.clone().map(|text| DefineText::new(text, None));
    let define = Define::new(name.clone(), Vec::new(), text);
    (name.clone(), Some(define))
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
        let without = |removed: &str| -> Vec<&str> {
            let kept = DEFAULT_RULES.into_iter().filter(|rule| *rule != removed);
            kept.collect()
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
            let settings = settings(src, &overrides).unwrap();
            let rules: Vec<&String> = settings.rules().flat_map(|(_, rules)| rules).collect();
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
        for (src, overrides, message) in [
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
            let error = settings(src, overrides).unwrap_err().to_string();
            assert!(error.starts_with(message), "{src}: {error}");
        }
    }

    #[test]
    fn shared_options_reach_svlint() {
        let settings = settings(
            "[option]\nline_width = 120\nindent_width = 4\nprefix_input = \"in_\"\nlinter = false",
            &Overrides::default(),
        )
        .unwrap();
        assert_eq!(settings.config.option.textwidth, 120);
        assert_eq!(settings.config.option.indent, 4);
        assert_eq!(settings.config.option.prefix_input, "in_");
        assert!(!settings.enabled);
    }
}
