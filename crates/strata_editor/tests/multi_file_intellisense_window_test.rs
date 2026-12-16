//! Multi-file in-RAM editor window test covering Python (`.py`), C++ (`.cpp`),
//! C (`.c`), Rust (`.rs`), TypeScript (`.ts`), and JSON (`.json`) tab switching
//! and IntelliSense.
//!
//! - Automated headless test (runs in `cargo test`):
//!   `cargo test -p strata-editor --test multi_file_intellisense_window_test`
//! - Interactive desktop window test (opens a real Strata window with clickable in-RAM tabs):
//!   `cargo test -p strata-editor --test multi_file_intellisense_window_test -- --ignored`

use std::rc::Rc;
use std::sync::Arc;

use strata_editor::{
    register_builtin_syntax_languages, render_interactive_editor, CodeEditorHandle,
    CodeEditorOptions, CompletionItem, CompletionItemKind, CompletionProvider, EditorTheme,
    HexColorProvider, HoverInfo, HoverProvider, Language, LanguageId, LanguageRegistry,
    ParameterInformation, Position, RequestContext, SignatureHelp, SignatureHelpProvider,
    SignatureInformation,
};
use strata::prelude::*;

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
        lang_id: "cpp",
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

struct StaticEntry {
    name: &'static str,
    kind: CompletionItemKind,
    sig: &'static str,
    params: &'static [&'static str],
    doc: &'static str,
}

struct InRamLangProvider {
    lang_id: &'static str,
    entries: &'static [StaticEntry],
}

impl CompletionProvider for InRamLangProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new(self.lang_id)
    }

    fn provide_completions(&self, _text: &str, _pos: Position) -> Vec<CompletionItem> {
        self.entries
            .iter()
            .enumerate()
            .map(|(i, e)| CompletionItem {
                label: e.name.to_string(),
                insert_text: e.name.to_string(),
                kind: e.kind,
                detail: Some(e.sig.to_string()),
                documentation: Some(e.doc.to_string()),
                sort_priority: i as u32,
            })
            .collect()
    }
}

impl HoverProvider for InRamLangProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new(self.lang_id)
    }

    fn provide_hover(&self, text: &str, pos: Position) -> Option<HoverInfo> {
        let line = text.split('\n').nth(pos.line)?;
        let entry = self.entries.iter().find(|e| line.contains(e.name))?;
        Some(HoverInfo {
            title: entry.name.to_string(),
            markdown: format!("```{}\n{}\n```\n\n{}", self.lang_id, entry.sig, entry.doc),
            range: None,
        })
    }
}

impl SignatureHelpProvider for InRamLangProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new(self.lang_id)
    }

    fn provide_signature_help(
        &self,
        text: &str,
        pos: Position,
        _ctx: &RequestContext,
    ) -> Option<SignatureHelp> {
        let line = text.split('\n').nth(pos.line)?;
        let entry = self
            .entries
            .iter()
            .find(|e| !e.params.is_empty() && line.contains(e.name))?;
        Some(SignatureHelp {
            signatures: vec![SignatureInformation {
                label: entry.sig.to_string(),
                documentation: Some(entry.doc.to_string()),
                parameters: entry
                    .params
                    .iter()
                    .map(|p| ParameterInformation {
                        label: (*p).to_string(),
                        documentation: None,
                    })
                    .collect(),
                active_parameter: Some(0),
            }],
            active_signature: 0,
            active_parameter: Some(0),
        })
    }
}

fn build_registry() -> LanguageRegistry {
    let registry = LanguageRegistry::new();
    register_builtin_syntax_languages(&registry);
    registry.register_python_fallback();
    registry.register_color_provider(Arc::new(HexColorProvider));

    static CPP_ENTRIES: &[StaticEntry] = &[
        StaticEntry {
            name: "clamp_scalar",
            kind: CompletionItemKind::Function,
            sig: "double clamp_scalar(double v, double lo, double hi)",
            params: &["double v", "double lo", "double hi"],
            doc: "Clamps `v` into `[lo, hi]`.",
        },
        StaticEntry {
            name: "filter_sample",
            kind: CompletionItemKind::Function,
            sig: "float filter_sample(float prev, float raw, float alpha)",
            params: &["float prev", "float raw", "float alpha"],
            doc: "Exponential smoothing filter.",
        },
    ];
    static RUST_ENTRIES: &[StaticEntry] = &[
        StaticEntry {
            name: "RingBuffer",
            kind: CompletionItemKind::Struct,
            sig: "pub struct RingBuffer<const N: usize>",
            params: &[],
            doc: "Fixed-capacity ring buffer.",
        },
        StaticEntry {
            name: "normalize_angle",
            kind: CompletionItemKind::Function,
            sig: "pub fn normalize_angle(deg: f32) -> f32",
            params: &["deg: f32"],
            doc: "Normalizes degrees into `[0, 360)`.",
        },
    ];
    static TS_ENTRIES: &[StaticEntry] = &[
        StaticEntry {
            name: "Metric",
            kind: CompletionItemKind::Interface,
            sig: "interface Metric { id: string; value: number }",
            params: &[],
            doc: "Metric descriptor.",
        },
        StaticEntry {
            name: "formatMetric",
            kind: CompletionItemKind::Function,
            sig: "function formatMetric(m: Metric): string",
            params: &["m: Metric"],
            doc: "Formats a metric.",
        },
    ];

    for (lang_id, entries) in [
        ("cpp", CPP_ENTRIES),
        ("rust", RUST_ENTRIES),
        ("typescript", TS_ENTRIES),
    ] {
        let p = Arc::new(InRamLangProvider { lang_id, entries });
        registry.register_completion_provider(Arc::clone(&p) as Arc<dyn CompletionProvider>);
        registry.register_hover_provider(Arc::clone(&p) as Arc<dyn HoverProvider>);
        registry.register_signature_help_provider(Arc::clone(&p) as Arc<dyn SignatureHelpProvider>);
    }

    registry
}

