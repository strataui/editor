use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use strata_dom::{clear_dom_timers, clear_persistent_signals};
use strata_editor::{
    render_interactive_editor, render_minimap_canvas_commands,
    render_minimap_canvas_commands_cached, CodeEditor, CodeEditorHandle, CodeEditorOptions,
    EditorTheme, Language, MinimapCache, MinimapConfig, SyntaxHighlighter, SyntaxProvider,
};
use strata::platform::{KeyCode, Modifiers, PlatformEvent};
use strata::prelude::*;

#[test]
fn test_lazy_revision_callback_debounced_on_change_and_with_buffer() {
    clear_persistent_signals();
    clear_dom_timers();

    let revisions = Rc::new(RefCell::new(Vec::<u64>::new()));
    let full_texts = Rc::new(RefCell::new(Vec::<String>::new()));

    let revs_cb = Rc::clone(&revisions);
    let texts_cb = Rc::clone(&full_texts);

    let handle = CodeEditorHandle::new("hello", Language::PlainText);
    let h_view = handle.clone();

    let build_ui = move || {
        let mut opts = CodeEditorOptions::default();
        opts.viewport_height = Some(240.0);
        opts.on_change_revision = Some(Rc::new({
            let revs = Rc::clone(&revs_cb);
            move |rev| revs.borrow_mut().push(rev)
        }));
        opts.on_change = Some(Rc::new({
            let texts = Rc::clone(&texts_cb);
            move |txt| texts.borrow_mut().push(txt)
        }));
        opts.on_change_debounce_ms = Some(120);
        View::new(NodeBlueprint::element(
            Tag::Div,
            "w-[600px] h-[300px] flex flex-col",
            Vec::new(),
            vec![render_interactive_editor(&h_view, &opts)],
        ))
    };

    let mut rt = AppRuntime::new(build_ui(), 600.0, 300.0, 1.0);
    rt.freeze_clock_at_epoch();

    // Focus the editor widget
    rt.dispatch_pointer_down(120.0, 40.0);
    rt.dispatch_pointer_up(120.0, 40.0);

    // Type "abc" rapidly (20ms apart < 120ms debounce)
    for key in [KeyCode::KeyA, KeyCode::KeyB, KeyCode::KeyC] {
        assert!(rt.step_event(&PlatformEvent::KeyDown {
            key,
            modifiers: Modifiers::default(),
        }));
        rt.advance_clock(Duration::from_millis(20));
    }

    // `on_change_revision` fired immediately on each keystroke; `on_change` did NOT materialize yet
    assert_eq!(revisions.borrow().len(), 3);
    assert!(
        full_texts.borrow().is_empty(),
        "debounced on_change must not materialize full text per keystroke"
    );

    // Zero-copy rope handle inspection
    assert_eq!(handle.edit_revision(), 3);
    let line0 = handle.with_buffer(|buf| buf.line(0).unwrap_or("").to_string());
    // Click-to-column depends on measured glyph advance; only the inserted run matters here.
    assert!(line0.contains("abc") && line0.replacen("abc", "", 1) == "hello", "{line0}");

    // Advance past debounce window -> single coalesced `on_change` materialization
    rt.advance_clock(Duration::from_millis(120));
    assert!(rt.poll_dom_timers());
    assert_eq!(full_texts.borrow().as_slice(), &[line0.clone()]);
}

#[test]
fn test_debounced_worker_thread_json_diagnostics_and_stale_discard() {
    let mut editor = CodeEditor::new("{\"ok\": true}", Language::Json);
    assert!(editor.diagnostics().all_sorted().is_empty());

    editor.set_diagnostics_debounce(Some(Duration::from_millis(100)));
    let t0 = Instant::now();

    // Introduce invalid JSON via incremental edit (insert trailing '{' without closing)
    editor.insert_char('{');
    assert!(
        editor.has_pending_diagnostics(),
        "incremental edit with debounce must defer JSON validation"
    );
    assert!(
        editor.diagnostics().all_sorted().is_empty(),
        "diagnostics must not execute synchronously on keystroke when debounced"
    );

    // Before debounce elapses, poll_diagnostics_at does not dispatch
    assert!(!editor.poll_diagnostics_at(t0 + Duration::from_millis(40)));
    assert!(editor.has_pending_diagnostics());

    // After debounce elapses, worker thread runs JSON parse off the UI thread
    let _ = editor.poll_diagnostics_at(t0 + Duration::from_millis(150));
    assert!(
        editor.wait_for_background_diagnostics(Duration::from_secs(2)),
        "background worker should deliver JSON syntax diagnostic"
    );
    assert!(
        !editor.diagnostics().all_sorted().is_empty(),
        "invalid JSON diagnostic should populate after debounce + worker completion"
    );

    // Rapid fix back to valid JSON clears diagnostic after debounce + worker completion
    editor.delete_backwards();
    let t1 = Instant::now();
    let _ = editor.poll_diagnostics_at(t1 + Duration::from_millis(150));
    assert!(editor.wait_for_background_diagnostics(Duration::from_secs(2)));
    assert!(editor.diagnostics().all_sorted().is_empty());
}

