//! Comprehensive S1 tests for Tree-Sitter C++/Python grammars, UTF-16 coordinates,
//! `ClangdConfig`/`RustAnalyzerConfig`, and non-blocking pure-`std` async LSP sessions.

use std::collections::VecDeque;
use std::io::{self, BufReader, Read, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use strata_dom::{Event, EventType, NodeBlueprint};
use strata_editor::{
    byte_col_to_utf16, char_col_to_utf16, file_uri_to_path, path_to_file_uri,
    register_builtin_syntax_languages, register_clangd_extension, register_rust_analyzer_extension,
    render_interactive_editor, strip_lsp_snippet, utf16_to_byte_col, utf16_to_char_col,
    ClangdConfig, CodeEditor, CodeEditorHandle, CodeEditorOptions, DiagnosticSeverity,
    EditorIntelligenceRequest, Language, LanguageId, LanguageRegistry, LspClient, LspClientConfig,
    LspClientState, LspIoTransport, Position, RequestContext, RustAnalyzerConfig,
    RustAnalyzerFeatures, SourceLocation, SyntaxHighlighter, TokenType, CLANGD_TRIGGER_SEQUENCES,
    RUST_ANALYZER_TRIGGER_SEQUENCES,
};

// ---------------------------------------------------------------------------
// In-process thread-safe byte pipe for deterministic zero-binary LSP tests
// ---------------------------------------------------------------------------

struct PipeInner {
    buf: VecDeque<u8>,
    closed: bool,
}

#[derive(Clone)]
struct PipeReader {
    state: Arc<(Mutex<PipeInner>, Condvar)>,
}

#[derive(Clone)]
struct PipeWriter {
    state: Arc<(Mutex<PipeInner>, Condvar)>,
}

fn memory_pipe() -> (PipeReader, PipeWriter) {
    let state = Arc::new((
        Mutex::new(PipeInner {
            buf: VecDeque::new(),
            closed: false,
        }),
        Condvar::new(),
    ));
    (
        PipeReader {
            state: Arc::clone(&state),
        },
        PipeWriter { state },
    )
}

impl Read for PipeReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let (lock, cv) = &*self.state;
        let mut inner = lock.lock().unwrap();
        while inner.buf.is_empty() && !inner.closed {
            inner = cv.wait(inner).unwrap();
        }
        if inner.buf.is_empty() {
            return Ok(0);
        }
        let n = out.len().min(inner.buf.len());
        for slot in out.iter_mut().take(n) {
            *slot = inner.buf.pop_front().unwrap();
        }
        Ok(n)
    }
}

impl Write for PipeWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let (lock, cv) = &*self.state;
        let mut inner = lock.lock().unwrap();
        if inner.closed {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed"));
        }
        inner.buf.extend(data);
        cv.notify_all();
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for PipeWriter {
    fn drop(&mut self) {
        let (lock, cv) = &*self.state;
        let mut inner = lock.lock().unwrap();
        inner.closed = true;
        cv.notify_all();
    }
}

// ---------------------------------------------------------------------------
// 1. Tree-Sitter C++ & Python Syntax Highlighting, Folding & Incremental Edits
// ---------------------------------------------------------------------------