#[test]
fn test_in_ram_multi_file_tab_switching_and_intellisense_headless() {
    let registry = build_registry();
    let handles: Vec<CodeEditorHandle> = RAM_FILES
        .iter()
        .map(|f| CodeEditorHandle::new(f.source, f.language))
        .collect();

    // 1. Edit in-RAM Python tab and verify edits persist while switching across all tabs.
    handles[0].with_editor_mut(|ed| {
        ed.cursors_mut().set_single(Position::new(0, 0));
        ed.insert_text("# edited in RAM\n");
    });
    assert!(handles[0].text().starts_with("# edited in RAM\n"));

    // 2. Render every tab cleanly through `render_interactive_editor` with shared LanguageRegistry.
    let options = CodeEditorOptions {
        show_line_numbers: true,
        show_fold_gutter: true,
        show_minimap: true,
        show_status_bar: true,
        theme: Some(EditorTheme::obsidian_dark()),
        language_registry: Some(registry.clone()),
        ..CodeEditorOptions::default()
    };
    for handle in &handles {
        let _bp = render_interactive_editor(handle, &options);
    }

    // 3. Verify Python tab still holds its in-RAM edit after switching through all other tabs.
    assert!(handles[0].text().starts_with("# edited in RAM\n"));

    // 4. Verify IntelliSense across Python, C++, C, Rust, TypeScript, and JSON color swatches.
    let py_comps =
        registry.provide_completions(&LanguageId::new("python"), RAM_FILES[0].source, Position::new(10, 0));
    assert!(py_comps
        .iter()
        .any(|c| c.label == "Controller" && c.kind == CompletionItemKind::Class));
    let py_sig = registry
        .provide_signature_help(
            &LanguageId::new("python"),
            RAM_FILES[0].source,
            Position::new(10, 20),
            &RequestContext::default(),
        )
        .expect("Python signature help");
    assert_eq!(py_sig.active_parameter, Some(1));

    let cpp_comps =
        registry.provide_completions(&LanguageId::new("cpp"), RAM_FILES[1].source, Position::new(2, 0));
    assert!(cpp_comps.iter().any(|c| c.label == "clamp_scalar"));
    assert!(cpp_comps.iter().any(|c| c.label == "filter_sample"));

    let rs_comps =
        registry.provide_completions(&LanguageId::new("rust"), RAM_FILES[3].source, Position::new(1, 0));
    assert!(rs_comps.iter().any(|c| c.label == "RingBuffer"));
    assert!(rs_comps.iter().any(|c| c.label == "normalize_angle"));

    let ts_comps = registry.provide_completions(
        &LanguageId::new("typescript"),
        RAM_FILES[4].source,
        Position::new(1, 0),
    );
    assert!(ts_comps.iter().any(|c| c.label == "formatMetric"));

    let json_colors = registry.provide_colors(1, "  \"accent\": \"#38bdf8\",");
    assert_eq!(json_colors.len(), 1);
    assert_eq!(json_colors[0].css_color, "#38bdf8");
}

#[test]
#[ignore = "Opens a live interactive desktop window with in-RAM multi-file tabs; run with --ignored"]
fn test_open_multi_file_intellisense_window() {
    let registry = build_registry();
    let tabs: Rc<Vec<(&'static str, &'static str, &'static str, CodeEditorHandle)>> = Rc::new(
        RAM_FILES
            .iter()
            .map(|f| {
                let handle = CodeEditorHandle::new(f.source, f.language);
                handle.with_editor_mut(|ed| ed.set_auto_closing_pairs(true));
                (f.name, f.badge, f.lang_id, handle)
            })
            .collect(),
    );
    let active_tab = Signal::new(0usize);

    let config = strata::platform::WindowConfig {
        title: "Strata Editor — In-RAM Multi-File IntelliSense Test Window".to_string(),
        width: 1120,
        height: 700,
        ..strata::platform::WindowConfig::default()
    }
    .with_low_latency_text_input(true);

    let tabs_view = Rc::clone(&tabs);
    let active_view = active_tab.clone();
    let reg_view = registry.clone();

    strata::launch_with_config(
        move || {
            let idx = active_view.get().min(tabs_view.len() - 1);
            let mut tab_buttons = Vec::with_capacity(tabs_view.len());
            for (i, (name, badge, _, _)) in tabs_view.iter().enumerate() {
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
                language_registry: Some(reg_view.clone()),
                class: "flex-1 min-h-0 rounded-none border-0".to_string(),
                ..CodeEditorOptions::default()
            };
            let editor = render_interactive_editor(&tabs_view[idx].3, &options);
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
