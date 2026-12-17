//! Lint findings as text, JSON or SARIF 2.1.0.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf, MAIN_SEPARATOR};

use clap::ValueEnum;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::Serialize;
use vuff_linter::{Applicability, Finding, Severity};
use vuff_sv_ast::LineIndex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    /// One `path:line:column: rule: message` line for each finding.
    Text,
    /// One array of findings.
    Json,
    /// A SARIF 2.1.0 log, the format that code-scanning services read.
    Sarif,
}

pub struct FileReport {
    pub path: PathBuf,
    pub findings: Vec<LocatedFinding>,
}

pub struct LocatedFinding {
    finding: Finding,
    start: Position,
    end: Position,
    edits: Vec<LocatedEdit>,
}

/// Line and column in characters, both from 1.
#[derive(Debug, Clone, Copy, Serialize)]
struct Position {
    line: usize,
    column: usize,
}

#[derive(Debug, Clone, Serialize)]
struct LocatedEdit {
    start: Position,
    end: Position,
    replacement: String,
}

impl FileReport {
    pub fn new(path: &Path, src: &str, findings: Vec<Finding>) -> Self {
        let lines = LineIndex::new(src);
        let locate = |offset: usize| {
            let position = lines.position(src, offset);
            Position {
                line: position.line,
                column: position.column,
            }
        };
        let findings = findings
            .into_iter()
            .map(|finding| LocatedFinding {
                start: locate(finding.range.start),
                end: locate(finding.range.end),
                edits: finding
                    .fix
                    .iter()
                    .flat_map(|fix| &fix.edits)
                    .map(|edit| LocatedEdit {
                        start: locate(edit.range.start),
                        end: locate(edit.range.end),
                        replacement: edit.replacement.clone(),
                    })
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
        OutputFormat::Text => write_text(out, reports),
        OutputFormat::Json => write_json(out, &json_findings(reports)),
        OutputFormat::Sarif => write_json(out, &sarif_log(reports)),
    }
}

fn write_text(out: &mut impl Write, reports: &[FileReport]) -> io::Result<()> {
    for report in reports {
        for located in &report.findings {
            writeln!(
                out,
                "{}:{}:{}: {}: {}",
                report.path.display(),
                located.start.line,
                located.start.column,
                located.finding.rule,
                located.finding.message
            )?;
        }
    }
    Ok(())
}

fn write_json(out: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *out, value)?;
    writeln!(out)
}

#[derive(Serialize)]
struct JsonFinding<'a> {
    path: String,
    rule: &'a str,
    severity: &'static str,
    message: &'a str,
    reason: Option<&'a str>,
    start: Position,
    end: Position,
    fix: Option<JsonFix<'a>>,
}

#[derive(Serialize)]
struct JsonFix<'a> {
    title: &'static str,
    applicability: &'static str,
    edits: &'a [LocatedEdit],
}

fn json_findings(reports: &[FileReport]) -> Vec<JsonFinding<'_>> {
    reports
        .iter()
        .flat_map(|report| report.findings.iter().map(move |located| (report, located)))
        .map(|(report, located)| JsonFinding {
            path: report.path.display().to_string(),
            rule: &located.finding.rule,
            severity: severity_name(located.finding.severity),
            message: &located.finding.message,
            reason: located.finding.reason.as_deref(),
            start: located.start,
            end: located.end,
            fix: located.finding.fix.as_ref().map(|fix| JsonFix {
                title: fix.title,
                applicability: match fix.applicability {
                    Applicability::Safe => "safe",
                    Applicability::Unsafe => "unsafe",
                },
                edits: &located.edits,
            }),
        })
        .collect()
}

/// The names are the SARIF `level` values too.
fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    }
}

#[derive(Serialize)]
struct SarifLog<'a> {
    #[serde(rename = "$schema")]
    schema: &'static str,
    version: &'static str,
    runs: [SarifRun<'a>; 1],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifRun<'a> {
    tool: SarifTool<'a>,
    column_kind: &'static str,
    results: Vec<SarifResult<'a>>,
}

#[derive(Serialize)]
struct SarifTool<'a> {
    driver: SarifDriver<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifDriver<'a> {
    name: &'static str,
    version: &'static str,
    information_uri: &'static str,
    rules: Vec<SarifRule<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifRule<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    full_description: Option<SarifMessage<'a>>,
}

#[derive(Serialize)]
struct SarifMessage<'a> {
    text: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifResult<'a> {
    rule_id: &'a str,
    level: &'static str,
    message: SarifMessage<'a>,
    locations: [SarifLocation; 1],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifLocation {
    physical_location: SarifPhysicalLocation,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifPhysicalLocation {
    artifact_location: SarifArtifact,
    region: SarifRegion,
}

#[derive(Serialize)]
struct SarifArtifact {
    uri: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifRegion {
    start_line: usize,
    start_column: usize,
    end_line: usize,
    end_column: usize,
}

fn sarif_log(reports: &[FileReport]) -> SarifLog<'_> {
    let findings = || reports.iter().flat_map(|report| &report.findings);
    let reasons: BTreeMap<&str, Option<&str>> = findings()
        .map(|located| {
            let finding = &located.finding;
            (finding.rule.as_str(), finding.reason.as_deref())
        })
        .collect();
    SarifLog {
        schema: "https://json.schemastore.org/sarif-2.1.0.json",
        version: "2.1.0",
        runs: [SarifRun {
            tool: SarifTool {
                driver: SarifDriver {
                    name: "vuff",
                    version: env!("CARGO_PKG_VERSION"),
                    information_uri: env!("CARGO_PKG_REPOSITORY"),
                    rules: reasons
                        .into_iter()
                        .map(|(id, reason)| SarifRule {
                            id,
                            full_description: reason.map(|text| SarifMessage { text }),
                        })
                        .collect(),
                },
            },
            column_kind: "unicodeCodePoints",
            results: reports
                .iter()
                .flat_map(|report| {
                    let uri = sarif_uri(&report.path);
                    let located = report.findings.iter();
                    located.map(move |located| sarif_result(uri.clone(), located))
                })
                .collect(),
        }],
    }
}

fn sarif_result(uri: String, located: &LocatedFinding) -> SarifResult<'_> {
    SarifResult {
        rule_id: &located.finding.rule,
        level: severity_name(located.finding.severity),
        message: SarifMessage {
            text: &located.finding.message,
        },
        locations: [SarifLocation {
            physical_location: SarifPhysicalLocation {
                artifact_location: SarifArtifact { uri },
                region: SarifRegion {
                    start_line: located.start.line,
                    start_column: located.start.column,
                    end_line: located.end.line,
                    end_column: located.end.column,
                },
            },
        }],
    }
}

/// A relative URI reference for a relative path, as code-scanning services
/// expect.
fn sarif_uri(path: &Path) -> String {
    const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'/')
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');

    let path = path.strip_prefix(".").unwrap_or(path);
    let path = path.to_string_lossy().replace(MAIN_SEPARATOR, "/");
    let encoded = utf8_percent_encode(&path, ESCAPED).to_string();
    if Path::new(&path).is_absolute() {
        let root = if path.starts_with('/') { "" } else { "/" };
        format!("file://{root}{encoded}")
    } else {
        encoded
    }
}
