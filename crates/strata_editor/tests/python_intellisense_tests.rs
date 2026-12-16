//! Integration tests for `CompletionItemKind::Class`, built-in Python LSP extensions
//! (`basedpyright-langserver`, `pyright-langserver`, `pylsp`), virtual `.pyi` stub
//! materialization, `workspace/configuration` section resolution, and the pure-Rust
//! `PythonFallbackProvider`.

use std::io::{BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use strata_editor::lsp::{read_lsp_message, write_lsp_message};
use strata_editor::{
    register_pylsp_extension, register_pyright_extension, CompletionItemKind, CompletionProvider,
    LanguageId, LanguageRegistry, LspClient, LspIoTransport, Position, PyrightConfig,
    PythonLspBackend, PythonLspConfig, RequestContext, SymbolKind, VirtualPythonStub,
    PYTHON_TRIGGER_SEQUENCES,
};

struct BytePipe {
    buf: Arc<(Mutex<PipeState>, std::sync::Condvar)>,
}

struct PipeState {
    data: std::collections::VecDeque<u8>,
    closed: bool,
}

fn byte_pipe() -> (BytePipeWriter, BytePipeReader) {
    let shared = Arc::new((
        Mutex::new(PipeState {
            data: std::collections::VecDeque::new(),
            closed: false,
        }),
        std::sync::Condvar::new(),
    ));
    (
        BytePipeWriter(BytePipe {
            buf: Arc::clone(&shared),
        }),
        BytePipeReader(BytePipe { buf: shared }),
    )
}

struct BytePipeWriter(BytePipe);
struct BytePipeReader(BytePipe);

impl Write for BytePipeWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let (lock, cv) = &*self.0.buf;
        let mut st = lock.lock().unwrap();
        st.data.extend(buf);
        cv.notify_all();
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for BytePipeWriter {
    fn drop(&mut self) {
        let (lock, cv) = &*self.0.buf;
        let mut st = lock.lock().unwrap();
        st.closed = true;
        cv.notify_all();
    }
}

impl Read for BytePipeReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let (lock, cv) = &*self.0.buf;
        let mut st = lock.lock().unwrap();
        while st.data.is_empty() && !st.closed {
            st = cv.wait(st).unwrap();
        }
        if st.data.is_empty() && st.closed {
            return Ok(0);
        }
        let n = buf.len().min(st.data.len());
        for slot in buf.iter_mut().take(n) {
            *slot = st.data.pop_front().unwrap();
        }
        Ok(n)
    }
}

#[test]
fn test_completion_item_kind_class_badge() {
    assert_eq!(CompletionItemKind::Class.short_badge(), "cl");
    assert_eq!(CompletionItemKind::Struct.short_badge(), "st");
}

