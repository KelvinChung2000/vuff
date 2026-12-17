//! Stand-in bodies for macros that the source calls but does not define.
//!
//! The grammar needs tokens for every call. The tokens around a call show
//! its syntactic role, and each role has a body that fits there. A wrong
//! role makes the parse fail, so it cannot change the output.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use sv_parser::{Define, DefineText, Defines, DirectiveKind, Error, PreprocessedText};

use crate::{preprocess, ParseInputs};

const STAND_IN_NAME: &str = "vuff_opaque_macro";
const MARKER_PREFIX: &str = "vuff_opaque_macro_";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    Items,
    Statement,
    Range,
    Digits,
    Name,
}

impl Role {
    const fn body(self) -> Option<&'static str> {
        match self {
            Self::Items => None,
            Self::Statement => Some(";"),
            Self::Range => Some("0:0"),
            Self::Digits => Some("0"),
            Self::Name => Some(STAND_IN_NAME),
        }
    }
}

#[derive(Debug, Default)]
struct UndefinedMacros {
    names: Vec<String>,
    without_arguments: HashSet<String>,
}

impl UndefinedMacros {
    /// Every macro that `source` calls, unless `source` defines it or
    /// tests it in a conditional directive. The preprocessor reports one
    /// undefined macro for each run, so this saves one run for each name.
    fn called_in(source: &str, known: &Defines) -> Self {
        let calls = macro_calls(source);
        let resolved: HashSet<&str> = calls
            .iter()
            .filter_map(|call| match call {
                MacroMention::DefinedOrTested(name) => Some(*name),
                MacroMention::Called { .. } => None,
            })
            .collect();
        let mut undefined = Self::default();
        let mut seen = HashSet::new();
        for call in calls {
            let MacroMention::Called {
                name,
                has_arguments,
            } = call
            else {
                continue;
            };
            if resolved.contains(name) || known.contains_key(name) {
                continue;
            }
            if seen.insert(name) {
                undefined.names.push(name.to_owned());
            }
            if !has_arguments {
                undefined.without_arguments.insert(name.to_owned());
            }
        }
        undefined
    }

    fn names_in(&self, marked: &str) -> Vec<String> {
        let used: HashSet<usize> = marked
            .split(MARKER_PREFIX)
            .skip(1)
            .filter_map(|rest| {
                let digits = rest.find(|c: char| !c.is_ascii_digit());
                rest[..digits.unwrap_or(rest.len())].parse().ok()
            })
            .collect();
        self.names
            .iter()
            .enumerate()
            .filter(|(marker, _)| used.contains(marker))
            .map(|(_, name)| name.clone())
            .collect()
    }

    fn define(&self, known: &Defines, body: impl Fn(usize) -> Option<String>) -> Defines {
        self.names
            .iter()
            .enumerate()
            .map(|(marker, name)| {
                let arguments = if self.without_arguments.contains(name) {
                    Vec::new()
                } else {
                    vec![(format!("{STAND_IN_NAME}_argument"), Some(String::new()))]
                };
                let text = body(marker).map(|body| DefineText::new(body, None));
                let define = Define::new(name.clone(), arguments, text);
                (name.clone(), Some(define))
            })
            .chain(known.clone())
            .collect()
    }

    fn has_arguments(&self, marker: usize) -> bool {
        !self.without_arguments.contains(&self.names[marker])
    }
}

pub(crate) struct StandIns {
    /// The caller's definitions and one for each undefined macro.
    pub(crate) defines: Defines,
    pub(crate) undefined_macros: Vec<String>,
}

