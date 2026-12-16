//! Interactive multi-file in-RAM `strata-editor` workbench showcasing tab switching
//! across Python (`.py`), C++ (`.cpp`), C (`.c`), Rust (`.rs`), TypeScript (`.ts`),
//! and JSON (`.json`) with Tree-Sitter syntax highlighting and live IntelliSense
//! (completions, hover, signature help, and diagnostics) — all 100% in RAM.
//!
//! Run with:
//! `cargo run -p strata-editor --example multi_file_intellisense`

use std::rc::Rc;
use std::sync::Arc;

use strata::platform::WindowConfig;
use strata::prelude::*;
use strata_editor::{
    register_builtin_syntax_languages, render_interactive_editor, CodeEditorHandle,
    CodeEditorOptions, CompletionItem, CompletionItemKind, CompletionProvider, EditorTheme,
    HexColorProvider, HoverInfo, HoverProvider, Language, LanguageId, LanguageRegistry,
    ParameterInformation, Position, RequestContext, SignatureHelp, SignatureHelpProvider,
    SignatureInformation,
};

struct InRamFileSpec {
    filename: &'static str,
    badge: &'static str,
    badge_color: &'static str,
    language: Language,
    language_id: &'static str,
    content: &'static str,
    initial_cursor: (usize, usize),
}

const IN_RAM_FILES: &[InRamFileSpec] = &[
    InRamFileSpec {
        filename: "main.py",
        badge: "PY",
        badge_color: "text-[#60a5fa]",
        language: Language::Python,
        language_id: "python",
        initial_cursor: (16, 22),
        content: r#"# In-RAM Python script — try Ctrl+Space, hover, or typing inside compute_velocity(...)
import math

MAX_SPEED = 42.0

class WaypointTracker:
    """Tracks progress across a sequence of 2D waypoints."""

    def __init__(self, name: str, cruise_speed: float = 12.5):
        self.name = name
        self.cruise_speed = cruise_speed

    def eta_seconds(self, distance_m: float) -> float:
        """Compute estimated arrival time in seconds."""
        return distance_m / max(self.cruise_speed, 0.1)

def compute_velocity(distance: float, elapsed: float) -> float:
    """Calculate average velocity in meters per second."""
    return distance / elapsed

tracker = WaypointTracker("route-alpha", 15.0)
vel = compute_velocity(120.0, 8.0)
for idx, label in enumerate(["start", "mid", "goal"]):
    print(idx, label, vel, tracker.eta_seconds(300.0))
"#,
    },
    InRamFileSpec {
        filename: "engine.cpp",
        badge: "C++",
        badge_color: "text-[#c084fc]",
        language: Language::Cpp,
        language_id: "cpp",
        initial_cursor: (12, 24),
        content: r#"// In-RAM C++20 source — try Ctrl+Space or hover on Vec3 / clamp_scalar / std::vector
#include <algorithm>
#include <cmath>
#include <vector>

struct Vec3 {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;

    double norm() const {
        return std::sqrt(x * x + y * y + z * z);
    }
};

double clamp_scalar(double value, double lo, double hi) {
    return std::clamp(value, lo, hi);
}

int main() {
    std::vector<Vec3> samples{{1.0, 2.0, 3.0}, {4.0, 5.0, 6.0}};
    double total = 0.0;
    for (const auto& s : samples) {
        total += clamp_scalar(s.norm(), 0.0, 100.0);
    }
    return total > 0.0 ? 0 : 1;
}
"#,
    },
    InRamFileSpec {
        filename: "sensor.c",
        badge: "C",
        badge_color: "text-[#38bdf8]",
        language: Language::Cpp,
        language_id: "cpp",
        initial_cursor: (10, 18),
        content: r#"/* In-RAM C11 source — try Ctrl+Space or hover on filter_sample / printf */
#include <stdint.h>
#include <stdio.h>

typedef struct {
    uint32_t timestamp_ms;
    float reading;
} SensorFrame;

float filter_sample(float prev, float raw, float alpha) {
    return prev + alpha * (raw - prev);
}

int main(void) {
    SensorFrame frame = { 1000u, 24.5f };
    float filtered = filter_sample(20.0f, frame.reading, 0.25f);
    printf("t=%u filtered=%.2f\n", frame.timestamp_ms, filtered);
    return 0;
}
"#,
    },
    InRamFileSpec {
        filename: "lib.rs",
        badge: "RS",
        badge_color: "text-[#fb923c]",
        language: Language::Rust,
        language_id: "rust",
        initial_cursor: (13, 20),
        content: r#"// In-RAM Rust module — try Ctrl+Space or hover on RingBuffer / normalize_angle
pub struct RingBuffer<const N: usize> {
    data: [f32; N],
    len: usize,
}

impl<const N: usize> RingBuffer<N> {
    pub fn new() -> Self {
        Self { data: [0.0; N], len: 0 }
    }

    pub fn push(&mut self, value: f32) {
        let idx = self.len % N;
        self.data[idx] = value;
        self.len += 1;
    }
}

pub fn normalize_angle(deg: f32) -> f32 {
    ((deg % 360.0) + 360.0) % 360.0
}
"#,
    },
    InRamFileSpec {
        filename: "app.ts",
        badge: "TS",
        badge_color: "text-[#34d399]",
        language: Language::TypeScript,
        language_id: "typescript",
        initial_cursor: (9, 20),
        content: r#"// In-RAM TypeScript module — try Ctrl+Space or hover on formatMetric / TelemetrySample
export interface TelemetrySample {
    id: string;
    latencyMs: number;
    healthy: boolean;
}

export function formatMetric(sample: TelemetrySample, precision = 1): string {
    const status = sample.healthy ? "OK" : "WARN";
    return `${sample.id}: ${sample.latencyMs.toFixed(precision)}ms [${status}]`;
}

const demo: TelemetrySample = { id: "link-0", latencyMs: 4.25, healthy: true };
console.log(formatMetric(demo, 2));
"#,
    },
    InRamFileSpec {
        filename: "settings.json",
        badge: "JSON",
        badge_color: "text-[#facc15]",
        language: Language::Json,
        language_id: "json",
        initial_cursor: (5, 16),
        content: r##"{
  "editor": {
    "fontSize": 13,
    "tabSize": 4,
    "accentColor": "#38bdf8",
    "warningColor": "#f59e0b",
    "errorColor": "#ef4444"
  },
  "languages": ["python", "cpp", "c", "rust", "typescript", "json"]
}
"##,
    },
];

