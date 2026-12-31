//! UX tests for hover popups, signature help, code actions, Ctrl+Hover, context menu,
//! Go to Line, async LSP behavior, and inlay hint coordinate offsets.

#[cfg(all(feature = "builtin-lsp", unix))]
use std::cell::RefCell;
use std::rc::Rc;

use strata_dom::{Attribute, Event, EventType, NodeBlueprint};

use crate::code_editor::RenderWhitespace;
use crate::cursor::Position;
use crate::decorations::{CodeActionPopupState, HoverPopupState, SignatureHelpPopupState};
#[cfg(all(feature = "builtin-lsp", unix))]
use crate::language::LanguageId;
use crate::language::{
    CodeAction, HoverInfo, InlayHint, LanguageRegistry, SignatureHelp, SignatureInformation,
};
use crate::syntax::Language;
use crate::theme::EditorTheme;
use crate::widget::render::compute_gutter_width;
use crate::widget::spans::{build_themed_line_spans_ex, measure_mono_prefix_width};
use crate::widget::{CodeEditorHandle, CodeEditorOptions};

fn find_by_attr<'a>(
    bp: &'a NodeBlueprint,
    attr_key: &str,
    attr_val: &str,
) -> Option<&'a NodeBlueprint> {
    match bp {
        NodeBlueprint::Element {
            attributes,
            children,
            ..
        } => {
            if attributes.iter().any(|a| {
                matches!(a, Attribute::Property { key, value } if key == attr_key && value == attr_val)
            }) {
                return Some(bp);
            }
            for child in children {
                if let Some(found) = find_by_attr(child, attr_key, attr_val) {
                    return Some(found);
                }
            }
            None
        }
        NodeBlueprint::Fragment(children) => {
            for child in children {
                if let Some(found) = find_by_attr(child, attr_key, attr_val) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn count_attr(bp: &NodeBlueprint, attr_key: &str, attr_val: &str) -> usize {
    match bp {
        NodeBlueprint::Element {
            attributes,
            children,
            ..
        } => {
            let here = attributes.iter().any(|a| {
                matches!(a, Attribute::Property { key, value } if key == attr_key && value == attr_val)
            }) as usize;
            here + children
                .iter()
                .map(|c| count_attr(c, attr_key, attr_val))
                .sum::<usize>()
        }
        NodeBlueprint::Fragment(children) => children
            .iter()
            .map(|c| count_attr(c, attr_key, attr_val))
            .sum(),
        _ => 0,
    }
}

fn collect_text(bp: &NodeBlueprint, out: &mut String) {
    match bp {
        NodeBlueprint::Text(s) => out.push_str(s),
        NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
            for c in children {
                collect_text(c, out);
            }
        }
        _ => {}
    }
}

fn dispatch_listener(bp: &NodeBlueprint, ev_type: EventType, ev: Event) -> Event {
    if let NodeBlueprint::Element { attributes, .. } = bp {
        let handler = attributes
            .iter()
            .find_map(|a| match a {
                Attribute::EventListener { event, handler } if *event == ev_type => Some(handler),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {ev_type:?} listener"));
        handler(ev.clone());
    } else {
        panic!("expected element node");
    }
    ev
}

fn classes_str(bp: &NodeBlueprint) -> String {
    if let NodeBlueprint::Element { classes, .. } = bp {
        classes.join(" ")
    } else {
        String::new()
    }
}

#[test]
fn hover_popup_renders_markdown_dedupes_title_scrolls_and_stops_propagation() {
    let handle = CodeEditorHandle::new("let foo = 1;\n", Language::Rust);
    handle.with_editor_mut(|ed| {
        ed.decorations_mut().hover = HoverPopupState::show(
            0,
            4,
            HoverInfo {
                title: "### `foo`".to_string(),
                markdown: "### `foo`\n## Details\nReturns `i32`.\n---\n```rust\nfn foo() -> i32 {}\n```".to_string(),
                range: None,
            },
        );
    });

    let tree = handle.render_interactive(&CodeEditorOptions::default());
    let popup = find_by_attr(&tree, "data-editor-hover-popup", "true").expect("hover popup");
    let cls = classes_str(popup);
    assert!(cls.contains("max-h-[260px]"), "hover classes: {cls}");
    assert!(cls.contains("overflow-y-auto"), "hover classes: {cls}");
    assert!(cls.contains("select-text"), "hover classes: {cls}");

    let mut text = String::new();
    collect_text(popup, &mut text);
    assert!(
        !text.contains("###"),
        "headings must not show raw ###: {text}"
    );
    assert!(
        !text.contains("```"),
        "fences must not show raw backticks: {text}"
    );
    assert!(
        !text.contains("---"),
        "hr must not render literal ---: {text}"
    );
    assert_eq!(
        text.matches("foo").count(),
        2,
        "title + code example only, no duplicate heading: {text}"
    );

    assert_eq!(count_attr(popup, "data-hover-title", "true"), 1);
    assert_eq!(count_attr(popup, "data-hover-heading", "true"), 1);
    assert_eq!(count_attr(popup, "data-hover-inline-code", "true"), 1);
    assert_eq!(count_attr(popup, "data-hover-hr", "true"), 1);
    assert_eq!(count_attr(popup, "data-hover-code-block", "true"), 1);

    let inline_code = find_by_attr(popup, "data-hover-inline-code", "true").unwrap();
    let ic_cls = classes_str(inline_code);
    assert!(
        ic_cls.contains("w-fit") && ic_cls.contains("inline-flex"),
        "inline code must not stretch full-width: {ic_cls}"
    );

    let code_block = find_by_attr(popup, "data-hover-code-block", "true").unwrap();
    let cb_cls = classes_str(code_block);
    assert!(
        cb_cls.contains("shrink-0")
            && cb_cls.contains("break-words")
            && !cb_cls.contains("overflow-x-auto"),
        "code block classes: {cb_cls}"
    );
    assert!(
        format!("{code_block:?}").contains("color: "),
        "code block should be syntax highlighted"
    );

    for ev_type in [EventType::MouseMove, EventType::MouseDown, EventType::Wheel] {
        let ev = dispatch_listener(popup, ev_type, Event::new(ev_type));
        assert!(
            ev.propagation_stopped.get(),
            "{ev_type:?} must stop propagation"
        );
    }
}

#[cfg(feature = "builtin-lsp")]
#[test]
fn lsp_hover_response_leaves_title_empty_and_renders_inline_rows() {
    let val = serde_json::json!({
        "contents": {
            "kind": "markdown",
            "value": "### param `ctx`\n---\nType: `Foo &`\n```cpp\nint x = 1;\n```"
        }
    });
    let info = crate::lsp::protocol::parse_hover_response(
        &val,
        None,
        crate::lsp::PositionEncoding::Utf16,
    )
    .expect("parsed hover");
    assert!(
        info.title.is_empty(),
        "LSP markup hover should leave title empty: {:?}",
        info.title
    );

    let handle = CodeEditorHandle::new("int x = 1;\n", Language::Cpp);
    handle.with_editor_mut(|ed| {
        ed.decorations_mut().hover = HoverPopupState::show(0, 4, info);
    });
    let tree = handle.render_interactive(&CodeEditorOptions::default());
    let popup = find_by_attr(&tree, "data-editor-hover-popup", "true").expect("hover popup");
    assert_eq!(count_attr(popup, "data-hover-title", "true"), 0);
    assert_eq!(count_attr(popup, "data-hover-heading", "true"), 1);
    assert_eq!(count_attr(popup, "data-hover-inline-code", "true"), 2);

    let heading = find_by_attr(popup, "data-hover-heading", "true").unwrap();
    let h_cls = classes_str(heading);
    assert!(
        h_cls.contains("flex-row")
            && h_cls.contains("flex-wrap")
            && h_cls.contains("items-baseline"),
        "heading must lay out inline spans horizontally: {h_cls}"
    );
    let mut h_txt = String::new();
    collect_text(heading, &mut h_txt);
    assert!(
        !h_txt.contains("###") && !h_txt.contains('`'),
        "heading text must be clean: {h_txt}"
    );
    assert!(h_txt.contains("param") && h_txt.contains("ctx"));

    let cpp_block = find_by_attr(popup, "data-hover-code-lang", "cpp").expect("cpp code block");
    assert!(format!("{cpp_block:?}").contains("color: "));
}

#[test]
fn signature_help_and_code_action_popups_stop_propagation() {
    let handle = CodeEditorHandle::new("call(a, b)\n", Language::Rust);
    handle.with_editor_mut(|ed| {
        ed.decorations_mut().signature_help = SignatureHelpPopupState::show(
            0,
            5,
            SignatureHelp {
                signatures: vec![SignatureInformation {
                    label: "fn call(a: i32, b: i32)".to_string(),
                    documentation: Some("Invokes call".to_string()),
                    parameters: Vec::new(),
                    active_parameter: Some(0),
                }],
                active_signature: 0,
                active_parameter: Some(0),
            },
        );
        ed.decorations_mut().code_actions = CodeActionPopupState::open(
            0,
            0,
            vec![CodeAction {
                title: "Fix call".to_string(),
                kind: "quickfix".to_string(),
                is_preferred: true,
                edits: Vec::new(),
            }],
        );
    });

    let tree = handle.render_interactive(&CodeEditorOptions::default());
    let sh = find_by_attr(&tree, "data-editor-signature-help-popup", "true")
        .expect("signature help popup");
    let sh_cls = classes_str(sh);
    assert!(
        sh_cls.contains("max-h-[240px]")
            && sh_cls.contains("overflow-y-auto")
            && sh_cls.contains("select-text")
    );
    for ev_type in [EventType::MouseMove, EventType::MouseDown, EventType::Wheel] {
        let ev = dispatch_listener(sh, ev_type, Event::new(ev_type));
        assert!(ev.propagation_stopped.get(), "sig help {ev_type:?}");
    }

    let ca = find_by_attr(&tree, "data-editor-code-action-popup", "true")
        .expect("code action popup");
    for ev_type in [EventType::MouseMove, EventType::MouseDown, EventType::Wheel] {
        let ev = dispatch_listener(ca, ev_type, Event::new(ev_type));
        assert!(ev.propagation_stopped.get(), "code action {ev_type:?}");
    }
}

#[test]
fn ctrl_hover_underlines_link_switches_to_pointer_and_clears_on_keyup_leave_blur() {
    let handle = CodeEditorHandle::new("#include \"foo/bar.h\"\nlet alpha = 1;\n", Language::Cpp);
    let reg = LanguageRegistry::new();
    let opts = CodeEditorOptions {
        language_registry: Some(reg),
        ..Default::default()
    };

    let tree = handle.render_interactive(&opts);
    let vp = find_by_attr(&tree, "data-editor-viewport", "true").expect("viewport");
    assert!(classes_str(vp).contains("cursor-text"));

    let (cw, lh) = handle.with_editor(|ed| (ed.char_width(), ed.line_height()));
    let code_left = compute_gutter_width(&opts) + 10.0;

    // Ctrl+MouseMove over `"foo/bar.h"`
    let mut mv = Event::new(EventType::MouseMove);
    mv.ctrl_key = true;
    mv.offset_x = (code_left + 12.0 * cw) as f64;
    mv.offset_y = (0.25 * lh) as f64;
    dispatch_listener(vp, EventType::MouseMove, mv);
    assert!(
        handle.ui.ctrl_hover_link.get().is_some(),
        "Ctrl+Hover should mark navigable link (cw={cw}, lh={lh}, code_left={code_left})"
    );

    let tree_linked = handle.render_interactive(&opts);
    let vp_linked = find_by_attr(&tree_linked, "data-editor-viewport", "true").unwrap();
    assert!(classes_str(vp_linked).contains("cursor-pointer"));
    let row0 = find_by_attr(&tree_linked, "data-line-index", "0").unwrap();
    assert!(classes_str(row0).contains("cursor-pointer"));
    let dbg_tree = format!("{tree_linked:?}");
    assert!(
        dbg_tree.contains("text-decoration: underline"),
        "Ctrl+Hover token must be underlined"
    );

    // KeyUp of Control clears link
    let mut ku = Event::new(EventType::KeyUp);
    ku.key = "Control".to_string();
    dispatch_listener(&tree_linked, EventType::KeyUp, ku);
    assert!(
        handle.ui.ctrl_hover_link.get().is_none(),
        "Control KeyUp clears link"
    );

    // Re-hover on line 1 (`alpha`) then test MouseLeave
    let mut mv2 = Event::new(EventType::MouseMove);
    mv2.ctrl_key = true;
    mv2.offset_x = (code_left + 6.0 * cw) as f64;
    mv2.offset_y = (1.25 * lh) as f64;
    dispatch_listener(vp_linked, EventType::MouseMove, mv2);
    assert!(handle.ui.ctrl_hover_link.get().is_some());
    dispatch_listener(
        vp_linked,
        EventType::MouseLeave,
        Event::new(EventType::MouseLeave),
    );
    assert!(
        handle.ui.ctrl_hover_link.get().is_none(),
        "MouseLeave clears link"
    );

    // Re-hover then test Blur
    let mut mv3 = Event::new(EventType::MouseMove);
    mv3.ctrl_key = true;
    mv3.offset_x = (code_left + 6.0 * cw) as f64;
    mv3.offset_y = (1.25 * lh) as f64;
    dispatch_listener(vp_linked, EventType::MouseMove, mv3);
    assert!(handle.ui.ctrl_hover_link.get().is_some());
    dispatch_listener(&tree_linked, EventType::Blur, Event::new(EventType::Blur));
    assert!(handle.ui.ctrl_hover_link.get().is_none(), "Blur clears link");
}

#[test]
fn default_context_menu_opens_when_unoverridden_executes_actions_and_respects_override() {
    let handle = CodeEditorHandle::new("let x = 1;\n", Language::Rust);
    let opts = CodeEditorOptions::default();
    let tree = handle.render_interactive(&opts);
    let vp = find_by_attr(&tree, "data-editor-viewport", "true").unwrap();

    let mut rclick = Event::new(EventType::MouseDown);
    rclick.button = 2;
    rclick.offset_x = 120.0;
    rclick.offset_y = 12.0;
    dispatch_listener(vp, EventType::MouseDown, rclick.clone());

    let tree_menu = handle.render_interactive(&opts);
    let menu = find_by_attr(&tree_menu, "data-editor-context-menu", "true")
        .expect("built-in context menu should open");

    let comment_btn = find_by_attr(menu, "data-context-menu-action", "toggle_line_comment")
        .expect("toggle_line_comment item");
    dispatch_listener(comment_btn, EventType::Click, Event::new(EventType::Click));
    assert_eq!(handle.text(), "// let x = 1;\n");
    let tree_after = handle.render_interactive(&opts);
    assert!(find_by_attr(&tree_after, "data-editor-context-menu", "true").is_none());

    // Host override prevents built-in context menu
    let custom_called = Rc::new(std::cell::Cell::new(false));
    let custom_called_c = Rc::clone(&custom_called);
    let custom_opts = CodeEditorOptions {
        on_context_menu: Some(Rc::new(move |_, _| custom_called_c.set(true))),
        ..Default::default()
    };
    let tree_custom = handle.render_interactive(&custom_opts);
    let vp_custom = find_by_attr(&tree_custom, "data-editor-viewport", "true").unwrap();
    dispatch_listener(vp_custom, EventType::MouseDown, rclick);
    assert!(custom_called.get());
    let tree_custom_after = handle.render_interactive(&custom_opts);
    assert!(find_by_attr(&tree_custom_after, "data-editor-context-menu", "true").is_none());
}

#[test]
fn ctrl_g_opens_goto_line_bar_jumps_and_closes_on_escape() {
    let handle = CodeEditorHandle::new(
        "line1\nline2\nline3 foo bar\nline4\n",
        Language::PlainText,
    );
    let opts = CodeEditorOptions::default();
    let tree = handle.render_interactive(&opts);

    let mut cg = Event::new(EventType::KeyDown);
    cg.key = "g".to_string();
    cg.ctrl_key = true;
    dispatch_listener(&tree, EventType::KeyDown, cg);
    assert!(handle.is_goto_line_open());

    let tree_bar = handle.render_interactive(&opts);
    assert!(find_by_attr(&tree_bar, "data-editor-goto-line-bar", "true").is_some());
    let inp = find_by_attr(&tree_bar, "data-goto-line-input", "true").expect("goto input");
    dispatch_listener(
        inp,
        EventType::Input,
        Event::with_value(EventType::Input, "3:5"),
    );
    let mut enter = Event::new(EventType::KeyDown);
    enter.key = "Enter".to_string();
    dispatch_listener(inp, EventType::KeyDown, enter);

    assert!(!handle.is_goto_line_open());
    assert_eq!(
        handle.with_editor(|ed| ed.cursors().primary().focus),
        Position::new(2, 4)
    );

    // Re-open and close with Escape on root
    handle.open_goto_line();
    assert!(handle.is_goto_line_open());
    let mut esc = Event::new(EventType::KeyDown);
    esc.key = "Escape".to_string();
    dispatch_listener(&tree, EventType::KeyDown, esc);
    assert!(!handle.is_goto_line_open());
}

#[cfg(all(feature = "builtin-lsp", unix))]
#[test]
fn diagnostics_revision_bumps_and_goto_definition_is_deferred_from_render() {
    use std::os::unix::net::UnixStream;
    use crate::diagnostics::{DiagnosticSeverity, EditorDiagnostic};
    use crate::lsp::{write_lsp_message, LspClient, LspClientConfig, LspIoTransport};

    let handle = CodeEditorHandle::new("fn main() {}\n", Language::Rust);
    let r0 = handle.diagnostics_revision();
    handle.with_editor_mut(|ed| {
        ed.diagnostics_mut().set_external(vec![EditorDiagnostic {
            start: Position::new(0, 0),
            end: Position::new(0, 2),
            severity: DiagnosticSeverity::Error,
            message: "err".to_string(),
            source: Some("test".to_string()),
            code: None,
        }]);
    });
    assert!(handle.diagnostics_revision() > r0);

    let (mut server_stream, client_stream) = UnixStream::pair().expect("unix stream pair");
    let transport = LspIoTransport::from_streams(
        Box::new(client_stream.try_clone().expect("clone reader")),
        Box::new(client_stream),
    );
    let cfg = LspClientConfig {
        language_id: LanguageId::new("rust"),
        program: "mock-lsp".to_string(),
        args: Vec::new(),
        workspace_root: std::path::PathBuf::from("/tmp"),
        initialization_options: serde_json::json!({}),
        env: Vec::new(),
        on_wakeup: None,
    };
    let client = LspClient::from_transport(cfg, transport);
    handle.attach_lsp(client.clone(), "file:///main.rs", "rust");

    let mut server_reader = std::io::BufReader::new(
        server_stream.try_clone().expect("clone server reader"),
    );
    let srv = std::thread::spawn(move || {
        for _ in 0..4 {
            let Ok(Some(msg)) = crate::lsp::read_lsp_message(&mut server_reader) else {
                break;
            };
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").cloned();
            match (method, id) {
                ("initialize", Some(id)) => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "capabilities": {} }
                    });
                    let _ = write_lsp_message(&mut server_stream, &resp);
                }
                ("textDocument/definition", Some(id)) => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": [{
                            "uri": "file:///other.rs",
                            "range": {
                                "start": { "line": 2, "character": 3 },
                                "end": { "line": 2, "character": 8 }
                            }
                        }]
                    });
                    let _ = write_lsp_message(&mut server_stream, &resp);
                    break;
                }
                _ => {}
            }
        }
    });

    client.request_definition("file:///main.rs", Position::new(0, 3));
    let _ = srv.join();
    // Yield briefly so reader_thread pushes LspEvent::Definition into rx_events
    std::thread::sleep(std::time::Duration::from_millis(30));

    // Prove that render_interactive NEVER synchronously invokes `on_goto_definition`
    // (simulating an embedder actively holding a RefCell borrow during render).
    let host_state = Rc::new(RefCell::new(0usize));
    let host_cb = Rc::clone(&host_state);
    let opts = CodeEditorOptions {
        on_goto_definition: Some(Rc::new(move |_| {
            *host_cb.borrow_mut() += 1;
        })),
        ..Default::default()
    };
    let _guard = host_state.borrow_mut();
    let _ = handle.render_interactive(&opts);
    drop(_guard);
    assert_eq!(
        *host_state.borrow(),
        0,
        "on_goto_definition must not fire synchronously during render"
    );
}