pub(crate) fn stand_ins(
    source: &str,
    path: &Path,
    inputs: &ParseInputs,
) -> Result<StandIns, Error> {
    let resolves_includes = !inputs.include_paths.is_empty() && source.contains("`include");
    let mut undefined = if resolves_includes {
        UndefinedMacros::default()
    } else {
        UndefinedMacros::called_in(source, &inputs.defines)
    };
    let marked = loop {
        let markers = undefined.define(&inputs.defines, |marker| {
            Some(format!("{MARKER_PREFIX}{marker}"))
        });
        match preprocess(source, path, &markers, &inputs.include_paths, true) {
            Ok((text, _)) => break text,
            Err(Error::DefineNotFound(name)) => undefined.names.push(name),
            Err(Error::DefineNoArgs(name)) if undefined.names.contains(&name) => {
                undefined.without_arguments.insert(name);
            }
            Err(error) => return Err(error),
        }
    };
    let mut roles: BTreeMap<usize, Role> = BTreeMap::new();
    for (marker, role) in Scanner::new(&undefined, &lex(&without_directives(&marked))).roles() {
        roles
            .entry(marker)
            .and_modify(|known| *known = role.max(*known))
            .or_insert(role);
    }
    if roles.is_empty() {
        return Ok(StandIns {
            defines: inputs.defines.clone(),
            undefined_macros: undefined.names_in(marked.text()),
        });
    }
    let defines = undefined.define(&inputs.defines, |marker| {
        let role = roles.get(&marker).copied().unwrap_or(Role::Items);
        role.body().map(str::to_owned)
    });
    Ok(StandIns {
        defines,
        undefined_macros: undefined.names_in(marked.text()),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MacroMention<'a> {
    Called { name: &'a str, has_arguments: bool },
    DefinedOrTested(&'a str),
}

fn macro_calls(source: &str) -> Vec<MacroMention<'_>> {
    let mut mentions = Vec::new();
    let mut rest = source;
    while let Some(at) = rest.find(['`', '"', '/']) {
        rest = &rest[at..];
        let skipped = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            rest.find("*/").map_or(rest.len(), |end| end + "*/".len())
        } else if rest.starts_with('"') {
            string_len(rest)
        } else if rest.starts_with("``") || rest.starts_with("`\"") || rest.starts_with("`\\") {
            rest.chars().take(2).map(char::len_utf8).sum()
        } else if let Some(text) = rest.strip_prefix('`') {
            let name = leading_word(text);
            let tail = text[name.len()..].trim_start_matches([' ', '\t']);
            match name {
                "" => {}
                "define" | "undef" | "ifdef" | "ifndef" | "elsif" => {
                    mentions.push(MacroMention::DefinedOrTested(leading_word(tail)));
                }
                _ if is_directive(name) => {}
                _ => mentions.push(MacroMention::Called {
                    name,
                    has_arguments: tail.starts_with('('),
                }),
            }
            "`".len() + name.len()
        } else {
            "/".len()
        };
        rest = &rest[skipped..];
    }
    mentions
}

fn leading_word(text: &str) -> &str {
    let end = text.find(|c| !is_word_char(c)).unwrap_or(text.len());
    &text[..end]
}

fn is_directive(name: &str) -> bool {
    matches!(
        name,
        "__FILE__"
            | "__LINE__"
            | "begin_keywords"
            | "celldefine"
            | "default_nettype"
            | "else"
            | "end_keywords"
            | "endcelldefine"
            | "endif"
            | "include"
            | "line"
            | "nounconnected_drive"
            | "pragma"
            | "resetall"
            | "timescale"
            | "unconnected_drive"
            | "undefineall"
    )
}

fn without_directives(marked: &PreprocessedText) -> String {
    let mut text = String::new();
    let mut end_of_last = 0;
    for directive in marked.directives() {
        let Some(range) = directive.pp_range else {
            continue;
        };
        let leaves_code = matches!(
            directive.kind,
            DirectiveKind::IfdefChain | DirectiveKind::MacroUsage | DirectiveKind::PositionMacro
        );
        if leaves_code || range.begin < end_of_last {
            continue;
        }
        text.push_str(&marked.text()[end_of_last..range.begin]);
        text.push('\n');
        end_of_last = range.end;
    }
    text.push_str(&marked.text()[end_of_last..]);
    text
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lexeme<'a> {
    Word(&'a str),
    Literal,
    Symbol(char),
    Marker(usize),
    DigitsMarker(usize),
}

fn lex(text: &str) -> Vec<Lexeme<'_>> {
    let mut lexemes = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let len = match first {
            '"' => string_len(rest),
            '\\' => rest.find(char::is_whitespace).unwrap_or(rest.len()),
            c if is_word_char(c) => rest.find(|c| !is_word_char(c)).unwrap_or(rest.len()),
            c => c.len_utf8(),
        };
        let (lexeme, tail) = rest.split_at(len);
        rest = tail.trim_start();
        lexemes.push(match first {
            '"' => Lexeme::Literal,
            c if is_word_char(c) || c == '\\' => classify_word(lexeme),
            c => Lexeme::Symbol(c),
        });
    }
    lexemes
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

fn string_len(text: &str) -> usize {
    let mut escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return at + 1,
            _ => {}
        }
    }
    text.len()
}