#[test]
fn test_tree_sitter_cpp_highlighting_folding_and_incremental_edit() {
    for ext in ["cpp", "cc", "cxx", "hpp", "h", "hh", ".cpp", ".hpp"] {
        assert_eq!(Language::from_extension(ext), Language::Cpp);
    }
    assert!(Language::Cpp.has_builtin_tree_sitter());

    let src = "\
#include <vector>
namespace telemetry {
class SensorHub {
public:
    int sample(int idx) {
        if (idx < 0) {
            return 0;
        }
        return idx * 2;
    }
};
}";
    let mut ed = CodeEditor::new(src, Language::Cpp);
    let hl = ed.try_highlighter().expect("builtin SyntaxHighlighter");
    assert!(
        hl.tree().is_some(),
        "C++ must parse with native tree-sitter-cpp AST"
    );

    let inc_tokens = ed.tokenize_line(0, "#include <vector>");
    assert!(
        inc_tokens
            .iter()
            .any(|t| t.token_type == TokenType::Macro && t.text == "#include"),
        "expected #include classified as Macro, got {:?}",
        inc_tokens
    );
    assert!(
        inc_tokens
            .iter()
            .any(|t| t.token_type == TokenType::String && t.text == "<vector>"),
        "expected <vector> classified as String, got {:?}",
        inc_tokens
    );

    let ns_tokens = ed.tokenize_line(1, "namespace telemetry {");
    assert!(
        ns_tokens
            .iter()
            .any(|t| t.token_type == TokenType::Keyword && t.text == "namespace"),
        "expected namespace keyword, got {:?}",
        ns_tokens
    );

    // AST code folding with no duplicate start_lines
    let folds = ed.fold_ranges();
    assert!(
        folds.iter().any(|f| f.start_line == 1 && f.end_line == 11),
        "expected namespace fold range 1..=11, got {:?}",
        folds
    );
    assert!(
        folds.iter().any(|f| f.start_line == 4 && f.end_line == 9),
        "expected method fold range 4..=9, got {:?}",
        folds
    );
    let mut start_lines: Vec<usize> = folds.iter().map(|f| f.start_line).collect();
    let total = start_lines.len();
    start_lines.sort_unstable();
    start_lines.dedup();
    assert_eq!(
        start_lines.len(),
        total,
        "AST fold ranges must not contain duplicate start lines"
    );

    // Incremental edit updates AST cleanly
    ed.set_cursor(Position::new(8, 22));
    ed.paste_text(" + 1");
    assert!(ed.text().contains("return idx * 2 + 1;"));
    assert!(ed.try_highlighter().unwrap().tree().is_some());
}

#[test]
fn test_tree_sitter_python_highlighting_folding_and_incremental_edit() {
    for ext in ["py", "pyi", ".py"] {
        assert_eq!(Language::from_extension(ext), Language::Python);
    }
    assert!(Language::Python.has_builtin_tree_sitter());

    let src = "\
@staticmethod
class Planner:
    def compute(self, steps: int) -> int:
        total = 0
        for i in range(steps):
            if i > 0:
                total += i
        return total";
    let mut ed = CodeEditor::new(src, Language::Python);
    assert!(
        ed.try_highlighter().unwrap().tree().is_some(),
        "Python must parse with native tree-sitter-python AST"
    );

    let def_tokens = ed.tokenize_line(2, "    def compute(self, steps: int) -> int:");
    assert!(
        def_tokens
            .iter()
            .any(|t| t.token_type == TokenType::Keyword && t.text == "def"),
        "expected def keyword, got {:?}",
        def_tokens
    );
    assert!(
        def_tokens
            .iter()
            .any(|t| t.token_type == TokenType::Function && t.text == "compute"),
        "expected compute function name, got {:?}",
        def_tokens
    );

    let folds = ed.fold_ranges();
    assert!(
        folds.iter().any(|f| f.start_line == 1 && f.end_line >= 6),
        "expected class fold range, got {:?}",
        folds
    );
    assert!(
        folds.iter().any(|f| f.start_line == 2 && f.end_line >= 6),
        "expected def fold range, got {:?}",
        folds
    );
    assert!(
        folds.iter().any(|f| f.start_line == 4 && f.end_line >= 6),
        "expected for-loop fold range, got {:?}",
        folds
    );

    // Incremental edit
    ed.set_cursor(Position::new(7, 20));
    ed.paste_text(" + 1");
    assert!(ed.text().contains("return total + 1"));
    assert!(ed.try_highlighter().unwrap().tree().is_some());
}

