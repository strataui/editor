//! Multi-file in-RAM editor window test covering Python (`.py`), C++ (`.cpp`),
//! C (`.c`), Rust (`.rs`), TypeScript (`.ts`), and JSON (`.json`) tab switching,
//! VS Code-style auto-trigger IntelliSense on typing & Backspace, and the central
//! [`LanguageServerManager`].
//!
//! - Automated headless tests (run in `cargo test`):
//!   `cargo test -p strata-editor --test multi_file_intellisense_window_test`
//! - Interactive desktop window test (opens a real Strata window with clickable in-RAM tabs):
//!   `cargo test -p strata-editor --test multi_file_intellisense_window_test -- --ignored`

use std::rc::Rc;

use strata::prelude::*;
use strata_editor::{
    render_interactive_editor, CodeEditorHandle, CodeEditorOptions, CompletionItemKind,
    EditorTheme, Language, LanguageId, LanguageServerManager, LanguageServerStatus, Position,
    RequestContext,
};

struct RamFile {
    name: &'static str,
    badge: &'static str,
    language: Language,
    lang_id: &'static str,
    source: &'static str,
}

const RAM_FILES: &[RamFile] = &[
    RamFile {
        name: "main.py",
        badge: "PY",
        language: Language::Python,
        lang_id: "python",
        source: "class Controller:\n    \"\"\"Main loop controller.\"\"\"\n    def __init__(self, gain: float, limit: float = 1.0):\n        self.gain = gain\n        self.limit = limit\n\ndef step_pid(err: float, dt: float) -> float:\n    \"\"\"Advance PID controller.\"\"\"\n    return err * dt\n\nout = step_pid(0.5, )\nctl = Controller(1.2, )\n",
    },
    RamFile {
        name: "engine.cpp",
        badge: "C++",
        language: Language::Cpp,
        lang_id: "cpp",
        source: "#include <vector>\nstruct Vec3 { double x, y, z; };\ndouble clamp_scalar(double v, double lo, double hi) { return v < lo ? lo : (v > hi ? hi : v); }\nint main() { return (int)clamp_scalar(1.5, 0.0, 1.0); }\n",
    },
    RamFile {
        name: "sensor.c",
        badge: "C",
        language: Language::Cpp,
        lang_id: "c",
        source: "#include <stdio.h>\nfloat filter_sample(float prev, float raw, float alpha) { return prev + alpha * (raw - prev); }\nint main(void) { printf(\"%.2f\\n\", filter_sample(1.0f, 2.0f, 0.5f)); return 0; }\n",
    },
    RamFile {
        name: "lib.rs",
        badge: "RS",
        language: Language::Rust,
        lang_id: "rust",
        source: "pub struct RingBuffer<const N: usize> { data: [f32; N] }\npub fn normalize_angle(deg: f32) -> f32 { ((deg % 360.0) + 360.0) % 360.0 }\n",
    },
    RamFile {
        name: "app.ts",
        badge: "TS",
        language: Language::TypeScript,
        lang_id: "typescript",
        source: "export interface Metric { id: string; value: number; }\nexport function formatMetric(m: Metric): string { return `${m.id}=${m.value}`; }\n",
    },
    RamFile {
        name: "settings.json",
        badge: "JSON",
        language: Language::Json,
        lang_id: "json",
        source: "{\n  \"accent\": \"#38bdf8\",\n  \"tabSize\": 4\n}\n",
    },
];