#[test]
fn test_python_lsp_config_backends_extra_paths_and_virtual_stubs() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let temp_root = std::env::temp_dir().join(format!("strata-py-lsp-test-{unique}"));
    let stub_dir = temp_root.join("stubs");
    let extra_lib = temp_root.join("extra_lib");

    // 1. BasedPyright (default) with extra_paths and virtual .pyi stubs
    let cfg = PyrightConfig::new(&temp_root)
        .with_extra_path(&extra_lib)
        .with_stub_dir(&stub_dir)
        .with_virtual_stub(
            "host_sdk",
            "class SensorBus:\n    def read(self, channel: int) -> float: ...\n",
        )
        .with_virtual_stub("pkg/helpers.pyi", "def clamp(v: float, lo: float, hi: float) -> float: ...\n")
        .with_type_checking_mode("strict");

    assert_eq!(cfg.backend, PythonLspBackend::BasedPyright);
    assert_eq!(cfg.binary_path, "basedpyright-langserver");
    assert_eq!(cfg.build_args(), vec!["--stdio"]);
    assert_eq!(cfg.virtual_stubs[0].relative_path, PathBuf::from("host_sdk.pyi"));
    assert_eq!(cfg.virtual_stubs[1].relative_path, PathBuf::from("pkg/helpers.pyi"));

    let materialized = cfg
        .materialize_virtual_stubs()
        .expect("materialize stubs")
        .expect("stub dir should be Some");
    assert_eq!(materialized, stub_dir);
    assert!(stub_dir.join("host_sdk.pyi").is_file());
    assert!(stub_dir.join("pkg/helpers.pyi").is_file());

    let init_opts = cfg.build_init_options();
    let py_extra = init_opts["python"]["analysis"]["extraPaths"]
        .as_array()
        .expect("python.analysis.extraPaths array");
    assert_eq!(py_extra.len(), 2);
    assert_eq!(py_extra[0].as_str().unwrap(), stub_dir.to_string_lossy());
    assert_eq!(py_extra[1].as_str().unwrap(), extra_lib.to_string_lossy());
    assert_eq!(
        init_opts["python"]["analysis"]["typeCheckingMode"].as_str(),
        Some("strict")
    );
    assert_eq!(
        init_opts["basedpyright"]["analysis"]["stubPath"].as_str(),
        Some(stub_dir.to_string_lossy().as_ref())
    );
    assert_eq!(
        init_opts["pylsp"]["plugins"]["jedi"]["extra_paths"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let lsp_cfg = cfg.to_lsp_config();
    assert_eq!(lsp_cfg.language_id, LanguageId::new("python"));
    assert!(lsp_cfg
        .env
        .iter()
        .any(|(k, v)| k == "PYTHONPATH" && v.contains(&*stub_dir.to_string_lossy())));

    // 2. Pyright backend
    let pyright_cfg = PythonLspConfig::pyright(&temp_root);
    assert_eq!(pyright_cfg.binary_path, "pyright-langserver");
    assert_eq!(pyright_cfg.build_args(), vec!["--stdio"]);

    // 3. Pylsp backend
    let pylsp_cfg = PythonLspConfig::pylsp(&temp_root);
    assert_eq!(pylsp_cfg.binary_path, "pylsp");
    assert!(pylsp_cfg.build_args().is_empty());

    // 4. Reject path traversal in virtual stubs
    let bad_cfg = PythonLspConfig::new(&temp_root)
        .with_stub_dir(&stub_dir)
        .with_virtual_stubs([VirtualPythonStub::new("../escape.pyi", "x: int\n")]);
    assert!(bad_cfg.materialize_virtual_stubs().is_err());

    let _ = std::fs::remove_dir_all(&temp_root);
}

#[test]
fn test_python_lsp_extension_class_completion_and_workspace_configuration() {
    let (client_to_server_w, client_to_server_r) = byte_pipe();
    let (server_to_client_w, server_to_client_r) = byte_pipe();

    let received_config_reply: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
    let config_slot = Arc::clone(&received_config_reply);

    // Spawn mock Python LSP server verifying `workspace/configuration` section resolution
    // and returning a `CompletionItemKind::Class` (LSP kind = 7) item.
    let server_thread = thread::spawn(move || {
        let mut reader = BufReader::new(client_to_server_r);
        let mut writer = server_to_client_w;

        while let Ok(Some(msg)) = read_lsp_message(&mut reader) {
            let method = msg.get("method").and_then(Value::as_str);
            let id = msg.get("id").and_then(Value::as_i64);

            match method {
                Some("initialize") => {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "capabilities": {
                                "positionEncoding": "utf-8",
                                "textDocumentSync": 2,
                                "completionProvider": {
                                    "triggerCharacters": [".", "@"]
                                },
                                "hoverProvider": true,
                                "signatureHelpProvider": {
                                    "triggerCharacters": ["(", ","]
                                }
                            }
                        }
                    });
                    let _ = write_lsp_message(&mut writer, &resp);
                }
                Some("initialized") => {
                    // Request nested configuration sections like Pyright/BasedPyright does
                    let req = json!({
                        "jsonrpc": "2.0",
                        "id": 9001,
                        "method": "workspace/configuration",
                        "params": {
                            "items": [
                                { "section": "python.analysis" },
                                { "section": "basedpyright.analysis" }
                            ]
                        }
                    });
                    let _ = write_lsp_message(&mut writer, &req);
                }
                Some("textDocument/completion") => {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": {
                            "isIncomplete": false,
                            "items": [
                                {
                                    "label": "SensorController",
                                    "kind": 7,
                                    "detail": "class SensorController",
                                    "documentation": "Controls attached sensors."
                                },
                                {
                                    "label": "read_sample",
                                    "kind": 3,
                                    "detail": "(channel: int) -> float"
                                }
                            ]
                        }
                    });
                    let _ = write_lsp_message(&mut writer, &resp);
                }
                Some("shutdown") => {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id.unwrap(),
                        "result": Value::Null
                    });
                    let _ = write_lsp_message(&mut writer, &resp);
                    break;
                }
                None if id == Some(9001) => {
                    *config_slot.lock().unwrap() = msg.get("result").cloned();
                }
                _ => {}
            }
        }
    });

    let cfg = PyrightConfig::new("/tmp/mock-py-workspace")
        .with_extra_path("/tmp/mock-py-workspace/sdk_stubs");
    let transport = LspIoTransport::from_streams(
        Box::new(server_to_client_r),
        Box::new(client_to_server_w),
    );
    let client = LspClient::from_transport(cfg.to_lsp_config(), transport);

    let deadline = Instant::now() + Duration::from_secs(3);
    while !client.is_ready() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(client.is_ready(), "Python LSP client should reach Ready");

    // Wait briefly for the server's workspace/configuration round-trip
    let cfg_deadline = Instant::now() + Duration::from_secs(2);
    while received_config_reply.lock().unwrap().is_none() && Instant::now() < cfg_deadline {
        thread::sleep(Duration::from_millis(5));
    }
    let cfg_reply = received_config_reply
        .lock()
        .unwrap()
        .clone()
        .expect("workspace/configuration reply");
    let arr = cfg_reply.as_array().expect("configuration array");
    assert_eq!(arr.len(), 2);
    assert_eq!(
        arr[0]["extraPaths"][0].as_str(),
        Some("/tmp/mock-py-workspace/sdk_stubs")
    );
    assert_eq!(
        arr[1]["extraPaths"][0].as_str(),
        Some("/tmp/mock-py-workspace/sdk_stubs")
    );

    // Register via both helper names to confirm API parity
    let registry = LanguageRegistry::new();
    let _pylsp_adapter = register_pylsp_extension(&registry, Arc::clone(&client));
    let registry = LanguageRegistry::new();
    let adapter = register_pyright_extension(&registry, Arc::clone(&client));
    assert_eq!(adapter.language_id(), LanguageId::new("python"));
    assert_eq!(PYTHON_TRIGGER_SEQUENCES, &[".", "@"]);

    let ctx = RequestContext::new("file:///tmp/mock-py-workspace/main.py", "/tmp/mock-py-workspace");
    let items = registry.provide_completions_with_context(
        &LanguageId::new("python"),
        "import sdk\nsdk.",
        Position::new(1, 4),
        &ctx,
    );
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].label, "SensorController");
    assert_eq!(items[0].kind, CompletionItemKind::Class);
    assert_eq!(items[1].label, "read_sample");
    assert_eq!(items[1].kind, CompletionItemKind::Function);

    client.shutdown();
    let _ = server_thread.join();
}

