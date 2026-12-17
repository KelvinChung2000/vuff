//! Stand-in bodies for macros that the source calls but does not define.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use sv_parser::{Define, DefineText, Defines, DirectiveKind, Error, PreprocessedText};

use crate::{preprocess, ParseInputs};

const STAND_IN_NAME: &str = "vuff_opaque_macro";
const MARKER_PREFIX: &str = "vuff_opaque_macro_";

const DIRECTIVES: &str = "__FILE__ __LINE__ begin_keywords celldefine default_nettype else \
    end_keywords endcelldefine endif include line nounconnected_drive pragma resetall timescale \
    unconnected_drive undefineall";
const DECL_STARTS: &str = "input output inout ref parameter localparam assign typedef";
const INFIX_WORDS: &str =
    "inside dist with matches iff or and intersect throughout within until implies";
const EXPECTS_OPERAND: &str = "automatic bit byte class const disable extends force function \
    import int integer interface local logic longint module negedge new not package posedge \
    program protected rand randc real reg release return shortint signed static string task tri \
    type unsigned var virtual void wire";

fn in_words(list: &str, w: &str) -> bool {
    list.split(' ').any(|x| x == w)
}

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
    fn called_in(source: &str, known: &Defines) -> Self {
        let calls = macro_calls(source);
        let resolved: HashSet<&str> = calls
            .iter()
            .filter_map(|&(name, kind)| (kind == 2).then_some(name))
            .collect();
        let mut out = Self::default();
        let mut seen = HashSet::new();
        for (name, kind) in calls {
            if kind == 2 || resolved.contains(name) || known.contains_key(name) {
                continue;
            }
            if seen.insert(name) {
                out.names.push(name.to_owned());
            }
            if kind == 0 {
                out.without_arguments.insert(name.to_owned());
            }
        }
        out
    }

    fn names_in(&self, marked: &str) -> Vec<String> {
        let used: HashSet<usize> = marked
            .split(MARKER_PREFIX)
            .skip(1)
            .filter_map(|rest| {
                let end = rest
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(rest.len());
                rest[..end].parse().ok()
            })
            .collect();
        self.names
            .iter()
            .enumerate()
            .filter(|(i, _)| used.contains(i))
            .map(|(_, n)| n.clone())
            .collect()
    }

    fn define(&self, known: &Defines, body: impl Fn(usize) -> Option<String>) -> Defines {
        self.names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let args = if self.without_arguments.contains(name) {
                    Vec::new()
                } else {
                    vec![(format!("{STAND_IN_NAME}_argument"), Some(String::new()))]
                };
                let text = body(i).map(|b| DefineText::new(b, None));
                (name.clone(), Some(Define::new(name.clone(), args, text)))
            })
            .chain(known.clone())
            .collect()
    }

    fn has_args(&self, marker: usize) -> bool {
        !self.without_arguments.contains(&self.names[marker])
    }
}

pub(crate) struct StandIns {
    pub(crate) defines: Defines,
    pub(crate) undefined_macros: Vec<String>,
}

pub(crate) fn stand_ins(
    source: &str,
    path: &Path,
    inputs: &ParseInputs,
) -> Result<StandIns, Error> {
    let mut undef = if !inputs.include_paths.is_empty() && source.contains("`include") {
        UndefinedMacros::default()
    } else {
        UndefinedMacros::called_in(source, &inputs.defines)
    };
    let marked = loop {
        let markers = undef.define(&inputs.defines, |i| Some(format!("{MARKER_PREFIX}{i}")));
        match preprocess(source, path, &markers, &inputs.include_paths, true) {
            Ok((text, _)) => break text,
            Err(Error::DefineNotFound(name)) => undef.names.push(name),
            Err(Error::DefineNoArgs(name)) if undef.names.contains(&name) => {
                undef.without_arguments.insert(name);
            }
            Err(error) => return Err(error),
        }
    };
    let mut roles: BTreeMap<usize, Role> = BTreeMap::new();
    for (m, r) in scan_roles(&undef, &lex(&without_directives(&marked))) {
        roles.entry(m).and_modify(|k| *k = r.max(*k)).or_insert(r);
    }
    let defines = if roles.is_empty() {
        inputs.defines.clone()
    } else {
        undef.define(&inputs.defines, |i| {
            roles
                .get(&i)
                .copied()
                .unwrap_or(Role::Items)
                .body()
                .map(str::to_owned)
        })
    };
    Ok(StandIns {
        defines,
        undefined_macros: undef.names_in(marked.text()),
    })
}