fn classify_word(word: &str) -> Lexeme<'_> {
    let marker = word
        .split_once(MARKER_PREFIX)
        .and_then(|(base, index)| Some((base, index.parse().ok()?)));
    match marker {
        Some(("", index)) => Lexeme::Marker(index),
        Some((_, index)) => Lexeme::DigitsMarker(index),
        None if word.starts_with(|c: char| c.is_ascii_digit()) => Lexeme::Literal,
        None => Lexeme::Word(word),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Position {
    ItemStart,
    StatementStart,
    Operand,
    AfterOperand,
    BlockLabel,
}

#[derive(Debug)]
struct Scanner<'a> {
    undefined: &'a UndefinedMacros,
    lexemes: &'a [Lexeme<'a>],
    position: Position,
    after_closer: Vec<Position>,
    open_ternaries: usize,
}

impl<'a> Scanner<'a> {
    const fn new(undefined: &'a UndefinedMacros, lexemes: &'a [Lexeme<'a>]) -> Self {
        Self {
            undefined,
            lexemes,
            position: Position::ItemStart,
            after_closer: Vec::new(),
            open_ternaries: 0,
        }
    }

    fn roles(mut self) -> Vec<(usize, Role)> {
        let mut roles = Vec::new();
        for at in 0..self.lexemes.len() {
            match self.lexemes[at] {
                Lexeme::Marker(marker) => {
                    let role = self.role_at(at, marker);
                    roles.push((marker, role));
                    self.position = match role {
                        _ if self.position == Position::BlockLabel => Position::ItemStart,
                        Role::Items => self.position,
                        Role::Statement => Position::ItemStart,
                        Role::Range | Role::Digits | Role::Name => Position::AfterOperand,
                    };
                }
                Lexeme::DigitsMarker(marker) => {
                    roles.push((marker, Role::Digits));
                    self.position = Position::AfterOperand;
                }
                Lexeme::Literal => self.position = Position::AfterOperand,
                Lexeme::Word(word) => self.position = self.after_word(at, word),
                Lexeme::Symbol(symbol) => self.position = self.after_symbol(at, symbol),
            }
        }
        roles
    }

    fn before(&self, at: usize, distance: usize) -> Option<Lexeme<'a>> {
        Some(self.lexemes[at.checked_sub(distance)?])
    }

    fn role_at(&self, at: usize, marker: usize) -> Role {
        let next = self.lexemes.get(at + 1).copied();
        if self.before(at, 1) == Some(Lexeme::Symbol('[')) && next == Some(Lexeme::Symbol(']')) {
            return Role::Range;
        }
        match self.position {
            Position::AfterOperand => Role::Items,
            Position::BlockLabel => Role::Name,
            Position::Operand => match next {
                Some(Lexeme::Word(word)) if starts_declaration(word) => Role::Items,
                Some(Lexeme::Word(word))
                    if !is_infix_word(word)
                        && self.undefined.has_arguments(marker)
                        && matches!(self.before(at, 1), Some(Lexeme::Symbol(',' | '{'))) =>
                {
                    Role::Items
                }
                _ => Role::Name,
            },
            Position::ItemStart | Position::StatementStart => match next {
                Some(Lexeme::Symbol(';')) => Role::Items,
                Some(Lexeme::Symbol(symbol)) if continues_operand(symbol) => Role::Name,
                _ if self.position == Position::StatementStart => Role::Statement,
                _ if self.is_instance_type(at, marker) => Role::Name,
                _ => Role::Items,
            },
        }
    }

    fn is_instance_type(&self, at: usize, marker: usize) -> bool {
        let follows = self.lexemes.get(at + 1);
        let has_name_or_parameters = matches!(follows, Some(Lexeme::Word(_) | Lexeme::Symbol('#')));
        !self.undefined.has_arguments(marker)
            && has_name_or_parameters
            && self.lexemes.get(at + 2) == Some(&Lexeme::Symbol('('))
    }

    fn after_word(&self, at: usize, word: &str) -> Position {
        if self.position == Position::BlockLabel || delimits_block(word) {
            Position::ItemStart
        } else if word == "else" || self.before(at, 1) == Some(Lexeme::Symbol('@')) {
            Position::StatementStart
        } else if starts_declaration(word) || is_infix_word(word) || expects_operand(word) {
            Position::Operand
        } else {
            Position::AfterOperand
        }
    }