// ---------------------------------------------------------------------------
// Lightweight in-RAM fallback IntelliSense for Rust, C/C++, and TypeScript
// (Python uses the built-in `LanguageRegistry::register_python_fallback()`)
// ---------------------------------------------------------------------------

struct StaticSymbol {
    name: &'static str,
    kind: CompletionItemKind,
    signature: &'static str,
    params: &'static [&'static str],
    doc: &'static str,
}

struct SimpleLangProvider {
    lang_id: &'static str,
    triggers: &'static [&'static str],
    symbols: &'static [StaticSymbol],
}

impl SimpleLangProvider {
    fn identifier_prefix(text: &str, pos: Position) -> String {
        let Some(line) = text.split('\n').nth(pos.line) else {
            return String::new();
        };
        let chars: Vec<char> = line.chars().collect();
        let end = pos.col.min(chars.len());
        let mut start = end;
        while start > 0 && (chars[start - 1].is_ascii_alphanumeric() || chars[start - 1] == '_') {
            start -= 1;
        }
        chars[start..end].iter().collect()
    }

    fn identifier_at(text: &str, pos: Position) -> Option<String> {
        let line = text.split('\n').nth(pos.line)?;
        let chars: Vec<char> = line.chars().collect();
        if chars.is_empty() {
            return None;
        }
        let mut idx = pos.col.min(chars.len());
        if idx == chars.len() || !(chars[idx].is_ascii_alphanumeric() || chars[idx] == '_') {
            if idx > 0 && (chars[idx - 1].is_ascii_alphanumeric() || chars[idx - 1] == '_') {
                idx -= 1;
            } else {
                return None;
            }
        }
        let mut start = idx;
        while start > 0 && (chars[start - 1].is_ascii_alphanumeric() || chars[start - 1] == '_') {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
            end += 1;
        }
        Some(chars[start..end].iter().collect())
    }
}

