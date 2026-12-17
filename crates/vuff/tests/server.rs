//! `vuff server` as an editor talks to it, over stdio.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use serde_json::{json, Value};

struct Editor {
    server: Child,
    stdin: ChildStdin,
    messages: Receiver<Value>,
    root: tempfile::TempDir,
    last_id: i64,
}

impl Editor {
    fn new(config: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("vuff.toml"), config).unwrap();
        let mut server = Command::new(env!("CARGO_BIN_EXE_vuff"))
            .arg("server")
            .env_remove("VUFF_CONFIG")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = server.stdin.take().unwrap();
        let mut stdout = BufReader::new(server.stdout.take().unwrap());
        let (sender, messages) = channel();
        std::thread::spawn(move || {
            while let Some(message) = read_message(&mut stdout) {
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        let mut editor = Self {
            server,
            stdin,
            messages,
            root,
            last_id: 0,
        };
        let watch = json!({"didChangeWatchedFiles": {"dynamicRegistration": true}});
        let answer = editor.request(
            "initialize",
            &json!({"processId": null, "rootUri": null, "capabilities": {"workspace": watch}}),
        );
        let capabilities = &answer["result"]["capabilities"];
        assert_eq!(capabilities["documentFormattingProvider"], true);
        assert_eq!(capabilities["documentRangeFormattingProvider"], true);
        editor.notify("initialized", &json!({}));
        let registration = editor.receive("client/registerCapability");
        let watcher = &registration["params"]["registrations"][0];
        assert_eq!(watcher["method"], "workspace/didChangeWatchedFiles");
        editor.send(&json!({"jsonrpc": "2.0", "id": registration["id"], "result": null}));
        editor
    }

    fn uri(&self) -> String {
        let path = self.root.path().join("m.sv");
        let path = path.to_str().unwrap().replace('\\', "/");
        let root = if path.starts_with('/') { "" } else { "/" };
        format!("file://{root}{path}")
    }

    fn send(&mut self, message: &Value) {
        let body = message.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: &Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn read(&mut self) -> Value {
        const DEADLINE: Duration = Duration::from_secs(60);

        let message = self.messages.recv_timeout(DEADLINE);
        message.expect("the server sends another message")
    }

    fn receive(&mut self, method: &str) -> Value {
        loop {
            let message = self.read();
            if message["method"] == method {
                return message;
            }
        }
    }

    fn request(&mut self, method: &str, params: &Value) -> Value {
        self.last_id += 1;
        let id = self.last_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let message = self.read();
            if message["id"] == id && message.get("method").is_none() {
                return message;
            }
        }
    }

    fn open(&mut self, text: &str) -> Vec<String> {
        let uri = self.uri();
        let document = json!({"uri": uri, "languageId": "sv", "version": 1, "text": text});
        self.notify("textDocument/didOpen", &json!({"textDocument": document}));
        self.rules()
    }

    fn rules(&mut self) -> Vec<String> {
        let published = self.receive("textDocument/publishDiagnostics");
        let diagnostics = published["params"]["diagnostics"]
            .as_array()
            .unwrap()
            .clone();
        let rule = |diagnostic: &Value| diagnostic["code"].as_str().unwrap().to_owned();
        diagnostics.iter().map(rule).collect()
    }

    fn format(&mut self, lines: Option<(u32, u32)>) -> Value {
        let document = json!({"uri": self.uri()});
        let options = json!({"tabSize": 8, "insertSpaces": false});
        match lines {
            None => self.request(
                "textDocument/formatting",
                &json!({"textDocument": document, "options": options}),
            ),
            Some((first, last)) => self.request(
                "textDocument/rangeFormatting",
                &json!({"textDocument": document, "options": options, "range": whole_lines(first, last)}),
            ),
        }
    }

    fn code_actions(&mut self, line: u32, only: &[&str]) -> Vec<Value> {
        let uri = self.uri();
        let mut context = json!({"diagnostics": []});
        if !only.is_empty() {
            context["only"] = json!(only);
        }
        let answer = self.request(
            "textDocument/codeAction",
            &json!({"textDocument": {"uri": uri}, "range": whole_lines(line, line), "context": context}),
        );
        answer["result"].as_array().unwrap().clone()
    }

    fn apply_action(&self, text: &str, action: &Value) -> String {
        apply(text, &action["edit"]["changes"][self.uri()])
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

/// `None` when the server closes its stdout.
fn read_message(stdout: &mut BufReader<ChildStdout>) -> Option<Value> {
    let mut length = None;
    loop {
        let mut header = String::new();
        stdout.read_line(&mut header).ok().filter(|&n| n > 0)?;
        if header == "\r\n" {
            break;
        }
        if let Some(value) = header.strip_prefix("Content-Length: ") {
            length = Some(value.trim().parse().unwrap());
        }
    }
    let mut body = vec![0; length.unwrap()];
    stdout.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).unwrap())
}

fn whole_lines(first: u32, last: u32) -> Value {
    json!({"start": {"line": first, "character": 0}, "end": {"line": last, "character": 1}})
}

/// Apply LSP edits to ASCII text.
fn apply(text: &str, edits: &Value) -> String {
    let offset = |position: &Value| -> usize {
        let line = position["line"].as_u64().unwrap() as usize;
        let before: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
        before + position["character"].as_u64().unwrap() as usize
    };
    let mut edits: Vec<(usize, usize, &str)> = edits
        .as_array()
        .unwrap()
        .iter()
        .map(|edit| {
            let range = &edit["range"];
            let text = edit["newText"].as_str().unwrap();
            (offset(&range["start"]), offset(&range["end"]), text)
        })
        .collect();
    edits.sort_unstable();
    let mut out = text.to_owned();
    for (start, end, replacement) in edits.into_iter().rev() {
        out.replace_range(start..end, replacement);
    }
    out
}

const UNFORMATTED: &str = "module m;\nassign a=b;\n  assign c = d;\nassign e=f;\nendmodule\n";

#[test]
fn formatting_follows_the_config_and_the_range() {
    for (lines, expected) in [
        (
            None,
            "module m;\n    assign a = b;\n    assign c = d;\n    assign e = f;\nendmodule\n",
        ),
        (
            Some((3, 3)),
            "module m;\nassign a=b;\n  assign c = d;\n    assign e = f;\nendmodule\n",
        ),
        (Some((0, 0)), UNFORMATTED),
    ] {
        let mut editor = Editor::new("[option]\nindent_width = 4\n");
        editor.open(UNFORMATTED);
        let edits = editor.format(lines);
        assert_eq!(apply(UNFORMATTED, &edits["result"]), expected, "{lines:?}");
    }
}

#[test]
fn an_excluded_file_is_left_alone() {
    let text = "typedef enum {A, B} e;\n   typedef int i;\n";
    for (exclude, findings, edits) in [("^m\\.sv$", 0, 0), ("^other/", 1, 1)] {
        let mut editor = Editor::new(&format!("[option]\nexclude = ['{exclude}']\n"));
        assert_eq!(editor.open(text).len(), findings, "{exclude}");
        let answer = editor.format(None);
        assert_eq!(
            answer["result"].as_array().unwrap().len(),
            edits,
            "{exclude}"
        );
    }
}

#[cfg(unix)]
#[test]
fn exclude_matches_below_a_linked_directory() {
    let mut editor = Editor::new("[option]\nexclude = ['^m\\.sv$']\n");
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("link");
    std::os::unix::fs::symlink(editor.root.path(), &link).unwrap();
    let uri = format!("file://{}/m.sv", link.display());
    let text = "typedef enum {A, B} e;\n";
    let document = json!({"uri": uri, "languageId": "sv", "version": 1, "text": text});
    editor.notify("textDocument/didOpen", &json!({"textDocument": document}));
    assert_eq!(editor.rules(), Vec::<String>::new());
}

#[test]
fn formatting_broken_code_is_an_error() {
    let mut editor = Editor::new("");
    assert_eq!(
        editor.open("module m;\n  assign = ;\nendmodule\n"),
        ["syntax_error"]
    );
    let answer = editor.format(None);
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("syntax error"), "{message}");
}

#[test]
fn an_edited_config_applies_without_a_restart() {
    let mut editor = Editor::new("");
    assert_eq!(editor.open("typedef enum {A, B} e;\n"), ["enum_with_type"]);
    let config = editor.root.path().join("vuff.toml");
    for (text, expected) in [
        ("[syntaxrules]\nenum_with_type = false\n", vec![]),
        ("[option]\nlinter = false\n", vec![]),
        ("", vec!["enum_with_type"]),
    ] {
        write_config(&config, text);
        editor.notify("workspace/didChangeWatchedFiles", &json!({"changes": []}));
        assert_eq!(editor.rules(), expected, "{text}");
    }
    write_config(&config, "[syntaxrules]\nenum_with_typ = false\n");
    editor.notify("workspace/didChangeWatchedFiles", &json!({"changes": []}));
    let shown = editor.receive("window/showMessage");
    let message = shown["params"]["message"].as_str().unwrap();
    assert!(message.contains("enum_with_typ"), "{message}");
}

fn write_config(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
}

#[test]
fn code_actions_fix_and_waive() {
    let src = "module m;\n  assign y = a == b & c;\n  always @(a or b) begin\n    y = a;\n  end\nendmodule\n";
    for (line, title, only, expected) in [
        (
            1,
            "Put brackets around the comparison",
            vec![],
            src.replace("a == b &", "(a == b) &"),
        ),
        (
            1,
            "Apply every safe fix of vuff",
            vec!["source.fixAll"],
            src.replace("a == b &", "(a == b) &"),
        ),
        (
            2,
            "Replace the event list with `*` (changes behaviour)",
            vec!["quickfix"],
            src.replace("@(a or b)", "@*"),
        ),
        (
            2,
            "Waive `general_always_level_sensitive` for this line",
            vec![],
            src.replace(
                "  always @(a or b) begin\n",
                "  /* svlint off general_always_level_sensitive */\n  always @(a or b) begin\n  /* svlint on general_always_level_sensitive */\n",
            ),
        ),
    ] {
        let mut editor = Editor::new("");
        assert_eq!(editor.open(src).len(), 2);
        let actions = editor.code_actions(line, &only);
        let action = actions.iter().find(|action| action["title"] == title);
        let action = action.unwrap_or_else(|| panic!("{title}: {actions:?}"));
        let fixed = editor.apply_action(src, action);
        assert_eq!(fixed, expected, "{title}");

        let uri = editor.uri();
        editor.notify(
            "textDocument/didChange",
            &json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": fixed}]}),
        );
        assert_eq!(editor.rules().len(), 1, "{title}");
    }
}

#[test]
fn only_the_newest_version_is_published() {
    let mut editor = Editor::new("");
    let uri = editor.uri();
    editor.open("module m;\nendmodule\n");
    for version in 2..30 {
        let text = format!(
            "module m;\nendmodule\n{}",
            "typedef enum {A, B} e;\n".repeat(version)
        );
        editor.notify(
            "textDocument/didChange",
            &json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]}),
        );
    }
    let mut last = 1;
    while last != 29 {
        let published = editor.receive("textDocument/publishDiagnostics");
        let version = published["params"]["version"].as_i64().unwrap();
        assert!(version > last, "{version} after {last}");
        last = version;
        let count = published["params"]["diagnostics"].as_array().unwrap().len();
        assert_eq!(count as i64, version);
    }
    editor.notify(
        "textDocument/didClose",
        &json!({"textDocument": {"uri": uri}}),
    );
    assert_eq!(editor.rules(), Vec::<String>::new());
}