#[test]
fn test_central_language_server_manager_and_auto_trigger_intellisense() {
    // Use Built-in mode for deterministic CI speed (never spawns external processes in headless test)
    let manager = LanguageServerManager::new(std::env::temp_dir()).with_auto_spawn_lsp(false);
    let registry = manager.registry().clone();

    let handles: Vec<CodeEditorHandle> = RAM_FILES
        .iter()
        .map(|f| {
            let h = CodeEditorHandle::new(f.source, f.language);
            let status = manager.attach_handle(
                &h,
                format!("file:///in-ram/{}", f.name),
                LanguageId::new(f.lang_id),
            );
            assert_eq!(status, LanguageServerStatus::BuiltinOnly);
            h
        })
        .collect();

    // 1. C++: Backspacing `e` in `double` when closed does NOT open completions from scratch;
    // when completion popup is already visible, Backspace refreshes completions suggesting `double`!
    handles[1].with_editor_mut(|ed| {
        ed.cursors_mut().set_single(Position::new(2, 26)); // right after `double` in `(double v`
        let mut bs = Event::new(EventType::KeyDown);
        bs.key = "Backspace".to_string();
        assert!(ed.handle_key_event(&bs));
        assert!(
            ed.take_intelligence_requests().is_empty(),
            "Backspacing with closed popup must not open completion from scratch"
        );

        // When popup IS open (e.g. from typing `e` then backspacing `e`), Backspace refreshes completions
        ed.decorations_mut().completion.visible = true;
        let mut bs2 = Event::new(EventType::KeyDown);
        bs2.key = "Backspace".to_string();
        assert!(ed.handle_key_event(&bs2));
        let reqs = ed.take_intelligence_requests();
        assert!(
            !reqs.is_empty(),
            "Backspacing inside an identifier while popup is visible must refresh completion"
        );
        let pos = ed.cursors().primary().focus;
        let items = registry.provide_completions(&LanguageId::new("cpp"), &ed.text(), pos);
        assert!(
            items.iter().any(|c| c.label == "double" && c.kind == CompletionItemKind::Keyword),
            "Expected `double` keyword completion for `doub` in C++: {items:?}"
        );
    });

    // 2. TypeScript: Backspacing `n` in `function` with popup closed does not open completion;
    // when visible, Backspacing refreshes completions suggesting `function`!
    handles[4].with_editor_mut(|ed| {
        ed.cursors_mut().set_single(Position::new(1, 15)); // right after `export function`
        let mut bs = Event::new(EventType::KeyDown);
        bs.key = "Backspace".to_string();
        assert!(ed.handle_key_event(&bs));
        assert!(ed.take_intelligence_requests().is_empty());

        ed.decorations_mut().completion.visible = true;
        let mut bs2 = Event::new(EventType::KeyDown);
        bs2.key = "Backspace".to_string();
        assert!(ed.handle_key_event(&bs2));
        let reqs = ed.take_intelligence_requests();
        assert!(!reqs.is_empty());
        let pos = ed.cursors().primary().focus;
        let items = registry.provide_completions(&LanguageId::new("typescript"), &ed.text(), pos);
        assert!(
            items
                .iter()
                .any(|c| c.label == "function" && c.kind == CompletionItemKind::Keyword),
            "Expected `function` keyword completion for `functi` in TS: {items:?}"
        );
    });

    // 3. Python: Backspacing `t` in `return err * dt` with closed popup does not open completions;
    // when visible (e.g. after typing), Backspace refreshes completions suggesting local param `dt`!
    handles[0].with_editor_mut(|ed| {
        ed.cursors_mut().set_single(Position::new(8, 19)); // right after `return err * dt`
        ed.decorations_mut().completion.visible = true;
        let mut bs = Event::new(EventType::KeyDown);
        bs.key = "Backspace".to_string();
        assert!(ed.handle_key_event(&bs));
        let reqs = ed.take_intelligence_requests();
        assert!(!reqs.is_empty());
        let pos = ed.cursors().primary().focus;
        let items = registry.provide_completions(&LanguageId::new("python"), &ed.text(), pos);
        assert!(
            items
                .iter()
                .any(|c| c.label == "dt" && c.kind == CompletionItemKind::Variable),
            "Expected local parameter `dt` completion for `d` in Python: {items:?}"
        );
    });

    // 4. Rust: Typing `n` triggers completion suggesting local `normalize_angle`
    handles[3].with_editor_mut(|ed| {
        ed.cursors_mut().set_single(Position::new(2, 0));
        let mut key = Event::new(EventType::KeyDown);
        key.key = "n".to_string();
        assert!(ed.handle_key_event(&key));
        let reqs = ed.take_intelligence_requests();
        assert!(!reqs.is_empty());
        let pos = ed.cursors().primary().focus;
        let items = registry.provide_completions(&LanguageId::new("rust"), &ed.text(), pos);
        assert!(items.iter().any(|c| c.label == "normalize_angle"));
    });

    // 5. Render all 6 in-RAM tabs through `render_interactive_editor` and verify signature help & colors
    let options = CodeEditorOptions {
        show_line_numbers: true,
        show_fold_gutter: true,
        show_minimap: true,
        show_status_bar: true,
        theme: Some(EditorTheme::obsidian_dark()),
        language_registry: Some(registry.clone()),
        ..CodeEditorOptions::default()
    };
    for h in &handles {
        let _bp = render_interactive_editor(h, &options);
    }

    let py_sig = registry
        .provide_signature_help(
            &LanguageId::new("python"),
            RAM_FILES[0].source,
            Position::new(10, 20),
            &RequestContext::default(),
        )
        .expect("Python signature help");
    assert_eq!(py_sig.active_parameter, Some(1));

    let json_colors = registry.provide_colors(1, "  \"accent\": \"#38bdf8\",");
    assert_eq!(json_colors.len(), 1);
}