impl CompletionProvider for SimpleLangProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new(self.lang_id)
    }

    fn trigger_sequences(&self) -> &'static [&'static str] {
        self.triggers
    }

    fn provide_completions(&self, text: &str, pos: Position) -> Vec<CompletionItem> {
        let prefix = Self::identifier_prefix(text, pos).to_ascii_lowercase();
        self.symbols
            .iter()
            .filter(|s| prefix.is_empty() || s.name.to_ascii_lowercase().starts_with(&prefix))
            .enumerate()
            .map(|(idx, s)| CompletionItem {
                label: s.name.to_string(),
                insert_text: s.name.to_string(),
                kind: s.kind,
                detail: Some(s.signature.to_string()),
                documentation: Some(s.doc.to_string()),
                sort_priority: idx as u32,
            })
            .collect()
    }
}

impl HoverProvider for SimpleLangProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new(self.lang_id)
    }

    fn provide_hover(&self, text: &str, pos: Position) -> Option<HoverInfo> {
        let word = Self::identifier_at(text, pos)?;
        let sym = self.symbols.iter().find(|s| s.name == word)?;
        Some(HoverInfo {
            title: sym.name.to_string(),
            markdown: format!("```{}\n{}\n```\n\n{}", self.lang_id, sym.signature, sym.doc),
            range: None,
        })
    }
}

impl SignatureHelpProvider for SimpleLangProvider {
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
        let prefix: String = line.chars().take(pos.col).collect();
        let open = prefix.rfind('(')?;
        let before = prefix[..open].trim_end();
        let callee_start = before
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map_or(0, |i| i + 1);
        let callee = &before[callee_start..];
        let commas = prefix[open + 1..].chars().filter(|&c| c == ',').count();
        let sym = self.symbols.iter().find(|s| s.name == callee)?;
        let active = if sym.params.is_empty() {
            None
        } else {
            Some(commas.min(sym.params.len() - 1))
        };
        Some(SignatureHelp {
            signatures: vec![SignatureInformation {
                label: sym.signature.to_string(),
                documentation: Some(sym.doc.to_string()),
                parameters: sym
                    .params
                    .iter()
                    .map(|p| ParameterInformation {
                        label: (*p).to_string(),
                        documentation: None,
                    })
                    .collect(),
                active_parameter: active,
            }],
            active_signature: 0,
            active_parameter: active,
        })
    }
}

const CPP_SYMBOLS: &[StaticSymbol] = &[
    StaticSymbol {
        name: "Vec3",
        kind: CompletionItemKind::Struct,
        signature: "struct Vec3 { double x, y, z; }",
        params: &[],
        doc: "3D double-precision vector with Euclidean `norm()`.",
    },
    StaticSymbol {
        name: "clamp_scalar",
        kind: CompletionItemKind::Function,
        signature: "double clamp_scalar(double value, double lo, double hi)",
        params: &["double value", "double lo", "double hi"],
        doc: "Clamps `value` to the closed interval `[lo, hi]`.",
    },
    StaticSymbol {
        name: "filter_sample",
        kind: CompletionItemKind::Function,
        signature: "float filter_sample(float prev, float raw, float alpha)",
        params: &["float prev", "float raw", "float alpha"],
        doc: "First-order exponential moving average filter.",
    },
    StaticSymbol {
        name: "SensorFrame",
        kind: CompletionItemKind::Struct,
        signature: "typedef struct { uint32_t timestamp_ms; float reading; } SensorFrame",
        params: &[],
        doc: "Timestamped scalar sensor measurement.",
    },
    StaticSymbol {
        name: "printf",
        kind: CompletionItemKind::Function,
        signature: "int printf(const char *fmt, ...)",
        params: &["const char *fmt", "..."],
        doc: "Writes formatted output to `stdout`.",
    },
    StaticSymbol {
        name: "vector",
        kind: CompletionItemKind::Class,
        signature: "template <class T> class std::vector",
        params: &[],
        doc: "Contiguous growable sequence container from `<vector>`.",
    },
];

