use super::*;
use vuff_config::{ResolvedConfig, CONFIG_FILE_NAME};

fn settings(rules: &[&str]) -> LintSettings {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join(CONFIG_FILE_NAME);
    std::fs::write(&config, "").unwrap();
    let resolved: ResolvedConfig =
        vuff_config::load_config(Some(&config), None, root.path()).unwrap();
    let overrides = Overrides {
        select: rules.iter().map(|&rule| rule.to_owned()).collect(),
        ..Overrides::default()
    };
    LintSettings::resolve(resolved, &overrides).unwrap()
}

fn lint_with(rules: &[&str], src: &str) -> Vec<Finding> {
    lint(src, Path::new("m.sv"), &settings(rules)).unwrap()
}

#[test]
fn clean_code_has_no_default_findings() {
    let src = "\
module counter #(
  parameter int unsigned Width = 8
) (
  input  logic             clk_i,
  input  logic             rst_ni,
  input  logic             en_i,
  output logic [Width-1:0] count_o
);
  logic [Width-1:0] count_d, count_q;

  assign count_d = en_i ? count_q + 1'b1 : count_q;
  assign count_o = count_q;

  always_ff @(posedge clk_i or negedge rst_ni) begin
    if (!rst_ni) count_q <= '0;
    else count_q <= count_d;
  end
endmodule
";
    assert_eq!(lint_with(&[], src), []);
}

#[test]
fn ternary_continuation_lines_are_exempt_from_style_indent() {
    let chain =
        "module m;\n  assign y = a ? b :\n             c ? d :\n             e;\nendmodule\n";
    for prefix in [
        "",
        "`ifdef ABSENT\nlogic dropped;\n`endif\n",
        "`define LONG 123456\n",
    ] {
        let src = format!("{prefix}{chain}");
        assert_eq!(lint_with(&["style_indent"], &src), [], "prefix {prefix:?}");
    }
}

#[test]
fn a_method_outside_its_class_is_automatic() {
    let rules = ["function_with_automatic"];
    for (function, expected) in [
        ("function void cls::run(); endfunction", 0),
        ("function void run(); endfunction", 1),
        ("function void port.run(); endfunction", 1),
    ] {
        let src = format!("package p;\n  {function}\nendpackage\n");
        assert_eq!(lint_with(&rules, &src).len(), expected, "{function}");
    }
}

#[test]
fn a_waiver_ends_with_its_file() {
    let settings = settings(&["enum_with_type"]);
    let body = "typedef enum {A, B} e;\n";
    let waived = format!("/* svlint off enum_with_type */\n{body}");
    let count = |src: &str| lint(src, Path::new("m.sv"), &settings).unwrap().len();
    assert_eq!(count(&waived), 0);
    assert_eq!(count(body), 1);
}

#[test]
fn a_syntax_error_is_a_finding_to_the_end_of_its_line() {
    let src = "module m;\n  wire a = ;\nendmodule\n";
    let findings = lint_with(&[], src);
    let [finding] = findings.as_slice() else {
        panic!("{findings:?}");
    };
    assert_eq!(finding.rule, SYNTAX_ERROR);
    assert_eq!(finding.severity, Severity::Error);
    assert_eq!(&src[finding.range.clone()], "= ;");
}

#[test]
fn safe_fixes_are_applied() {
    for (rule, before, after) in [
        (
            "eventlist_or",
            "always_ff @(posedge c or negedge r or s) q <= d;",
            "always_ff @(posedge c, negedge r, s) q <= d;",
        ),
        (
            "eventlist_or",
            "always_ff @(posedge c /* x */ or negedge r) q <= d;",
            "always_ff @(posedge c /* x */ , negedge r) q <= d;",
        ),
        (
            "explicit_brackets_for_confusing_precedence",
            "assign y = a == b & c;",
            "assign y = (a == b) & c;",
        ),
        (
            "explicit_brackets_for_confusing_precedence",
            "assign y = a | b + 1 != c[0] ^ d < e && f;",
            "assign y = a | (b + 1 != c[0]) ^ (d < e) && f;",
        ),
        (
            "explicit_brackets_for_confusing_precedence",
            "assign y = a & b && c == d;",
            "assign y = a & b && c == d;",
        ),
    ] {
        let wrap = |body: &str| format!("module m;\n  {body}\nendmodule\n");
        let settings = settings(&[rule]);
        let fixed = lint_and_fix(&wrap(before), Path::new("m.sv"), &settings).unwrap();
        assert_eq!(fixed.text, wrap(after));
        assert_eq!(fixed.remaining, [], "{after}");
    }
}