#[cfg(all(feature = "builtin-lsp", unix))]
#[test]
fn stale_async_lsp_completion_response_is_discarded_when_cursor_moved() {
    use std::os::unix::net::UnixStream;
    use crate::lsp::{write_lsp_message, LspClient, LspClientConfig, LspIoTransport};

    let handle = CodeEditorHandle::new("let alpha = beta;\n", Language::Rust);
    handle.with_editor_mut(|ed| ed.set_cursor(Position::new(0, 6)));

    let (mut server_stream, client_stream) = UnixStream::pair().expect("unix stream pair");
    let transport = LspIoTransport::from_streams(
        Box::new(client_stream.try_clone().expect("clone reader")),
        Box::new(client_stream),
    );
    let cfg = LspClientConfig {
        language_id: LanguageId::new("rust"),
        program: "mock-lsp".to_string(),
        args: Vec::new(),
        workspace_root: std::path::PathBuf::from("/tmp"),
        initialization_options: serde_json::json!({}),
        env: Vec::new(),
        on_wakeup: None,
    };
    let client = LspClient::from_transport(cfg, transport);
    handle.attach_lsp(client.clone(), "file:///main.rs", "rust");

    let mut server_reader = std::io::BufReader::new(
        server_stream.try_clone().expect("clone server reader"),
    );
    let srv = std::thread::spawn(move || {
        for _ in 0..4 {
            let Ok(Some(msg)) = crate::lsp::read_lsp_message(&mut server_reader) else {
                break;
            };
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").cloned();
            match (method, id) {
                ("initialize", Some(id)) => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "capabilities": {} }
                    });
                    let _ = write_lsp_message(&mut server_stream, &resp);
                }
                ("textDocument/completion", Some(id)) => {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": [{ "label": "alpha_item", "kind": 6 }]
                    });
                    let _ = write_lsp_message(&mut server_stream, &resp);
                    break;
                }
                _ => {}
            }
        }
    });

    client.request_completion("file:///main.rs", Position::new(0, 6), None);
    // Move cursor away before polling the completion response
    handle.with_editor_mut(|ed| ed.set_cursor(Position::new(0, 14)));
    let _ = srv.join();
    std::thread::sleep(std::time::Duration::from_millis(30));

    let _ = handle.poll_intelligence(None);
    assert!(
        handle.with_editor(|ed| !ed.decorations().completion.visible),
        "stale completion response for old cursor position must be discarded"
    );
}