#[test]
fn test_register_builtin_syntax_languages() {
    let reg = LanguageRegistry::new();
    register_builtin_syntax_languages(&reg);
    assert_eq!(reg.detect_language("src/main.cpp"), LanguageId::new("cpp"));
    assert_eq!(reg.detect_language("include/nav.hpp"), LanguageId::new("cpp"));
    assert_eq!(reg.detect_language("scripts/sim.py"), LanguageId::new("python"));
    assert_eq!(reg.detect_language("src/lib.rs"), LanguageId::new("rust"));
    assert_eq!(reg.detect_language("web/app.js"), LanguageId::new("javascript"));

    let mut cpp_provider = reg.create_syntax_provider(&LanguageId::new("cpp"));
    let buf = strata_editor::LineBuffer::from_str("int main() { return 0; }");
    cpp_provider.parse_full(&buf);
    let hl = cpp_provider
        .as_any()
        .and_then(|a| a.downcast_ref::<SyntaxHighlighter>())
        .expect("builtin cpp provider must be SyntaxHighlighter");
    assert!(hl.tree().is_some());
}

// ---------------------------------------------------------------------------
// 2. UTF-16 Coordinates, URI Helpers & Snippet Stripping
// ---------------------------------------------------------------------------

#[test]
fn test_utf16_coordinate_conversion_with_surrogate_pairs() {
    // 'a' (1u16, 1b), '🚀' (2u16, 4b), '中' (1u16, 3b), 'z' (1u16, 1b)
    let line = "a🚀中z";
    assert_eq!(char_col_to_utf16(line, 0), 0);
    assert_eq!(char_col_to_utf16(line, 1), 1);
    assert_eq!(char_col_to_utf16(line, 2), 3);
    assert_eq!(char_col_to_utf16(line, 3), 4);
    assert_eq!(char_col_to_utf16(line, 4), 5);

    assert_eq!(utf16_to_char_col(line, 0), 0);
    assert_eq!(utf16_to_char_col(line, 1), 1);
    assert_eq!(utf16_to_char_col(line, 3), 2);
    assert_eq!(utf16_to_char_col(line, 4), 3);
    assert_eq!(utf16_to_char_col(line, 5), 4);

    assert_eq!(byte_col_to_utf16(line, 5), 3); // after "a🚀" (1+4 bytes)
    assert_eq!(utf16_to_byte_col(line, 3), 5);
    assert_eq!(utf16_to_byte_col(line, 4), 8); // after "a🚀中" (1+4+3 bytes)

    let uri = path_to_file_uri(std::path::Path::new("/tmp/my workspace/main.cpp"));
    assert_eq!(uri, "file:///tmp/my%20workspace/main.cpp");
    assert_eq!(
        file_uri_to_path(&uri),
        Some(PathBuf::from("/tmp/my workspace/main.cpp"))
    );
}

#[test]
fn test_strip_lsp_snippet_placeholders() {
    assert_eq!(
        strip_lsp_snippet("push_back(${1:value}, ${2:count})$0"),
        "push_back(value, count)"
    );
    assert_eq!(strip_lsp_snippet("mode(${1|fast,safe|})"), "mode(fast)");
    assert_eq!(strip_lsp_snippet(r"cost = \$100$0"), "cost = $100");
}

// ---------------------------------------------------------------------------
// 3. Built-In clangd & rust-analyzer Config Builders
// ---------------------------------------------------------------------------

#[test]
fn test_clangd_config_args_and_init_options() {
    assert_eq!(CLANGD_TRIGGER_SEQUENCES, &[".", "->", "::", "<", "/"]);
    let cfg = ClangdConfig::new("/workspace/firmware")
        .with_compile_commands_dir("/workspace/cache/build_db")
        .with_query_driver("/usr/bin/arm-none-eabi-g++")
        .with_background_index(true)
        .with_header_insertion("iwyu")
        .with_extra_args(["--limit-results=200"]);

    let args = cfg.build_args();
    assert!(args.contains(&"--compile-commands-dir=/workspace/cache/build_db".to_string()));
    assert!(args.contains(&"--query-driver=/usr/bin/arm-none-eabi-g++".to_string()));
    assert!(args.contains(&"--background-index".to_string()));
    assert!(args.contains(&"--header-insertion=iwyu".to_string()));
    assert!(args.contains(&"--limit-results=200".to_string()));

    let lsp_cfg = cfg.to_lsp_config();
    assert_eq!(lsp_cfg.language_id, LanguageId::new("cpp"));
    assert_eq!(lsp_cfg.program, "clangd");
    assert_eq!(lsp_cfg.initialization_options["usePlaceholders"], true);
}