#[test]
fn test_syntax_provider_caches_lines_and_minimap_caches_by_revision() {
    let mut highlighter = SyntaxHighlighter::with_language(Language::Rust);
    let mut source = String::new();
    for i in 0..80 {
        source.push_str(&format!("fn item_{i}(x: i32) -> i32 {{ x + {i} }}\n"));
    }
    let mut editor = CodeEditor::new(&source, Language::Rust);
    highlighter.parse_full(editor.buffer());
    assert!(!highlighter.is_line_cached(0));

    let line0 = editor.buffer().line(0).unwrap();
    let t1 = highlighter.tokenize_line(0, line0);
    assert!(
        highlighter.is_line_cached(0),
        "SyntaxProvider::tokenize_line should populate line_token_cache on first call"
    );
    let t2 = highlighter.tokenize_line(0, line0);
    assert_eq!(t1, t2);

    // Minimap cache test
    let cfg = MinimapConfig::default();
    let theme = EditorTheme::default();
    let mut cache: Option<MinimapCache> = None;

    let cmds_1 = render_minimap_canvas_commands_cached(
        &editor, 0.0, 240.0, 22.0, 240.0, &cfg, &theme, &mut cache,
    );
    let c = cache.as_ref().expect("minimap cache populated");
    assert_eq!(c.rebuild_count, 1);
    assert_eq!(c.hit_count, 0);

    // Scroll + cursor move must hit cache without rebuilding base syntax commands
    editor.set_scroll_top(110.0);
    editor.move_down(false);
    let cmds_cached = render_minimap_canvas_commands_cached(
        &editor, 110.0, 240.0, 22.0, 240.0, &cfg, &theme, &mut cache,
    );
    let cmds_uncached =
        render_minimap_canvas_commands(&editor, 110.0, 240.0, 22.0, 240.0, &cfg, &theme);
    assert_eq!(cmds_cached, cmds_uncached);
    let c = cache.as_ref().expect("minimap cache hit");
    assert_eq!(c.rebuild_count, 1);
    assert_eq!(c.hit_count, 1);

    // Buffer edit bumps edit_revision -> minimap cache rebuilds
    editor.insert_char('x');
    let _cmds_after_edit = render_minimap_canvas_commands_cached(
        &editor, 110.0, 240.0, 22.0, 240.0, &cfg, &theme, &mut cache,
    );
    let c = cache.as_ref().expect("minimap cache rebuilt after edit");
    assert_eq!(c.rebuild_count, 2);
    assert_eq!(c.hit_count, 1);
    let _ = cmds_1;
    let _ = Cell::new(0u8);
}

fn big_rust_source(lines: usize) -> String {
    let mut s = String::new();
    for i in 0..lines {
        match i % 4 {
            0 => s.push_str(&format!("fn function_{i}(a: usize, b: &str) -> Option<Vec<usize>> {{\n")),
            1 => s.push_str("    let value = a.wrapping_mul(31).wrapping_add(b.len()); // comment\n"),
            2 => s.push_str("    if value > 10 { return Some(vec![value, a, 42]); }\n"),
            _ => s.push_str("}\n"),
        }
    }
    s
}

#[test]
fn test_large_file_render_and_scroll_performance() {
    clear_persistent_signals();
    clear_dom_timers();
    let handle = CodeEditorHandle::new(&big_rust_source(5000), Language::Rust);
    let mut opts = CodeEditorOptions::default();
    opts.viewport_height = Some(900.0);

    // Warm-up.
    let _ = render_interactive_editor(&handle, &opts);

    let t = Instant::now();
    for i in 0..100usize {
        handle.with_editor_mut(|ed| {
            ed.cursors_mut().set_single(strata_editor::Position::new(2000 + (i % 30), (i % 12) + 1));
        });
        let _ = render_interactive_editor(&handle, &opts);
    }
    let caret_us = t.elapsed().as_micros() as f64 / 100.0;

    let t = Instant::now();
    for i in 0..100usize {
        handle.with_editor_mut(|ed| ed.set_scroll_top(i as f32 * 22.0 * 37.0));
        let _ = render_interactive_editor(&handle, &opts);
    }
    let scroll_us = t.elapsed().as_micros() as f64 / 100.0;

    println!("PERF caret-move render: {caret_us:.0} us/frame, scroll render: {scroll_us:.0} us/frame");
    assert!(caret_us < 2_000.0, "caret-move render too slow: {caret_us} us");
    assert!(scroll_us < 5_000.0, "scroll render too slow: {scroll_us} us");
}