#[test]
fn inlay_hints_shift_caret_and_selection_x_coordinates() {
    let line = "compute(10, 20)";
    let hints = [
        InlayHint {
            line: 0,
            col: 8,
            label: "a: ".to_string(),
            is_type: false,
        },
        InlayHint {
            line: 0,
            col: 12,
            label: "b: ".to_string(),
            is_type: false,
        },
    ];
    let hint_refs: Vec<&InlayHint> = hints.iter().collect();
    let nodes = build_themed_line_spans_ex(
        line,
        &[],
        &EditorTheme::default(),
        &[],
        0,
        &[(12, 15)],
        None,
        &[15],
        &[],
        &[],
        &hint_refs,
        22.0,
        RenderWhitespace::Selection,
        false,
        13.0,
        true,
        "line",
        None,
    );

    let w_a = crate::code_editor::inlay_hint_visual_width("a: ");
    let w_b = crate::code_editor::inlay_hint_visual_width("b: ");
    let pad_left = 10.0_f32;
    let expected_caret_left = pad_left + measure_mono_prefix_width(line, 13.0) + w_a + w_b;
    let expected_sel_left = pad_left + measure_mono_prefix_width(&line[..12], 13.0) + w_a + w_b;

    let frag = NodeBlueprint::Fragment(nodes);
    let caret = find_by_attr(&frag, "data-editor-caret-col", "15").expect("caret node");
    let caret_style = if let NodeBlueprint::Element { attributes, .. } = caret {
        attributes
            .iter()
            .find_map(|a| match a {
                Attribute::Property { key, value } if key == "style" => Some(value.as_str()),
                _ => None,
            })
            .unwrap()
    } else {
        panic!("expected element");
    };
    assert!(
        caret_style.contains(&format!("left: {expected_caret_left:.2}px;")),
        "expected caret left {expected_caret_left:.2}px in style: {caret_style}"
    );

    let sel = find_by_attr(&frag, "data-editor-selection", "12-15").expect("selection node");
    let sel_style = if let NodeBlueprint::Element { attributes, .. } = sel {
        attributes
            .iter()
            .find_map(|a| match a {
                Attribute::Property { key, value } if key == "style" => Some(value.as_str()),
                _ => None,
            })
            .unwrap()
    } else {
        panic!("expected element");
    };
    assert!(
        sel_style.contains(&format!("left: {expected_sel_left:.2}px;")),
        "expected selection left {expected_sel_left:.2}px in style: {sel_style}"
    );
}