#[test]
fn test_rust_analyzer_config_init_options_and_no_std() {
    assert_eq!(RUST_ANALYZER_TRIGGER_SEQUENCES, &[".", "::"]);
    let cfg = RustAnalyzerConfig::new("/workspace/crate")
        .with_cargo_features(RustAnalyzerFeatures::List(vec!["embedded".into()]))
        .with_cargo_all_targets(false)
        .with_cargo_target("thumbv7em-none-eabihf")
        .with_check_on_save(true)
        .with_check_command("clippy")
        .with_proc_macro_enable(true)
        .with_extra_init_options(json!({
            "diagnostics": { "disabled": ["inactive-code"] }
        }));

    let opts = cfg.build_init_options();
    assert_eq!(opts["cargo"]["allTargets"], false);
    assert_eq!(opts["cargo"]["features"], json!(["embedded"]));
    assert_eq!(opts["cargo"]["target"], "thumbv7em-none-eabihf");
    assert_eq!(opts["checkOnSave"], true);
    assert_eq!(opts["check"]["command"], "clippy");
    assert_eq!(opts["procMacro"]["enable"], true);
    assert_eq!(opts["inlayHints"]["typeHints"]["enable"], true);
    assert_eq!(
        opts["diagnostics"]["disabled"],
        json!(["inactive-code"])
    );
}

// ---------------------------------------------------------------------------
// 4. End-to-End Non-Blocking Async LSP Session (In-Process Duplex Pipe)
// ---------------------------------------------------------------------------

fn find_blueprint_attr(node: &NodeBlueprint, key: &str, value: &str) -> bool {
    match node {
        NodeBlueprint::Element {
            attributes,
            children,
            ..
        } => {
            if attributes.iter().any(|a| match a {
                strata_dom::Attribute::Property { key: k, value: v } => k == key && v == value,
                _ => false,
            }) {
                return true;
            }
            children.iter().any(|c| find_blueprint_attr(c, key, value))
        }
        NodeBlueprint::Fragment(children) => {
            children.iter().any(|c| find_blueprint_attr(c, key, value))
        }
        _ => false,
    }
}

fn find_span_style_containing(node: &NodeBlueprint, text_needle: &str, style_needle: &str) -> bool {
    match node {
        NodeBlueprint::Element {
            attributes,
            children,
            ..
        } => {
            let has_text = children.iter().any(|c| matches!(c, NodeBlueprint::Text(t) if t == text_needle));
            if has_text {
                let style_matches = attributes.iter().any(|a| match a {
                    strata_dom::Attribute::Property { key, value } if key == "style" => {
                        value.contains(style_needle)
                    }
                    _ => false,
                });
                if style_matches {
                    return true;
                }
            }
            children
                .iter()
                .any(|c| find_span_style_containing(c, text_needle, style_needle))
        }
        NodeBlueprint::Fragment(children) => children
            .iter()
            .any(|c| find_span_style_containing(c, text_needle, style_needle)),
        _ => false,
    }
}

