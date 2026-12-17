//! `vuff format` and `vuff lint` as a user runs them.

use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

struct Project {
    root: tempfile::TempDir,
}

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        let root = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = root.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Self { root }
    }

    fn path(&self) -> &Path {
        self.root.path()
    }

    fn vuff(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_vuff"))
            .args(args)
            .current_dir(self.path())
            .env_remove("VUFF_CONFIG")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
}

fn stdout(output: &Output) -> &str {
    std::str::from_utf8(&output.stdout).unwrap()
}

fn stderr(output: &Output) -> &str {
    std::str::from_utf8(&output.stderr).unwrap()
}

fn with_slashes(text: &str) -> String {
    text.replace(std::path::MAIN_SEPARATOR, "/")
}

const ENUM: &str = "typedef enum {A, B} e;\n";

#[test]
fn findings_go_to_stdout_in_path_order() {
    let files: Vec<(String, &str)> = (0..40).map(|i| (format!("rtl/f{i:02}.sv"), ENUM)).collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), *t)).collect();
    let project = Project::new(&files);
    let output = project.vuff(&["lint", "rtl", "rtl/f00.sv"]);
    let text = with_slashes(stdout(&output));
    let paths: Vec<&str> = text
        .lines()
        .map(|line| line.split(':').next().unwrap())
        .collect();
    let expected: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
    assert_eq!(paths, expected);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stderr(&output), "");
}

#[test]
fn rules_and_inputs_come_from_the_command_line_too() {
    let project = Project::new(&[
        ("a.sv", ENUM),
        (
            "rtl/b.sv",
            "`include \"w.svh\"\nmodule m;\n  logic [`W:0] a;\n`ifdef X\n  assign a = ;\n`endif\nendmodule\n",
        ),
        ("inc/w.svh", "`define W 7\n"),
        ("config/vuff.toml", "[verilog]\ninclude_paths = [\"../inc\"]\n"),
    ]);
    for (args, code, expected) in [
        (vec!["lint", "a.sv"], 1, "enum_with_type"),
        (vec!["lint", "a.sv", "--ignore", "enum_with_type"], 0, ""),
        (
            vec!["lint", "a.sv", "--select", "case_default,eventlist_or"],
            0,
            "",
        ),
        (vec!["lint", "rtl/b.sv"], 2, ""),
        (vec!["lint", "rtl/b.sv", "-I", "inc"], 0, ""),
        (
            vec!["lint", "rtl/b.sv", "-I", "inc", "-D", "X"],
            1,
            "syntax_error",
        ),
        (
            vec!["lint", "rtl/b.sv", "--config", "config/vuff.toml"],
            0,
            "",
        ),
        (vec!["lint", "a.sv", "--select", "case_defalt"], 2, ""),
        (vec!["lint", "a.sv", "-D", "1X"], 2, ""),
    ] {
        let output = project.vuff(&args);
        assert_eq!(output.status.code(), Some(code), "{args:?}: {output:?}");
        assert_eq!(stdout(&output).is_empty(), expected.is_empty(), "{args:?}");
        assert!(stdout(&output).contains(expected), "{args:?}: {output:?}");
        assert_eq!(stderr(&output).is_empty(), code != 2, "{args:?}");
    }
}

#[test]
fn json_and_sarif_locate_the_finding() {
    let project = Project::new(&[("my rtl/a.sv", "/* \u{e9} */ typedef enum {A, B} e;\n")]);
    let json = project.vuff(&["lint", "my rtl", "--output-format", "json"]);
    let json: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(json[0]["rule"], "enum_with_type");
    assert_eq!(json[0]["severity"], "warning");
    assert_eq!(json[0]["start"]["line"], 1);
    let start_column = &json[0]["start"]["column"];

    let sarif = project.vuff(&["lint", "my rtl", "--output-format", "sarif"]);
    let sarif: Value = serde_json::from_slice(&sarif.stdout).unwrap();
    assert_eq!(sarif["version"], "2.1.0");
    let run = &sarif["runs"][0];
    assert_eq!(run["tool"]["driver"]["rules"][0]["id"], "enum_with_type");
    let location = &run["results"][0]["locations"][0]["physicalLocation"];
    assert_eq!(location["artifactLocation"]["uri"], "my%20rtl/a.sv");
    assert_eq!(&location["region"]["startColumn"], start_column);
}

#[test]
fn an_empty_result_is_a_valid_document() {
    let project = Project::new(&[("a.sv", "module m;\nendmodule\n")]);
    for format in ["json", "sarif"] {
        let output = project.vuff(&["lint", "a.sv", "--output-format", format]);
        assert!(serde_json::from_slice::<Value>(&output.stdout).is_ok());
        assert_eq!(output.status.code(), Some(0));
    }
}

#[test]
fn fix_rewrites_the_file_and_keeps_its_byte_order_mark() {
    let project = Project::new(&[(
        "a.sv",
        "\u{feff}module m;\n  assign y = a == b & c;\nendmodule\n",
    )]);
    let output = project.vuff(&["lint", "a.sv", "--fix"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        std::fs::read_to_string(project.path().join("a.sv")).unwrap(),
        "\u{feff}module m;\n  assign y = (a == b) & c;\nendmodule\n"
    );
}

#[test]
fn format_keeps_the_input_order_and_goes_past_a_failure() {
    let project = Project::new(&[
        ("a.sv", "module a;endmodule\n"),
        ("b.sv", "module b; assign = ;endmodule\n"),
        ("c.sv", "module c;endmodule\n"),
    ]);
    let output = project.vuff(&["format", "--check", "."]);
    assert_eq!(output.status.code(), Some(2));
    let expected = ["would reformat: ./a.sv", "would reformat: ./c.sv"];
    let text = with_slashes(stderr(&output));
    let notices = text.lines().filter(|line| line.starts_with("would"));
    assert_eq!(notices.collect::<Vec<_>>(), expected);

    let output = project.vuff(&["format", "c.sv", "a.sv"]);
    let text = stdout(&output);
    assert!(text.find("module c").unwrap() < text.find("module a").unwrap());

    project.vuff(&["format", "-i", "."]);
    let output = project.vuff(&["format", "--check", "a.sv", "c.sv"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
}

#[test]
fn the_shown_config_can_be_used_as_a_config() {
    let project = Project::new(&[]);
    let show = |config: &str, text: &[u8]| {
        std::fs::write(project.path().join(config), text).unwrap();
        let output = project.vuff(&["config", "show", "--config", config]);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let (source, settings) = stdout(&output).split_once('\n').unwrap();
        assert!(source.starts_with("# source: "));
        settings.to_owned()
    };
    for (config, expected) in [
        ("[verilog]\ndefines = [\"A=1\"]\n", "enum_with_type = true"),
        (
            "[option]\nprefix_input = \"in_\"\n",
            "prefix_input = \"in_\"",
        ),
        ("[option]\nlinter = false\n", "linter = false"),
        (
            "[syntaxrules]\ncase_default = true\n",
            "case_default = true",
        ),
    ] {
        let shown = show("vuff.toml", config.as_bytes());
        assert!(shown.contains(expected), "{shown}");
        assert_eq!(show("shown.toml", shown.as_bytes()), shown, "{config}");
    }

    let shown = show("vuff.toml", b"");
    let off = shown.replace("= true\n", "= false\n");
    assert_eq!(show("off.toml", off.as_bytes()), off);
}