/// Returns `(name, kind)`: 0 = called no args, 1 = called with args, 2 = defined/tested.
fn macro_calls(source: &str) -> Vec<(&str, u8)> {
    let mut mentions = Vec::new();
    let mut rest = source;
    while let Some(at) = rest.find(['`', '"', '/']) {
        rest = &rest[at..];
        let skipped = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            rest.find("*/").map_or(rest.len(), |e| e + 2)
        } else if rest.starts_with('"') {
            string_len(rest)
        } else if rest.starts_with("``") || rest.starts_with("`\"") || rest.starts_with("`\\") {
            2
        } else if let Some(text) = rest.strip_prefix('`') {
            let name = leading_word(text);
            let tail = text[name.len()..].trim_start_matches([' ', '\t']);
            match name {
                "" => {}
                "define" | "undef" | "ifdef" | "ifndef" | "elsif" => {
                    mentions.push((leading_word(tail), 2));
                }
                _ if in_words(DIRECTIVES, name) => {}
                _ => mentions.push((name, u8::from(tail.starts_with('(')))),
            }
            1 + name.len()
        } else {
            1
        };
        rest = &rest[skipped..];
    }
    mentions
}

fn leading_word(text: &str) -> &str {
    &text[..text.find(|c| !is_word_char(c)).unwrap_or(text.len())]
}

fn without_directives(marked: &PreprocessedText) -> String {
    let mut out = String::with_capacity(marked.text().len());
    let mut last = 0;
    for d in marked.directives() {
        let Some(r) = d.pp_range else { continue };
        let keep = matches!(
            d.kind,
            DirectiveKind::IfdefChain | DirectiveKind::MacroUsage | DirectiveKind::PositionMacro
        );
        if !keep && r.begin >= last {
            out.push_str(&marked.text()[last..r.begin]);
            out.push('\n');
            last = r.end;
        }
    }
    out.push_str(&marked.text()[last..]);
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lex<'a> {
    Word(&'a str),
    Lit,
    Sym(char),
    Marker(usize),
    DigitsMarker(usize),
}

fn lex(text: &str) -> Vec<Lex<'_>> {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let len = match first {
            '"' => string_len(rest),
            '\\' => rest.find(char::is_whitespace).unwrap_or(rest.len()),
            c if is_word_char(c) => rest.find(|c| !is_word_char(c)).unwrap_or(rest.len()),
            c => c.len_utf8(),
        };
        let (tok, tail) = rest.split_at(len);
        rest = tail.trim_start();
        out.push(match first {
            '"' => Lex::Lit,
            c if is_word_char(c) || c == '\\' => match tok
                .split_once(MARKER_PREFIX)
                .and_then(|(b, idx)| Some((b, idx.parse().ok()?)))
            {
                Some(("", idx)) => Lex::Marker(idx),
                Some((_, idx)) => Lex::DigitsMarker(idx),
                None if tok.as_bytes()[0].is_ascii_digit() => Lex::Lit,
                None => Lex::Word(tok),
            },
            c => Lex::Sym(c),
        });
    }
    out
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