const RUST_SYMBOLS: &[StaticSymbol] = &[
    StaticSymbol {
        name: "RingBuffer",
        kind: CompletionItemKind::Struct,
        signature: "pub struct RingBuffer<const N: usize>",
        params: &[],
        doc: "Fixed-capacity stack-allocated ring buffer.",
    },
    StaticSymbol {
        name: "normalize_angle",
        kind: CompletionItemKind::Function,
        signature: "pub fn normalize_angle(deg: f32) -> f32",
        params: &["deg: f32"],
        doc: "Normalizes an angle in degrees into `[0.0, 360.0)`.",
    },
    StaticSymbol {
        name: "push",
        kind: CompletionItemKind::Method,
        signature: "pub fn push(&mut self, value: f32)",
        params: &["&mut self", "value: f32"],
        doc: "Appends a sample to the ring buffer, overwriting the oldest slot when full.",
    },
    StaticSymbol {
        name: "Vec",
        kind: CompletionItemKind::Struct,
        signature: "pub struct Vec<T>",
        params: &[],
        doc: "A contiguous growable array type.",
    },
    StaticSymbol {
        name: "Option",
        kind: CompletionItemKind::Enum,
        signature: "pub enum Option<T> { None, Some(T) }",
        params: &[],
        doc: "Optional value representation.",
    },
];

const TS_SYMBOLS: &[StaticSymbol] = &[
    StaticSymbol {
        name: "TelemetrySample",
        kind: CompletionItemKind::Interface,
        signature: "interface TelemetrySample { id: string; latencyMs: number; healthy: boolean }",
        params: &[],
        doc: "Structured latency/health telemetry sample.",
    },
    StaticSymbol {
        name: "formatMetric",
        kind: CompletionItemKind::Function,
        signature: "function formatMetric(sample: TelemetrySample, precision?: number): string",
        params: &["sample: TelemetrySample", "precision?: number"],
        doc: "Formats a telemetry sample into a single-line status string.",
    },
    StaticSymbol {
        name: "console",
        kind: CompletionItemKind::Module,
        signature: "declare var console: Console",
        params: &[],
        doc: "Standard runtime logging console.",
    },
];

fn build_intellisense_registry() -> LanguageRegistry {
    let registry = LanguageRegistry::new();
    register_builtin_syntax_languages(&registry);
    registry.register_python_fallback();
    registry.register_color_provider(Arc::new(HexColorProvider));

    for (lang_id, triggers, symbols) in [
        ("cpp", &[".", "->", "::"] as &[&str], CPP_SYMBOLS),
        ("rust", &[".", "::"], RUST_SYMBOLS),
        ("typescript", &["."], TS_SYMBOLS),
    ] {
        let provider = Arc::new(SimpleLangProvider {
            lang_id,
            triggers,
            symbols,
        });
        registry.register_completion_provider(Arc::clone(&provider) as Arc<dyn CompletionProvider>);
        registry.register_hover_provider(Arc::clone(&provider) as Arc<dyn HoverProvider>);
        registry
            .register_signature_help_provider(Arc::clone(&provider) as Arc<dyn SignatureHelpProvider>);
    }

    registry
}

struct InRamTab {
    filename: &'static str,
    badge: &'static str,
    badge_color: &'static str,
    language_id: &'static str,
    initial_rev: u64,
    handle: CodeEditorHandle,
}