#[test]
fn test_lsp_end_to_end_cpp_and_rust_intelligence_non_blocking() {
    let (client_read, mut server_write) = memory_pipe();
    let (server_read, client_write) = memory_pipe();

    let saw_did_open = Arc::new(AtomicUsize::new(0));
    let saw_incremental_change = Arc::new(AtomicUsize::new(0));
    let saw_did_save = Arc::new(AtomicUsize::new(0));
    let saw_progress_ack = Arc::new(AtomicUsize::new(0));
    let saw_did_open_s = Arc::clone(&saw_did_open);
    let saw_inc_s = Arc::clone(&saw_incremental_change);
    let saw_save_s = Arc::clone(&saw_did_save);
    let saw_ack_s = Arc::clone(&saw_progress_ack);

    let server_thread = thread::spawn(move || {
        let mut reader = BufReader::new(server_read);
        while let Ok(Some(msg)) = strata_editor::lsp::read_lsp_message(&mut reader) {
            let method = msg.get("method").and_then(Value::as_str);
            let id = msg.get("id").cloned();

            // Client response to our server-initiated request
            if method.is_none() && id == Some(json!(9001)) {
                saw_ack_s.fetch_add(1, Ordering::SeqCst);
                continue;
            }

            match method {
                Some("initialize") => {
                    // Send a server-initiated request first to verify client auto-reply
                    let srv_req = json!({
                        "jsonrpc": "2.0",
                        "id": 9001,
                        "method": "window/workDoneProgress/create",
                        "params": { "token": "indexing" }
                    });
                    let _ = strata_editor::lsp::write_lsp_message(&mut server_write, &srv_req);

                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "capabilities": {
                                "positionEncoding": "utf-16",
                                "textDocumentSync": 2,
                                "completionProvider": { "triggerCharacters": [".", ">", ":", "<", "/"] },
                                "hoverProvider": true,
                                "definitionProvider": true,
                                "signatureHelpProvider": { "triggerCharacters": ["(", ","] },
                                "codeActionProvider": true,
                                "inlayHintProvider": true,
                                "documentSymbolProvider": true,
                                "documentFormattingProvider": true
                            }
                        }
                    });
                    let _ = strata_editor::lsp::write_lsp_message(&mut server_write, &resp);
                }
                Some("textDocument/didOpen") => {
                    saw_did_open_s.fetch_add(1, Ordering::SeqCst);
                    let uri = msg["params"]["textDocument"]["uri"]
                        .as_str()
                        .unwrap()
                        .to_string();
                    // Push a column-scoped diagnostic on line 1 cols 4..10 ("broken")
                    let diag = json!({
                        "jsonrpc": "2.0",
                        "method": "textDocument/publishDiagnostics",
                        "params": {
                            "uri": uri,
                            "version": 0,
                            "diagnostics": [{
                                "range": {
                                    "start": { "line": 1, "character": 4 },
                                    "end": { "line": 1, "character": 10 }
                                },
                                "severity": 1,
                                "code": "E0001",
                                "source": "clangd",
                                "message": "use of undeclared identifier 'broken'"
                            }]
                        }
                    });
                    let _ = strata_editor::lsp::write_lsp_message(&mut server_write, &diag);
                }
                Some("textDocument/didChange") => {
                    if msg["params"]["contentChanges"][0].get("range").is_some() {
                        saw_inc_s.fetch_add(1, Ordering::SeqCst);
                    }
                }
                Some("textDocument/didSave") => {
                    saw_save_s.fetch_add(1, Ordering::SeqCst);
                }
                Some("textDocument/completion") => {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "isIncomplete": false,
                            "items": [{
                                "label": "<vector>",
                                "kind": 9,
                                "detail": "Standard dynamic array header",
                                "insertTextFormat": 2,
                                "textEdit": {
                                    "range": {
                                        "start": { "line": 0, "character": 9 },
                                        "end": { "line": 0, "character": 10 }
                                    },
                                    "newText": "<vector>$0"
                                }
                            }]
                        }
                    });
                    let _ = strata_editor::lsp::write_lsp_message(&mut server_write, &resp);
                }
                Some("textDocument/hover") => {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "contents": {
                                "kind": "markdown",
                                "value": "```cpp\nint compute(int x)\n```\nComputes scaled value."
                            }
                        }
                    });
                    let _ = strata_editor::lsp::write_lsp_message(&mut server_write, &resp);
                }
                Some("textDocument/definition") => {
                    let uri = msg["params"]["textDocument"]["uri"].as_str().unwrap();
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": [{
                            "uri": uri,
                            "range": {
                                "start": { "line": 2, "character": 4 },
                                "end": { "line": 2, "character": 11 }
                            }
                        }]
                    });
                    let _ = strata_editor::lsp::write_lsp_message(&mut server_write, &resp);
                }
                Some("textDocument/signatureHelp") => {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "signatures": [{
                                "label": "int compute(int x, int y)",
                                "documentation": "Scales x by y",
                                "parameters": [
                                    { "label": "int x" },
                                    { "label": "int y" }
                                ]
                            }],
                            "activeSignature": 0,
                            "activeParameter": 0
                        }
                    });
                    let _ = strata_editor::lsp::write_lsp_message(&mut server_write, &resp);
                }
                Some("textDocument/codeAction") => {
                    let uri = msg["params"]["textDocument"]["uri"].as_str().unwrap();
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": [{
                            "title": "Replace 'broken' with 'fixed'",
                            "kind": "quickfix",
                            "isPreferred": true,
                            "edit": {
                                "changes": {
                                    uri: [{
                                        "range": {
                                            "start": { "line": 1, "character": 4 },
                                            "end": { "line": 1, "character": 10 }
                                        },
                                        "newText": "fixed"
                                    }]
                                }
                            }
                        }]
                    });
                    let _ = strata_editor::lsp::write_lsp_message(&mut server_write, &resp);
                }
                Some("textDocument/inlayHint") => {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": [{
                            "position": { "line": 2, "character": 8 },
                            "label": ": int",
                            "kind": 1
                        }]
                    });
                    let _ = strata_editor::lsp::write_lsp_message(&mut server_write, &resp);
                }
                Some("shutdown") => {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": null
                    });
                    let _ = strata_editor::lsp::write_lsp_message(&mut server_write, &resp);
                }
                Some("exit") => break,
                _ => {}
            }
        }
    });

    let wakeup_hits = Arc::new(AtomicUsize::new(0));
    let wakeup_hits_c = Arc::clone(&wakeup_hits);
    let cfg = LspClientConfig {
        language_id: LanguageId::new("cpp"),
        program: "mock-clangd".to_string(),
        args: Vec::new(),
        workspace_root: PathBuf::from("/workspace"),
        initialization_options: json!({}),
        env: Vec::new(),
        on_wakeup: Some(Arc::new(move || {
            wakeup_hits_c.fetch_add(1, Ordering::SeqCst);
        })),
    };
    let transport = LspIoTransport::from_streams(Box::new(client_read), Box::new(client_write));
    let client = LspClient::from_transport(cfg, transport);

    // Wait for Ready handshake
    let deadline = Instant::now() + Duration::from_secs(2);
    while !client.is_ready() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(client.state(), LspClientState::Ready);
    assert!(wakeup_hits.load(Ordering::SeqCst) >= 1);

    let uri = "file:///workspace/main.cpp";
    let handle = CodeEditorHandle::new("#include <\nint broken = 0;\nint compute(int x) { return x; }", Language::Cpp);
    handle.attach_lsp(Arc::clone(&client), uri, "cpp");

    // Wait for push diagnostics & inlay hints via non-blocking poll_intelligence
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        handle.poll_intelligence(None);
        let has_diag = handle.with_editor(|e| {
            e.diagnostics()
                .all_sorted()
                .iter()
                .any(|d| d.source.as_deref() == Some("clangd"))
        });
        let has_inlay = handle.with_editor(|e| !e.decorations().inlay_hints_on_line(2).is_empty());
        if has_diag && has_inlay {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(saw_did_open.load(Ordering::SeqCst), 1);
    assert_eq!(saw_progress_ack.load(Ordering::SeqCst), 1);
    handle.with_editor(|e| {
        let clangd_diag = e
            .diagnostics()
            .all_sorted()
            .into_iter()
            .find(|d| d.source.as_deref() == Some("clangd"))
            .expect("pushed clangd diagnostic must be present");
        assert_eq!(clangd_diag.severity, DiagnosticSeverity::Error);
        assert!(clangd_diag.message.contains("broken"));
        let hints = e.decorations().inlay_hints_on_line(2);
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].label, ": int");
    });

    // Verify exact column-scoped squiggle rendering in render_interactive_editor
    let opts = CodeEditorOptions {
        viewport_height: Some(300.0),
        document_uri: Some(uri.to_string()),
        lsp_client: Some(Arc::clone(&client)),
        ..CodeEditorOptions::default()
    };
    let bp = render_interactive_editor(&handle, &opts);
    assert!(
        find_span_style_containing(&bp, "broken", "border-bottom: 2px dotted"),
        "offending identifier 'broken' must have dotted diagnostic squiggle"
    );
    assert!(
        !find_span_style_containing(&bp, "int", "border-bottom: 2px dotted"),
        "non-offending keyword 'int' on same line must NOT be underlined"
    );

    // Completion with LSP textEdit (`#include <` -> `#include <vector>`)
    handle.with_editor_mut(|e| {
        e.set_cursor(Position::new(0, 10));
        e.push_intelligence_request(EditorIntelligenceRequest::Completion {
            pos: Position::new(0, 10),
            trigger: Some("<".to_string()),
        });
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        handle.poll_intelligence(None);
        if handle.with_editor(|e| e.decorations().completion.visible) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let accepted = handle.with_editor_mut(CodeEditor::accept_completion);
    assert_eq!(accepted.as_deref(), Some("<vector>"));
    assert!(handle.text().starts_with("#include <vector>\n"));

    // Flush incremental TextEditDelta -> textDocument/didChange
    handle.poll_intelligence(None);
    let deadline = Instant::now() + Duration::from_secs(2);
    while saw_incremental_change.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(saw_incremental_change.load(Ordering::SeqCst) >= 1);

    // CodeAction (`Ctrl+.`) quick-fix replaces 'broken' with 'fixed'
    handle.with_editor_mut(|e| {
        e.set_cursor(Position::new(1, 5));
        let mut ev = Event::new(EventType::KeyDown);
        ev.ctrl_key = true;
        ev.key = ".".to_string();
        assert!(e.handle_key_event(&ev));
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        handle.poll_intelligence(None);
        if handle.with_editor(|e| e.decorations().code_actions.visible) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let bp_ca = render_interactive_editor(&handle, &opts);
    assert!(find_blueprint_attr(
        &bp_ca,
        "data-editor-code-action-popup",
        "true"
    ));
    let applied = handle.with_editor_mut(CodeEditor::accept_code_action);
    assert_eq!(
        applied.as_ref().map(|a| a.title.as_str()),
        Some("Replace 'broken' with 'fixed'")
    );
    assert!(handle.text().contains("int fixed = 0;"));

    // SignatureHelp (`Ctrl+Shift+Space`)
    handle.with_editor_mut(|e| {
        let mut ev = Event::new(EventType::KeyDown);
        ev.ctrl_key = true;
        ev.shift_key = true;
        ev.key = " ".to_string();
        assert!(e.handle_key_event(&ev));
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        handle.poll_intelligence(None);
        if handle.with_editor(|e| e.decorations().signature_help.visible) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let bp_sh = render_interactive_editor(&handle, &opts);
    assert!(find_blueprint_attr(
        &bp_sh,
        "data-editor-signature-help-popup",
        "true"
    ));

    // Go-to-Definition (`F12`) jumps cursor & fires callback
    let def_hit: Rc<Mutex<Option<SourceLocation>>> = Rc::new(Mutex::new(None));
    let def_hit_c = Rc::clone(&def_hit);
    let on_def: Rc<dyn Fn(SourceLocation)> = Rc::new(move |loc| {
        *def_hit_c.lock().unwrap() = Some(loc);
    });
    handle.with_editor_mut(|e| {
        let mut ev = Event::new(EventType::KeyDown);
        ev.key = "F12".to_string();
        assert!(e.handle_key_event(&ev));
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        handle.poll_intelligence(Some(&on_def));
        if def_hit.lock().unwrap().is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let resolved_def = def_hit.lock().unwrap().clone().expect("definition callback");
    assert_eq!(resolved_def.line, 2);
    assert_eq!(resolved_def.col, 4);

    // LanguageRegistry integration via register_clangd_extension & register_rust_analyzer_extension
    let reg = LanguageRegistry::new();
    let _cpp_adapter = register_clangd_extension(&reg, Arc::clone(&client));
    let _rs_adapter = register_rust_analyzer_extension(&reg, Arc::clone(&client));
    assert_eq!(
        reg.completion_trigger_sequences(&LanguageId::new("cpp")),
        CLANGD_TRIGGER_SEQUENCES
    );
    assert_eq!(
        reg.completion_trigger_sequences(&LanguageId::new("rust")),
        RUST_ANALYZER_TRIGGER_SEQUENCES
    );
    let ctx = RequestContext::new(uri, "/workspace");
    let hover = reg
        .provide_hover_with_context(&LanguageId::new("cpp"), &handle.text(), Position::new(2, 5), &ctx)
        .expect("hover via LanguageRegistry");
    assert!(hover.markdown.contains("Computes scaled value."));

    // Save & clean shutdown
    handle.notify_lsp_saved(true);
    let deadline = Instant::now() + Duration::from_secs(2);
    while saw_did_save.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(saw_did_save.load(Ordering::SeqCst), 1);

    handle.detach_lsp();
    client.shutdown();
    let _ = server_thread.join();
}

#[test]
fn test_lsp_child_process_stdio_transport_roundtrip() {
    // Verify real child process spawning, Content-Length framing, stderr ring buffer,
    // initialize handshake, and clean teardown using python3 if available.
    let probe = std::process::Command::new("python3")
        .arg("--version")
        .output();
    if probe.is_err() {
        return;
    }

    let script = r#"
import sys, json

sys.stderr.write("mock-lsp-boot\n")
sys.stderr.flush()

def read_msg():
    headers = {}
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        s = line.decode("ascii", errors="ignore").strip()
        if not s:
            break
        if ":" in s:
            k, v = s.split(":", 1)
            headers[k.strip().lower()] = v.strip()
    n = int(headers.get("content-length", "0"))
    if n <= 0:
        return None
    body = sys.stdin.buffer.read(n)
    return json.loads(body.decode("utf-8"))

def write_msg(obj):
    raw = json.dumps(obj).encode("utf-8")
    sys.stdout.buffer.write(f"Content-Length: {len(raw)}\r\n\r\n".encode("ascii") + raw)
    sys.stdout.buffer.flush()

while True:
    msg = read_msg()
    if msg is None:
        break
    m = msg.get("method")
    if m == "initialize":
        write_msg({"jsonrpc": "2.0", "id": msg["id"], "result": {"capabilities": {"hoverProvider": True}}})
    elif m == "shutdown":
        write_msg({"jsonrpc": "2.0", "id": msg["id"], "result": None})
    elif m == "exit":
        break
"#;

    let cfg = LspClientConfig {
        language_id: LanguageId::new("rust"),
        program: "python3".to_string(),
        args: vec!["-u".to_string(), "-c".to_string(), script.to_string()],
        workspace_root: std::env::temp_dir(),
        initialization_options: json!({}),
        env: Vec::new(),
        on_wakeup: None,
    };
    let client = LspClient::start(cfg).expect("python3 mock LSP must spawn");
    let deadline = Instant::now() + Duration::from_secs(3);
    while !client.is_ready() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(client.state(), LspClientState::Ready);
    assert!(client.capabilities().supports_hover);
    assert!(
        client.recent_stderr().iter().any(|l| l.contains("mock-lsp-boot")),
        "stderr drain thread should capture child stderr line, got {:?}",
        client.recent_stderr()
    );
    client.shutdown();
}