fn string_len(text: &str) -> usize {
    let mut esc = false;
    for (at, c) in text.char_indices().skip(1) {
        if esc {
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == '"' {
            return at + 1;
        }
    }
    text.len()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pos {
    ItemStart,
    StmtStart,
    Operand,
    AfterOperand,
    BlockLabel,
}

fn delimits_block(w: &str) -> bool {
    w.starts_with("end")
        || matches!(
            w,
            "begin" | "fork" | "join" | "join_any" | "join_none" | "generate"
        )
}

#[allow(clippy::too_many_lines)]
fn scan_roles(undef: &UndefinedMacros, lexes: &[Lex<'_>]) -> Vec<(usize, Role)> {
    let (mut pos, mut after_closer, mut open_ternaries) = (Pos::ItemStart, Vec::new(), 0usize);
    let mut roles = Vec::new();
    let before = |at: usize, d: usize| at.checked_sub(d).map(|i| lexes[i]);

    for (at, &tok) in lexes.iter().enumerate() {
        let next = lexes.get(at + 1).copied();
        pos = match tok {
            Lex::Marker(m) => {
                let role = if before(at, 1) == Some(Lex::Sym('[')) && next == Some(Lex::Sym(']')) {
                    Role::Range
                } else {
                    match pos {
                        Pos::AfterOperand => Role::Items,
                        Pos::BlockLabel => Role::Name,
                        Pos::Operand => match next {
                            Some(Lex::Word(w)) if in_words(DECL_STARTS, w) => Role::Items,
                            Some(Lex::Word(w))
                                if !in_words(INFIX_WORDS, w)
                                    && undef.has_args(m)
                                    && matches!(before(at, 1), Some(Lex::Sym(',' | '{'))) =>
                            {
                                Role::Items
                            }
                            _ => Role::Name,
                        },
                        Pos::ItemStart | Pos::StmtStart => match next {
                            Some(Lex::Sym(';')) => Role::Items,
                            Some(Lex::Sym(s))
                                if !matches!(s, '(' | ')' | '}' | '#' | '@' | '$' | '\'' | '{') =>
                            {
                                Role::Name
                            }
                            _ if pos == Pos::StmtStart => Role::Statement,
                            _ if !undef.has_args(m)
                                && matches!(next, Some(Lex::Word(_) | Lex::Sym('#')))
                                && lexes.get(at + 2) == Some(&Lex::Sym('(')) =>
                            {
                                Role::Name
                            }
                            _ => Role::Items,
                        },
                    }
                };
                roles.push((m, role));
                match role {
                    _ if pos == Pos::BlockLabel => Pos::ItemStart,
                    Role::Items => pos,
                    Role::Statement => Pos::ItemStart,
                    Role::Range | Role::Digits | Role::Name => Pos::AfterOperand,
                }
            }
            Lex::DigitsMarker(m) => {
                roles.push((m, Role::Digits));
                Pos::AfterOperand
            }
            Lex::Lit => Pos::AfterOperand,
            Lex::Word(w) => {
                if pos == Pos::BlockLabel || delimits_block(w) {
                    Pos::ItemStart
                } else if w == "else" || before(at, 1) == Some(Lex::Sym('@')) {
                    Pos::StmtStart
                } else if in_words(DECL_STARTS, w)
                    || in_words(INFIX_WORDS, w)
                    || in_words(EXPECTS_OPERAND, w)
                {
                    Pos::Operand
                } else {
                    Pos::AfterOperand
                }
            }
            Lex::Sym(';') => {
                open_ternaries = 0;
                Pos::ItemStart
            }
            Lex::Sym('?') => {
                open_ternaries += 1;
                Pos::Operand
            }
            Lex::Sym(':') => {
                if matches!(before(at, 1), Some(Lex::Word(w)) if delimits_block(w)) {
                    Pos::BlockLabel
                } else if open_ternaries > 0 {
                    open_ternaries -= 1;
                    Pos::Operand
                } else if after_closer.is_empty() {
                    Pos::StmtStart
                } else {
                    Pos::Operand
                }
            }
            Lex::Sym('(' | '[') => {
                after_closer.push(match before(at, 1) {
                    Some(
                        Lex::Word("if" | "for" | "foreach" | "while" | "repeat" | "wait" | "iff")
                        | Lex::Sym('@'),
                    ) => Pos::StmtStart,
                    Some(Lex::Word("case" | "casez" | "casex")) => Pos::ItemStart,
                    _ => Pos::AfterOperand,
                });
                Pos::Operand
            }
            Lex::Sym('{') => {
                let (inside, after) = match (before(at, 2), before(at, 1)) {
                    (_, Some(Lex::Word("struct" | "union" | "packed" | "signed" | "unsigned"))) => {
                        (Pos::ItemStart, Pos::Operand)
                    }
                    (Some(Lex::Word("constraint" | "coverpoint")), _)
                    | (_, Some(Lex::Word("with" | "else"))) => (Pos::ItemStart, Pos::ItemStart),
                    (_, Some(Lex::Sym(')'))) if pos == Pos::StmtStart => {
                        (Pos::ItemStart, Pos::ItemStart)
                    }
                    _ => (Pos::Operand, Pos::AfterOperand),
                };
                after_closer.push(after);
                inside
            }
            Lex::Sym(')' | ']' | '}') => after_closer.pop().unwrap_or(Pos::AfterOperand),
            Lex::Sym(_) => Pos::Operand,
        };
    }
    roles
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
