//! Lint findings as text, JSON or SARIF 2.1.0.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf, MAIN_SEPARATOR};

use clap::ValueEnum;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::{json, Value};
use vuff_linter::{Applicability, Finding, Severity};
use vuff_sv_ast::LineIndex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Text,
    Json,
    Sarif,
}

pub struct FileReport {
    pub path: PathBuf,
    pub findings: Vec<LocatedFinding>,
}

type Pos = (usize, usize);

pub struct LocatedFinding {
    finding: Finding,
    start: Pos,
    end: Pos,
    edits: Vec<(Pos, Pos, String)>,
}

impl FileReport {
    pub fn new(path: &Path, src: &str, findings: Vec<Finding>) -> Self {
        let lines = LineIndex::new(src);
        let loc = |offset: usize| {
            let p = lines.position(src, offset);
            (p.line, p.column)
        };
        let findings = findings
            .into_iter()
            .map(|finding| LocatedFinding {
                start: loc(finding.range.start),
                end: loc(finding.range.end),
                edits: finding
                    .fix
                    .iter()
                    .flat_map(|fix| &fix.edits)
                    .map(|e| (loc(e.range.start), loc(e.range.end), e.replacement.clone()))
                    .collect(),
                finding,
            })
            .collect();
        Self {
            path: path.to_path_buf(),
            findings,
        }
    }
}

pub fn write(out: &mut impl Write, format: OutputFormat, reports: &[FileReport]) -> io::Result<()> {
    match format {
        OutputFormat::Text => {
            for r in reports {
                for l in &r.findings {
                    writeln!(
                        out,
                        "{}:{}:{}: {}: {}",
                        r.path.display(),
                        l.start.0,
                        l.start.1,
                        l.finding.rule,
                        l.finding.message
                    )?;
                }
            }
            Ok(())
        }
        OutputFormat::Json => write_json(out, &json_findings(reports)),
        OutputFormat::Sarif => write_json(out, &sarif_log(reports)),
    }
}

fn write_json(out: &mut impl Write, value: &Value) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *out, value)?;
    writeln!(out)
}

fn severity_name(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
    }
}

fn pos_json((line, column): (usize, usize)) -> Value {
    json!({ "line": line, "column": column })
}

fn json_findings(reports: &[FileReport]) -> Value {
    let items: Vec<Value> = reports
        .iter()
        .flat_map(|r| {
            let path = r.path.display().to_string();
            r.findings.iter().map(move |l| {
                let fix = l.finding.fix.as_ref().map(|f| {
                    let edits: Vec<Value> = l
                        .edits
                        .iter()
                        .map(|(s, e, rep)| {
                            json!({ "start": pos_json(*s), "end": pos_json(*e), "replacement": rep })
                        })
                        .collect();
                    json!({
                        "title": f.title,
                        "applicability": match f.applicability {
                            Applicability::Safe => "safe",
                            Applicability::Unsafe => "unsafe",
                        },
                        "edits": edits,
                    })
                });
                json!({
                    "path": path,
                    "rule": l.finding.rule,
                    "severity": severity_name(l.finding.severity),
                    "message": l.finding.message,
                    "reason": l.finding.reason,
                    "start": pos_json(l.start),
                    "end": pos_json(l.end),
                    "fix": fix,
                })
            })
        })
        .collect();
    Value::Array(items)
}

fn sarif_log(reports: &[FileReport]) -> Value {
    let reasons: BTreeMap<&str, Option<&str>> = reports
        .iter()
        .flat_map(|r| &r.findings)
        .map(|l| (l.finding.rule.as_str(), l.finding.reason.as_deref()))
        .collect();
    let rules: Vec<Value> = reasons
        .into_iter()
        .map(|(id, reason)| match reason {
            Some(text) => json!({ "id": id, "fullDescription": { "text": text } }),
            None => json!({ "id": id }),
        })
        .collect();
    let results: Vec<Value> = reports
        .iter()
        .flat_map(|r| {
            let uri = sarif_uri(&r.path);
            r.findings.iter().map(move |l| {
                json!({
                    "ruleId": l.finding.rule,
                    "level": severity_name(l.finding.severity),
                    "message": { "text": l.finding.message },
                    "locations": [{
                        "physicalLocation": {
                            "artifactLocation": { "uri": uri },
                            "region": {
                                "startLine": l.start.0,
                                "startColumn": l.start.1,
                                "endLine": l.end.0,
                                "endColumn": l.end.1,
                            }
                        }
                    }]
                })
            })
        })
        .collect();
    json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "vuff",
                    "version": env!("CARGO_PKG_VERSION"),
                    "informationUri": env!("CARGO_PKG_REPOSITORY"),
                    "rules": rules,
                }
            },
            "columnKind": "unicodeCodePoints",
            "results": results,
        }]
    })
}

fn sarif_uri(path: &Path) -> String {
    const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'/')
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    let path = path
        .strip_prefix(".")
        .unwrap_or(path)
        .to_string_lossy()
        .replace(MAIN_SEPARATOR, "/");
    let encoded = utf8_percent_encode(&path, ESCAPED).to_string();
    if Path::new(&path).is_absolute() {
        let root = if path.starts_with('/') { "" } else { "/" };
        format!("file://{root}{encoded}")
    } else {
        encoded
    }
}
