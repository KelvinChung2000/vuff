# vuff feature tracker

Living index of the SystemVerilog language surface we format, grouped by
IEEE 1800-2017 Annex A. Status values:

- `todo` — no rule yet; current builder falls through verbatim
- `wip` — partial rule; some shapes covered, others not
- `done` — full rule + goldens
- `skip-v0.1` — explicitly deferred per plan

When you touch a row: (1) bump status, (2) list the owning module file under
`crates/vuff_sv_formatter/src/`, (3) cite the golden(s) proving it, and
(4) keep a short "known gaps" note if `wip`. Never mark a row `done` unless
every listed golden passes **and** is exercised by both default and at least
one non-default config.

Spec reference: `docs/spec/ieee1800-2017.pdf` (Annex A is the BNF; Clause 3+
is the prose). sv-parser's `RefNode` variants are already 1:1 with Annex A
productions — use those as the dispatch keys.

## How to add a feature

1. Pick a row with status `todo` (prefer lowest Annex A number).
2. Add goldens covering: the smallest valid shape, one "common but messy"
   shape, and one that would trigger a wrap at `line_width = 60`. Use
   `// config:` and `// xfail:` directives in the golden header.
3. Implement the rule in its owning module file (see layout below).
4. Run `cargo test -p vuff_sv_formatter` — all 29+ goldens must still
   pass. Bump the row's status.

## Module layout

```
crates/vuff_sv_formatter/src/
  lib.rs              format_source entry point
  analyze.rs          the single CST walk, the Rule trait and the rule list
  parent.rs           kind of the enclosing CST node
  flags.rs            per-token flags that the rules set
  indent_map.rs       indent depth
  directive_lines.rs  indent of compiler directives
  module_spans.rs     Annex A.1.2 module extents
  attribute.rs        Annex A.9.1 (* ... *)
  punctuation.rs      token roles and the space around them
  columns.rs          tokens that can start an aligned column
  stmt/               Annex A.6 statements, item and body boundaries
  expr/               Annex A.8 expressions
  list/               port, parameter and connection lists, wrapped groups
  gap.rs              space between two tokens
  trivia.rs           comments, conditional directives, macro calls
  align.rs            columns that the author aligned
  emit.rs             the only emitter
  preservation.rs     `// vuff: off` regions and the lexeme check
