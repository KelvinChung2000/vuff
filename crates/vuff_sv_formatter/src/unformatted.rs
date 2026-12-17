//! Regions between `// vuff: off` and `// vuff: on` keep the text of the
//! author. `// verilog_format: off` and `on` mark the same regions.

use std::ops::Range;

use crate::preservation::Lexemes;

const PREFIXES: [&str; 2] = ["vuff:", "verilog_format:"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Switch {
    Off,
    On,
}

fn switch(lexeme: &str) -> Option<Switch> {
    let comment = lexeme.strip_prefix("//")?.trim_start();
    let setting = PREFIXES
        .iter()
        .find_map(|prefix| comment.strip_prefix(prefix))?;
    match setting.split_whitespace().next()? {
        "off" => Some(Switch::Off),
        "on" => Some(Switch::On),
        _ => None,
    }
}

pub(crate) fn is_switch(comment: &str) -> bool {
    switch(comment).is_some()
}

/// From an `off` comment to the end of the next `on` comment, or to the
/// end of the text.
fn regions(text: &str) -> Vec<Range<usize>> {
    let mut regions = Vec::new();
    let mut open = None;
    for (offset, lexeme) in Lexemes::new(text) {
        match (switch(lexeme), open) {
            (Some(Switch::Off), None) => open = Some(offset),
            (Some(Switch::On), Some(start)) => {
                regions.push(start..offset + lexeme.len());
                open = None;
            }
            _ => {}
        }
    }
    regions.extend(open.map(|start| start..text.len()));
    regions
}

pub(crate) fn restore_regions(original: &str, formatted: String) -> String {
    let sources = regions(original);
    if sources.is_empty() {
        return formatted;
    }
    let mut restored = String::with_capacity(formatted.len());
    let mut end = 0;
    for (output, source) in regions(&formatted).into_iter().zip(sources) {
        restored.push_str(&formatted[end..output.start]);
        restored.push_str(&original[source]);
        end = output.end;
    }
    restored.push_str(&formatted[end..]);
    if !restored.ends_with('\n') {
        restored.push('\n');
    }
    restored
}