fn main() -> Result<(), String> {
    let registry = build_intellisense_registry();

    // Create all file buffers 100% in RAM (no disk files created).
    let tabs: Rc<Vec<InRamTab>> = Rc::new(
        IN_RAM_FILES
            .iter()
            .map(|spec| {
                let handle = CodeEditorHandle::new(spec.content, spec.language);
                handle.with_editor_mut(|ed| {
                    ed.set_auto_closing_pairs(true);
                    ed.cursors_mut()
                        .set_single(Position::new(spec.initial_cursor.0, spec.initial_cursor.1));
                });
                let initial_rev = handle.edit_revision();
                InRamTab {
                    filename: spec.filename,
                    badge: spec.badge,
                    badge_color: spec.badge_color,
                    language_id: spec.language_id,
                    initial_rev,
                    handle,
                }
            })
            .collect(),
    );

    let active_tab = Signal::new(0usize);

    let config = WindowConfig {
        title: "Strata Editor — Multi-File In-RAM IntelliSense Workbench".to_string(),
        width: 1160,
        height: 740,
        ..WindowConfig::default()
    }
    .with_low_latency_text_input(true);

    let tabs_for_view = Rc::clone(&tabs);
    let active_for_view = active_tab.clone();
    let registry_for_view = registry.clone();

    strata::launch_with_config(
        move || {
            let current_idx = active_for_view.get().min(tabs_for_view.len() - 1);
            let current_tab = &tabs_for_view[current_idx];

            // Build top tab bar for instant in-RAM file switching
            let mut tab_nodes: Vec<NodeBlueprint> = Vec::with_capacity(tabs_for_view.len());
            for (idx, tab) in tabs_for_view.iter().enumerate() {
                let is_active = idx == current_idx;
                let is_dirty = tab.handle.edit_revision() != tab.initial_rev;
                let active_sig = active_for_view.clone();

                let tab_classes = if is_active {
                    "flex flex-row items-center gap-1.5 px-3 py-1.5 text-[12px] font-medium bg-[#1e1e1e] text-[#f1f5f9] border-t-2 border-t-[#38bdf8] border-r border-r-[#2d2d30] cursor-pointer select-none whitespace-nowrap"
                } else {
                    "flex flex-row items-center gap-1.5 px-3 py-1.5 text-[12px] bg-[#252526] text-[#9ca3af] hover:bg-[#2a2d2e] hover:text-[#e5e7eb] border-t-2 border-t-transparent border-r border-r-[#2d2d30] cursor-pointer select-none whitespace-nowrap"
                };

                let mut label_children = vec![
                    NodeBlueprint::element(
                        Tag::Span,
                        vec![format!(
                            "text-[10px] font-bold tracking-wide {}",
                            tab.badge_color
                        )],
                        Vec::new(),
                        vec![NodeBlueprint::text(tab.badge)],
                    ),
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-nowrap".to_string()],
                        Vec::new(),
                        vec![NodeBlueprint::text(tab.filename)],
                    ),
                ];
                if is_dirty {
                    label_children.push(NodeBlueprint::element(
                        Tag::Span,
                        vec!["text-[#38bdf8] text-[12px]".to_string()],
                        Vec::new(),
                        vec![NodeBlueprint::text("•")],
                    ));
                }

                tab_nodes.push(NodeBlueprint::element(
                    Tag::Button,
                    vec![tab_classes.to_string()],
                    vec![Attribute::EventListener {
                        event: EventType::Click,
                        handler: Rc::new(move |_| {
                            active_sig.set(idx);
                        }),
                    }],
                    label_children,
                ));
            }

            let hint_bar = NodeBlueprint::element(
                Tag::Div,
                vec![
                    "flex flex-row items-center gap-3 ml-auto px-3 text-[11px] text-[#94a3b8] whitespace-nowrap"
                        .to_string(),
                ],
                Vec::new(),
                vec![
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["text-[#64748b]".to_string()],
                        Vec::new(),
                        vec![NodeBlueprint::text(format!(
                            "RAM · {}",
                            current_tab.language_id
                        ))],
                    ),
                    NodeBlueprint::element(
                        Tag::Span,
                        Vec::new(),
                        Vec::new(),
                        vec![NodeBlueprint::text(
                            "Ctrl+Space: Complete · Ctrl+Shift+Space: Signature · Ctrl+F: Find",
                        )],
                    ),
                ],
            );

            let mut bar_children = tab_nodes;
            bar_children.push(hint_bar);

            let tab_bar = NodeBlueprint::element(
                Tag::Div,
                vec![
                    "w-full h-[36px] flex flex-row items-center bg-[#252526] border-b border-[#2d2d30] shrink-0"
                        .to_string(),
                ],
                Vec::new(),
                bar_children,
            );

            let options = CodeEditorOptions {
                show_line_numbers: true,
                show_fold_gutter: true,
                show_minimap: true,
                show_status_bar: true,
                show_sticky_scroll: true,
                read_only: false,
                font_size: 13.0,
                line_height: 22.0,
                viewport_height: None,
                theme: Some(EditorTheme::obsidian_dark()),
                language_registry: Some(registry_for_view.clone()),
                class: "flex-1 min-h-0 rounded-none border-0".to_string(),
                ..CodeEditorOptions::default()
            };

            let editor_node = render_interactive_editor(&current_tab.handle, &options);

            View::new(NodeBlueprint::element(
                Tag::Div,
                vec!["w-full h-full flex flex-col bg-[#1e1e1e] text-[#d4d4d4]".to_string()],
                Vec::new(),
                vec![tab_bar, editor_node],
            ))
        },
        config,
    )
}