#[test]
fn test_python_fallback_provider_completions_hover_signature_help_and_symbols() {
    let registry = LanguageRegistry::new();
    registry.register_python_fallback();
    let py = LanguageId::new("python");

    let source = r#"import math

MAX_RATE = 120

class FlightPlanner:
    """Computes smooth trajectories between waypoints."""

    def __init__(self, origin: str, speed: float = 10.0):
        self.origin = origin
        self.speed = speed

    def plan_leg(self, target: str, altitude: float) -> float:
        """Estimate leg duration in seconds."""
        return altitude / self.speed

def compute_velocity(distance: float, elapsed: float) -> float:
    """Calculate average velocity."""
    return distance / elapsed

result = compute_velocity(42.0, )
planner = FlightPlanner("home", )
idx_iter = enumerate([], )
com
"#;

    // 1. Completions: prefix "com" -> local `compute_velocity` prioritized
    let comps = registry.provide_completions(&py, source, Position::new(22, 3));
    assert!(
        comps.iter().any(|c| c.label == "compute_velocity" && c.kind == CompletionItemKind::Function),
        "Expected local function `compute_velocity` in completions: {comps:?}"
    );

    // 2. Completions: empty prefix -> includes local class (`CompletionItemKind::Class`),
    //    local constant, stdlib builtins, and keywords
    let all_comps = registry.provide_completions(&py, source, Position::new(23, 0));
    assert!(all_comps
        .iter()
        .any(|c| c.label == "FlightPlanner" && c.kind == CompletionItemKind::Class));
    assert!(all_comps
        .iter()
        .any(|c| c.label == "MAX_RATE" && c.kind == CompletionItemKind::Constant));
    assert!(all_comps
        .iter()
        .any(|c| c.label == "math" && c.kind == CompletionItemKind::Module));
    assert!(all_comps
        .iter()
        .any(|c| c.label == "ValueError" && c.kind == CompletionItemKind::Class));
    assert!(all_comps
        .iter()
        .any(|c| c.label == "print" && c.kind == CompletionItemKind::Function));
    assert!(all_comps
        .iter()
        .any(|c| c.label == "async" && c.kind == CompletionItemKind::Keyword));

    // 3. Hover: local function with docstring
    let hover_fn = registry
        .provide_hover(&py, source, Position::new(19, 12))
        .expect("hover on compute_velocity");
    assert_eq!(hover_fn.title, "compute_velocity");
    assert!(hover_fn.markdown.contains("Calculate average velocity."));

    // 4. Hover: local class with docstring
    let hover_cls = registry
        .provide_hover(&py, source, Position::new(20, 14))
        .expect("hover on FlightPlanner");
    assert_eq!(hover_cls.title, "FlightPlanner");
    assert!(hover_cls
        .markdown
        .contains("Computes smooth trajectories between waypoints."));

    // 5. Hover: stdlib builtin
    let hover_builtin = registry
        .provide_hover(&py, source, Position::new(21, 14))
        .expect("hover on enumerate");
    assert_eq!(hover_builtin.title, "enumerate");
    assert!(hover_builtin.markdown.contains("enumerate(iterable, start=0)"));

    // 6. Signature help: local function second argument (`compute_velocity(42.0, |)`)
    let sig_fn = registry
        .provide_signature_help(&py, source, Position::new(19, 32), &RequestContext::default())
        .expect("signature help on compute_velocity");
    assert_eq!(sig_fn.active_parameter, Some(1));
    assert_eq!(sig_fn.signatures[0].parameters.len(), 2);
    assert_eq!(sig_fn.signatures[0].parameters[1].label, "elapsed: float");

    // 7. Signature help: local class constructor (`FlightPlanner("home", |)`) skips `self`
    let sig_cls = registry
        .provide_signature_help(&py, source, Position::new(20, 32), &RequestContext::default())
        .expect("signature help on FlightPlanner");
    assert_eq!(sig_cls.active_parameter, Some(1));
    assert_eq!(sig_cls.signatures[0].parameters.len(), 2);
    assert_eq!(sig_cls.signatures[0].parameters[0].label, "origin: str");
    assert_eq!(sig_cls.signatures[0].parameters[1].label, "speed: float = 10.0");

    // 8. Signature help: stdlib builtin (`enumerate([], |)`)
    let sig_builtin = registry
        .provide_signature_help(&py, source, Position::new(21, 25), &RequestContext::default())
        .expect("signature help on enumerate");
    assert_eq!(sig_builtin.active_parameter, Some(1));
    assert_eq!(sig_builtin.signatures[0].parameters[1].label, "start=0");

    // 9. Document symbols: class with nested method children + top-level function
    let symbols = registry.provide_symbols(&py, source);
    let cls_sym = symbols
        .iter()
        .find(|s| s.name == "FlightPlanner" && s.kind == SymbolKind::Class)
        .expect("FlightPlanner document symbol");
    assert!(cls_sym
        .children
        .iter()
        .any(|m| m.name == "plan_leg" && m.kind == SymbolKind::Method));
    assert!(symbols
        .iter()
        .any(|s| s.name == "compute_velocity" && s.kind == SymbolKind::Function));
}