#[test]
fn unsafe_fixes_are_offered_and_not_applied() {
    for (rule, before, after) in [
        (
            "function_with_automatic",
            "function int f(int a); return a; endfunction",
            "function automatic int f(int a); return a; endfunction",
        ),
        (
            "function_with_automatic",
            "function static int f(int a); return a; endfunction",
            "function automatic int f(int a); return a; endfunction",
        ),
        (
            "general_always_level_sensitive",
            "always @(a or b) y = a & b;",
            "always @* y = a & b;",
        ),
        (
            "non_blocking_assignment_in_always_comb",
            "always_comb begin a <= b; c <= d <= e; end",
            "always_comb begin a = b; c = d <= e; end",
        ),
    ] {
        let src = format!("module m;\n  {before}\nendmodule\n");
        let findings = lint_with(&[rule], &src);
        let [finding] = findings.as_slice() else {
            panic!("{rule}: {findings:?}");
        };
        let fix = finding.fix.as_ref().unwrap();
        assert_eq!(fix.applicability, Applicability::Unsafe, "{rule}");
        assert!(safe_edits(&findings).is_empty(), "{rule}");
        let fixed = apply(&src, &fix.edits.iter().collect::<Vec<_>>());
        assert_eq!(fixed, format!("module m;\n  {after}\nendmodule\n"));
    }
}

#[test]
fn code_from_a_macro_is_reported_without_a_fix() {
    let src = "`define EQ(x) x == b\nmodule m;\n  assign y = `EQ(a) & c;\nendmodule\n";
    let findings = lint_with(&["explicit_brackets_for_confusing_precedence"], src);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].fix, None);
}

#[test]
fn includes_and_macros_come_from_the_settings() {
    let root = tempfile::tempdir().unwrap();
    for (directory, file, text) in [
        ("rtl", "near.svh", "`define NEAR 8\n"),
        ("include", "far.svh", "`define FAR 8\n"),
    ] {
        std::fs::create_dir(root.path().join(directory)).unwrap();
        std::fs::write(root.path().join(directory).join(file), text).unwrap();
    }
    let config = root.path().join(CONFIG_FILE_NAME);
    std::fs::write(
        &config,
        "[verilog]\ninclude_paths = [\"include\"]\ndefines = [\"COMB\", \"OP=<=\"]\n",
    )
    .unwrap();
    let settings =
        LintSettings::load(Some(&config), None, root.path(), &Overrides::default()).unwrap();
    let src = "\
`include \"near.svh\"
`include \"far.svh\"
module m;
  logic [`NEAR-1:0] a;
  logic [`FAR-1:0] b;
`ifdef COMB
  always_comb a `OP b;
`endif
endmodule
";
    let findings = lint(src, &root.path().join("rtl/m.sv"), &settings).unwrap();
    let rules: Vec<&str> = findings.iter().map(|f| f.rule.as_str()).collect();
    assert_eq!(rules, ["non_blocking_assignment_in_always_comb"]);
}

#[test]
fn a_comment_before_the_anchor_waives_the_finding() {
    for (rule, body) in [
        ("enum_with_type", "typedef enum {A, B} e;"),
        (
            "case_default",
            "always_comb begin\n  case (a)\n 1: b = 1;\n endcase\n end",
        ),
    ] {
        let src = format!("module m;\n  {body}\nendmodule\n");
        let findings = lint_with(&[rule], &src);
        let anchor = findings[0].waiver_anchor.unwrap();
        let mut waived = src.clone();
        waived.insert_str(anchor, &format!("/* svlint off {rule} */ "));
        assert_eq!(lint_with(&[rule], &waived), [], "{rule}");
    }
    let long_line = format!("// {}\n", "x".repeat(200));
    let findings = lint_with(&["style_textwidth"], &long_line);
    assert_eq!(findings[0].waiver_anchor, None);
}