    fn after_symbol(&mut self, at: usize, symbol: char) -> Position {
        match symbol {
            ';' => {
                self.open_ternaries = 0;
                Position::ItemStart
            }
            '?' => {
                self.open_ternaries += 1;
                Position::Operand
            }
            ':' => self.after_colon(at),
            '(' | '[' => {
                self.after_closer.push(match self.before(at, 1) {
                    Some(Lexeme::Word(word)) if heads_statement(word) => Position::StatementStart,
                    Some(Lexeme::Word("case" | "casez" | "casex")) => Position::ItemStart,
                    Some(Lexeme::Symbol('@')) => Position::StatementStart,
                    _ => Position::AfterOperand,
                });
                Position::Operand
            }
            '{' => self.after_open_brace(at),
            ')' | ']' | '}' => self.after_closer.pop().unwrap_or(Position::AfterOperand),
            _ => Position::Operand,
        }
    }

    fn after_colon(&mut self, at: usize) -> Position {
        if matches!(self.before(at, 1), Some(Lexeme::Word(word)) if delimits_block(word)) {
            Position::BlockLabel
        } else if self.open_ternaries > 0 {
            self.open_ternaries -= 1;
            Position::Operand
        } else if self.after_closer.is_empty() {
            Position::StatementStart
        } else {
            Position::Operand
        }
    }

    fn after_open_brace(&mut self, at: usize) -> Position {
        let (inside, after) = match (self.before(at, 2), self.before(at, 1)) {
            (_, Some(Lexeme::Word("struct" | "union" | "packed" | "signed" | "unsigned"))) => {
                (Position::ItemStart, Position::Operand)
            }
            (Some(Lexeme::Word("constraint" | "coverpoint")), _)
            | (_, Some(Lexeme::Word("with" | "else"))) => {
                (Position::ItemStart, Position::ItemStart)
            }
            (_, Some(Lexeme::Symbol(')'))) if self.position == Position::StatementStart => {
                (Position::ItemStart, Position::ItemStart)
            }
            _ => (Position::Operand, Position::AfterOperand),
        };
        self.after_closer.push(after);
        inside
    }
}

const fn continues_operand(symbol: char) -> bool {
    !matches!(symbol, '(' | ')' | '}' | '#' | '@' | '$' | '\'' | '{')
}

fn delimits_block(word: &str) -> bool {
    word.starts_with("end")
        || matches!(
            word,
            "begin" | "fork" | "join" | "join_any" | "join_none" | "generate"
        )
}

fn heads_statement(word: &str) -> bool {
    matches!(
        word,
        "if" | "for" | "foreach" | "while" | "repeat" | "wait" | "iff"
    )
}

fn starts_declaration(word: &str) -> bool {
    matches!(
        word,
        "input" | "output" | "inout" | "ref" | "parameter" | "localparam" | "assign" | "typedef"
    )
}

fn is_infix_word(word: &str) -> bool {
    matches!(
        word,
        "inside"
            | "dist"
            | "with"
            | "matches"
            | "iff"
            | "or"
            | "and"
            | "intersect"
            | "throughout"
            | "within"
            | "until"
            | "implies"
    )
}

fn expects_operand(word: &str) -> bool {
    matches!(
        word,
        "automatic"
            | "bit"
            | "byte"
            | "class"
            | "const"
            | "disable"
            | "extends"
            | "force"
            | "function"
            | "import"
            | "int"
            | "integer"
            | "interface"
            | "local"
            | "logic"
            | "longint"
            | "module"
            | "negedge"
            | "new"
            | "not"
            | "package"
            | "posedge"
            | "program"
            | "protected"
            | "rand"
            | "randc"
            | "real"
            | "reg"
            | "release"
            | "return"
            | "shortint"
            | "signed"
            | "static"
            | "string"
            | "task"
            | "tri"
            | "type"
            | "unsigned"
            | "var"
            | "virtual"
            | "void"
            | "wire"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_scan_finds_every_undefined_macro() {
        for (source, names, without_arguments) in [
            ("`A `B(1) `A", vec!["A", "B"], vec!["A"]),
            ("`define A 1\n`A `B", vec!["B"], vec!["B"]),
            (
                "`ifdef A\n`A\n`elsif B\n`B\n`endif `C(x)",
                vec!["C"],
                vec![],
            ),
            ("`KNOWN `timescale 1ns/1ps\n`__LINE__", vec![], vec![]),
            ("// `A\n/* `B */ \"`C\" `D (x)", vec!["D"], vec![]),
        ] {
            let known = Defines::from([("KNOWN".to_owned(), None)]);
            let undefined = UndefinedMacros::called_in(source, &known);
            assert_eq!(undefined.names, names, "{source}");
            let expected = without_arguments.into_iter().map(str::to_owned).collect();
            assert_eq!(undefined.without_arguments, expected, "{source}");
        }
    }
}