#[test]
#[ignore = "Opens a live interactive desktop window with in-RAM multi-file tabs; run with --ignored"]
fn test_open_multi_file_intellisense_window() {
    let workspace_root = std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir());
    let manager = LanguageServerManager::new(&workspace_root);

    let tabs: Rc<Vec<(&'static str, &'static str, String, LanguageServerStatus, CodeEditorHandle)>> =
        Rc::new(
            RAM_FILES
                .iter()
                .map(|f| {
                    let handle = CodeEditorHandle::new(f.source, f.language);
                    handle.with_editor_mut(|ed| ed.set_auto_closing_pairs(true));
                    let uri = format!("file:///in-ram/{}", f.name);
                    let status =
                        manager.attach_handle(&handle, uri.clone(), LanguageId::new(f.lang_id));
                    (f.name, f.badge, uri, status, handle)
                })
                .collect(),
        );
    let active_tab = Signal::new(0usize);

    let config = strata::platform::WindowConfig {
        title: "Strata Editor — In-RAM Multi-File IntelliSense Test Window".to_string(),
        width: 1160,
        height: 720,
        ..strata::platform::WindowConfig::default()
    }
    .with_low_latency_text_input(true);

    let tabs_view = Rc::clone(&tabs);
    let active_view = active_tab.clone();
    let manager_view = manager.clone();
    let ws_str = workspace_root.to_string_lossy().into_owned();

    strata::launch_with_config(
        move || {
            let idx = active_view.get().min(tabs_view.len() - 1);
            let mut tab_buttons = Vec::with_capacity(tabs_view.len() + 1);
            for (i, (name, badge, _, _, _)) in tabs_view.iter().enumerate() {
                let is_active = i == idx;
                let sig = active_view.clone();
                let cls = if is_active {
                    "flex flex-row items-center gap-1.5 px-3 py-1.5 text-[12px] font-medium bg-[#1e1e1e] text-[#f1f5f9] border-t-2 border-t-[#38bdf8] border-r border-r-[#2d2d30] cursor-pointer whitespace-nowrap"
                } else {
                    "flex flex-row items-center gap-1.5 px-3 py-1.5 text-[12px] bg-[#252526] text-[#9ca3af] hover:bg-[#2a2d2e] border-t-2 border-t-transparent border-r border-r-[#2d2d30] cursor-pointer whitespace-nowrap"
                };
                tab_buttons.push(NodeBlueprint::element(
                    Tag::Button,
                    vec![cls.to_string()],
                    vec![Attribute::EventListener {
                        event: EventType::Click,
                        handler: Rc::new(move |_| sig.set(i)),
                    }],
                    vec![
                        NodeBlueprint::element(
                            Tag::Span,
                            vec!["text-[10px] font-bold text-[#38bdf8]".to_string()],
                            Vec::new(),
                            vec![NodeBlueprint::text(*badge)],
                        ),
                        NodeBlueprint::element(
                            Tag::Span,
                            Vec::new(),
                            Vec::new(),
                            vec![NodeBlueprint::text(*name)],
                        ),
                    ],
                ));
            }
            tab_buttons.push(NodeBlueprint::element(
                Tag::Span,
                vec!["ml-auto px-3 text-[11px] text-[#34d399] whitespace-nowrap".to_string()],
                Vec::new(),
                vec![NodeBlueprint::text(tabs_view[idx].3.short_label())],
            ));
            let tab_bar = NodeBlueprint::element(
                Tag::Div,
                vec!["w-full h-[36px] flex flex-row items-center bg-[#252526] border-b border-[#2d2d30] shrink-0".to_string()],
                Vec::new(),
                tab_buttons,
            );
            let options = CodeEditorOptions {
                show_line_numbers: true,
                show_fold_gutter: true,
                show_minimap: true,
                show_status_bar: true,
                show_sticky_scroll: true,
                font_size: 13.0,
                line_height: 22.0,
                theme: Some(EditorTheme::obsidian_dark()),
                language_registry: Some(manager_view.registry().clone()),
                document_uri: Some(tabs_view[idx].2.clone()),
                workspace_root: Some(ws_str.clone()),
                class: "flex-1 min-h-0 rounded-none border-0".to_string(),
                ..CodeEditorOptions::default()
            };
            let editor = render_interactive_editor(&tabs_view[idx].4, &options);
            View::new(NodeBlueprint::element(
                Tag::Div,
                vec!["w-full h-full flex flex-col bg-[#1e1e1e] text-[#d4d4d4]".to_string()],
                Vec::new(),
                vec![tab_bar, editor],
            ))
        },
        config,
    )
    .expect("launch interactive multi-file editor window");
}