```

To add a rule: implement `Rule` in its own file, add it to `rules!` in
`analyze.rs`, and add a flag to `flags.rs` when a later stage needs it.

## Annex A.1 — Source text

| Production | Node (sv-parser) | Status | Owner | Goldens |
|---|---|---|---|---|
| A.1.1 library text | `LibraryText` | skip-v0.1 | — | — |
| A.1.2 source text | `SourceText`, `Description` | done | `emit.rs` | 01, 02, 30, 31, 32, 34, 35 |
| A.1.3 module parameters | `ParameterPortList`, `ParameterDeclaration` | done | `list/openers.rs`, `list/line_breaks.rs` | 13, 42, 130, 131, 132, 171 |
| A.1.3 module ports | `ListOfPorts`, `ListOfPortDeclarations`, `NonansiPortDeclaration`, `AnsiPortDeclaration` | done | `list/openers.rs`, `list/line_breaks.rs`, `list/port_columns.rs` | 12, 40, 41, 42, 43, 87, 88, 89, 90, 91, 170, 173, 177, 209 |
| A.1.4 module items | `ModuleItem`, `ModuleOrGenerateItem` | done | (pass-through tokens) | 116, 117 |
| A.1.4 module declaration | `ModuleDeclarationAnsi`, `ModuleDeclarationNonansi` | done | `module_spans.rs`, `emit.rs` | 01, 02, 03, 04, 30, 31, 32, 33, 34, 35 |
| A.1.5 configuration source | `ConfigDeclaration` | done | `indent_map.rs`, `stmt/line_starts.rs`, `stmt/reset_mask.rs` | 200, 201 |
| A.1.6 interface declaration | `InterfaceDeclaration*` | done | `indent_map.rs`, `stmt/boundaries.rs`, `stmt/reset_mask.rs` | 181, 182 |
| A.1.7 program declaration | `ProgramDeclaration*` | done | `indent_map.rs`, `stmt/boundaries.rs`, `stmt/reset_mask.rs` | 181, 182 |
| A.1.8 checker declaration | `CheckerDeclaration` | done | `indent_map.rs`, `stmt/boundaries.rs`, `stmt/reset_mask.rs` | 181, 182 |
| A.1.9 class | `ClassDeclaration`, `ClassItem` | done | `indent_map.rs`, `stmt/boundaries.rs`, `stmt/reset_mask.rs` | 181, 182 |
| A.1.10 constraints | `ConstraintDeclaration`, `ConstraintSet` | done | `indent_map.rs`, `stmt/boundaries.rs` | 181, 182 |
| A.1.11 package | `PackageDeclaration`, `PackageItem` | done | `indent_map.rs` | 133, 135 |
| A.1.11 preprocessor | (handled by sv-parser preprocessor) | done | — | (implicit) |

## Annex A.2 — Declarations

| Production | Node | Status | Owner | Goldens |
|---|---|---|---|---|
| A.2.1.1 module parameter | `LocalParameterDeclaration`, `ParameterDeclaration` | done | (pass-through tokens) | 13, 115 |
| A.2.1.2 port declarations | `InputDeclaration`, `OutputDeclaration`, `InoutDeclaration`, `RefDeclaration` | done | `list/port_columns.rs` | 12, 40, 41, 42, 43, 170 |
| A.2.1.3 type declarations | `TypeDeclaration` | done | (pass-through tokens) | 104 |
| A.2.1.3 net-type declaration | `NetTypeDeclaration` | skip-v0.1 | — | — |
| A.2.2 net & variable types | `NetDeclaration`, `DataDeclaration` | done | (pass-through tokens) | 100, 101, 102, 103, 104, 105 |
| A.2.2 package import | `PackageImportDeclaration` | done | `gap.rs`, `stmt/line_starts.rs` | 134, 202, 203 |
| A.2.3 declaration lists | `ListOfVariableDeclAssignments`, `ListOfPortIdentifiers` | done | (pass-through tokens) | 102, 13 |
| A.2.4 declaration assignments | `VariableDeclAssignment`, `NetDeclAssignment` | done | (pass-through tokens) | 103 |
| A.2.5 declaration ranges | `UnpackedDimension`, `PackedDimension` | done | `punctuation.rs` | 28, 101, 112, 196, 197 |
| A.2.6 function declarations | `FunctionDeclaration`, `FunctionBodyDeclaration` | done | `indent_map.rs` | 119, 122 |
| A.2.7 task declarations | `TaskDeclaration` | done | `indent_map.rs` | 120 |
| A.2.8 block item declarations | `BlockItemDeclaration` | done | `indent_map.rs` | 121 |
| A.2.9 interface declarations | modports etc. | done | `stmt/boundaries.rs` | 181, 182 |
| A.2.10 assertion declarations | `SequenceDeclaration`, `PropertyDeclaration` | done | `indent_map.rs`, `stmt/boundaries.rs`, `stmt/reset_mask.rs` | 181, 182 |
| A.2.11 covergroup | `CovergroupDeclaration` | done | `indent_map.rs`, `stmt/boundaries.rs`, `stmt/reset_mask.rs` | 181, 182 |

## Annex A.3–A.5 — Primitives, instantiation, UDP

| Production | Node | Status | Owner | Goldens |
|---|---|---|---|---|
| A.3 primitive instances | gate-level primitives | done | (pass-through tokens) | 114 |
| A.4.1 module instantiation | `ModuleInstantiation`, `HierarchicalInstance`, `NamedPortConnection`, `OrderedPortConnection` | done | `list/openers.rs`, `list/line_breaks.rs` | 24, 116, 117, 118, 143, 144, 145, 146, 172, 173 |
| A.4.1 parameter override | `NamedParameterAssignment`, `OrderedParameterAssignment` | done | `list/openers.rs` | 117 |
| A.4.2 generate | `GenerateRegion`, `LoopGenerateConstruct`, `IfGenerateConstruct` | done | `stmt/reset_mask.rs`, `indent_map.rs` | 11, 123, 124, 125, 126, 183 |
| A.4.2 case-generate | `CaseGenerateConstruct` | done | `indent_map.rs`, `stmt/reset_mask.rs` | 140 |
| A.5 UDP | `UdpDeclaration` | done | `indent_map.rs`, `stmt/line_starts.rs`, `stmt/reset_mask.rs` | 200, 201 |

## Annex A.6 — Behavioral statements

| Production | Node | Status | Owner | Goldens |
|---|---|---|---|---|
| A.6.1 continuous assignment | `ContinuousAssign` | done | (pass-through tokens) | 96, 97, 98, 99 |
| A.6.1 net alias | `NetAlias` | skip-v0.1 | — | — |
| A.6.2 procedural blocks | `AlwaysConstruct`, `InitialConstruct`, `FinalConstruct` | done | `indent_map.rs` | 10, 21, 51, 52 |
| A.6.2 procedural assignments | `BlockingAssignment`, `NonblockingAssignment`, `ProceduralContinuousAssignment` | done | `stmt/boundaries.rs` | 10, 11, 16, 51 |
| A.6.3 parallel/sequential blocks | `SeqBlock`, `ParBlock` | done | `indent_map.rs`, `emit.rs` | 08, 09, 44, 45, 46, 47, 53 |
| A.6.4 statements | `StatementOrNull`, `Statement` | done | `stmt/boundaries.rs`, `indent_map.rs` | all |
| A.6.5 timing control | `DelayControl`, `EventControl`, `CycleDelay` | done | `expr/prefix_operator.rs` (`@(*)`) | 10, 136, 165 |
| A.6.6 conditional | `ConditionalStatement`, `UniquePriority`, `CondPredicate` | done | `indent_map.rs` | 16, 51, 54 |
| A.6.7 case | `CaseStatementNormal`, `CaseStatementInside`, `CaseStatementMatches`, `CaseItemNondefault`, `CaseItemDefault` | done | `indent_map.rs` | 11, 29, 48, 53, 183 |
| A.6.8 patterns | `PatternAny`, `PatternIdentifier`, `PatternConcat` | skip-v0.1 | — | — |
| A.6.8 looping | `LoopStatement`, `ForInitialization`, `ForStep` | done | `indent_map.rs` | 52 |
| A.6.9 subroutine calls | `SubroutineCallStatement`, `SystemTfCall`, `TfCall` | done | (pass-through tokens) | 106, 107, 109 |
| A.6.10 assertion stmts | `ConcurrentAssertionItem`, `ImmediateAssertionStatement` | done | `punctuation.rs`, `stmt/line_starts.rs` | 198, 199 |
| A.6.11 clocking | `ClockingDeclaration` | done | `indent_map.rs`, `stmt/boundaries.rs`, `stmt/reset_mask.rs` | 181, 182 |
| A.6.12 randsequence | `RandsequenceStatement` | done | `indent_map.rs`, `stmt/line_starts.rs`, `stmt/reset_mask.rs` | 200, 201 |

## Annex A.7 — Specify section

| Production | Node | Status | Owner | Goldens |
|---|---|---|---|---|
| A.7.1 specify block | `SpecifyBlock` | done | `indent_map.rs` | 181, 182 |

## Annex A.8 — Expressions

| Production | Node | Status | Owner | Goldens |
|---|---|---|---|---|
| A.8.1 concatenation | `Concatenation`, `MultipleConcatenation` | done | (pass-through tokens) | 110 |
| A.8.1 streaming concatenation | `StreamingConcatenation` | done | `expr/streaming.rs` | 142 |
| A.8.2 subroutine calls | `SystemTfCall`, `TfCall`, `MethodCall` | done | (pass-through tokens) | 106, 107, 108, 109 |
| A.8.3 expressions | `Expression`, `BinaryExpression`, `UnaryExpression`, `IncOrDecExpression` | done | `punctuation.rs`, `expr/prefix_operator.rs` | 01, 07, 137, 138, 139, 165, 196, 197 |
| A.8.3 conditional expression | `ConditionalExpression` | done | `punctuation.rs` | 26, 27, 28, 48, 49, 50, 196, 197 |
| A.8.3 inside expression | `InsideExpression` | done | (pass-through tokens) | 113 |
| A.8.4 primaries | `Primary`, `PrimaryLiteral` | done | (pass-through tokens) | 111 |
| A.8.4 empty queue | `EmptyQueue` | done | (pass-through tokens) | 141 |
| A.8.5 expression left-side | `VariableLvalue`, `NetLvalue` | done | (pass-through tokens) | 110 |
| A.8.6 operators | `UnaryOperator`, `BinaryOperator`, `IncOrDecOperator` | done | `punctuation.rs`, `expr/prefix_operator.rs` | 01, 137, 138, 139, 165, 176, 196, 197 |
| A.8.7 numbers | `IntegralNumber`, `RealNumber`, `DecimalNumber` | done | `expr/prefix_operator.rs` | 01, 178 |
| A.8.8 strings | `StringLiteral` | done | (pass-through tokens) | — |

## Annex A.9 — General

| Production | Node | Status | Owner | Goldens |
|---|---|---|---|---|
| A.9.1 attributes | `AttributeInstance`, `AttrSpec` | done | `attribute.rs` | 18, 19, 20, 22, 23, 24, 25, 36, 37, 38, 39 |
| A.9.2 comments | `Comment` | done | `trivia.rs`, `emit.rs` | 14, 15, 127, 128, 129, 163, 166, 167 |
| A.9.3 identifiers | `Identifier`, `HierarchicalIdentifier`, `EscapedIdentifier` | done | `gap.rs` | 164 |

## Whitespace & layout policies (cross-cutting)

| Policy | Status | Owner | Goldens |
|---|---|---|---|
| Indent width (spaces) | done | `emit.rs` | 02, 03 |
| Indent style (tabs) | done | `emit.rs` | 04 |
| Blank-line collapse (max 1) | done | `trivia.rs`, `emit.rs` | 05 |
| Trailing whitespace strip | done | `trivia.rs`, `emit.rs` | 06 |
| Trailing blank lines strip | done | `emit.rs` | 07 |
| Exactly one trailing newline | done | `emit.rs` | 07 |
| `begin_style = k_and_r` | done | `emit.rs` | 08, 44, 45, 46 |
| `begin_style = allman` | done | `emit.rs` | 09, 47 |
| Block label `: name` suppresses continuation indent | done | `emit.rs` (`label_pending`) | 44, 45, 47 |
| Port list one-per-line layout (newline-triggered) | done | `list/line_breaks.rs`, `list/port_columns.rs` | 13, 130, 131, 132, 170, 171, 173, 175, 177, 209 |
| Space before port-list `(` | done | `list/openers.rs`, `gap.rs` | 12, 40, 41, 42 |
| Newline-triggered wrap — instantiation port lists | done | `list/wrap_mask.rs`, `list/line_breaks.rs` | 143, 144, 145, 146, 147, 166, 172 |
| Newline-triggered wrap — generic delimited groups (`(…)`/`{…}`/`[…]`) | done | `list/wrap_mask.rs`, `emit.rs` | 148, 149, 150, 151, 169 |
| An opener or instance name that starts a line sits at statement indent | done | `emit.rs`, `stmt/boundaries.rs` | 186, 191, 209 |
| Auto-wrap on line-width overflow | skip-v0.1 | by design — formatter never wraps unless user inserts a newline; long lines are the user's responsibility | — |
| Statement continuation indent | done | `stmt/boundaries.rs`, `indent_map.rs` | all |
| Implicit-begin body indent (if/for/while/always without begin) | done | `indent_map.rs` | 51, 52, 54 |
| Ternary multi-line layout | done | `expr/ternary_chain.rs`, `emit.rs` | 26, 27, 49, 50 |
| Multi-line attribute layout | done | `attribute.rs` | 22, 25, 39 |
| Comment attachment (leading / trailing / dangling) | done | `trivia.rs`, `emit.rs` | 14, 15, 163, 167 |
| Conditional directives indent as blocks | done | `trivia.rs`, `emit.rs` | 92, 93, 94, 95, 152, 157, 158, 159, 168, 184 |
| A conditional directive chain on one line stays on it | done | `trivia.rs`, `list/line_breaks.rs` | 187, 190 |
| Other directives indent with the following code | done | `directive_lines.rs` | 160, 161 |
| Macro calls stay as written | done | `trivia.rs` | 156, 159, 162 |
| Macros the file does not define | done | `vuff_sv_ast/src/opaque_macro.rs`, `trivia.rs` | 180, 188 |
| Code between `` `*_begin `` and `` `*_end `` calls is indented | done | `trivia.rs`, `emit.rs` | 185, 189 |
| Line ending follows the first line | done | `lib.rs` | — |
| One item or statement for each line | done | `stmt/line_starts.rs`, `list/line_breaks.rs` | 192, 193 |
| A body on the line of its header stays there | done | `indent_map.rs` | 194, 195 |
| Space around operators, colons, ranges and parentheses | done | `punctuation.rs` | 196, 197, 198, 199 |
| Columns that the author aligned stay aligned | done | `columns.rs`, `align.rs`, `emit.rs` | 204, 205, 206 |
| `// vuff: off` regions stay as written | done | `preservation.rs` | 207, 208 |

## Out of scope for v0.1 (explicit)

- Library source
- Macro expansion inside expressions
- Format-string awareness for `$display` / `$sformatf`

These have `skip-v0.1` in the tables above and route through `emit.rs`.
