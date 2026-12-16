//! Interactive multi-file in-RAM `strata-editor` workbench powered by the central
//! [`LanguageServerManager`].
//!
//! - Switches instantaneously between 6 in-RAM tabs (`.py`, `.cpp`, `.c`, `.rs`, `.ts`, `.json`)
//!   preserving edits, cursors, selections, undo history, and modified indicators in RAM.
//! - Auto-detects installed external LSP servers (`basedpyright`/`pyright`/`pylsp`, `clangd`,
//!   `rust-analyzer`, `typescript-language-server`) and shares one process per language family.
//! - Seamlessly falls back to built-in pure-Rust IntelliSense (auto-suggest as you type,
//!   hover, signature help, document symbols, color swatches) when a server binary is not installed.
//!
//! Run with:
//! `cargo run -p strata-editor --example multi_file_intellisense`

use std::rc::Rc;

use strata::platform::WindowConfig;
use strata::prelude::*;
use strata_editor::{
    render_interactive_editor, CodeEditorHandle, CodeEditorOptions, EditorTheme, Language,
    LanguageId, LanguageServerManager, LanguageServerStatus, Position,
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
        initial_cursor: (17, 22),
        content: r#"# In-RAM Python script — start typing any identifier, '.', '(', or press Ctrl+Space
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
        initial_cursor: (14, 24),
        content: r#"// In-RAM C++20 source — start typing any identifier, '.', '::', '(', or Ctrl+Space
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
        language_id: "c",
        initial_cursor: (10, 18),
        content: r#"/* In-RAM C11 source — start typing any identifier, '(', or press Ctrl+Space */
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
        content: r#"// In-RAM Rust module — start typing any identifier, '::', '(', or Ctrl+Space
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
        content: r#"// In-RAM TypeScript module — start typing any identifier, '.', '(', or Ctrl+Space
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
        filename: "Cargo.toml",
        badge: "TOML",
        badge_color: "text-[#f472b6]",
        language: Language::Toml,
        language_id: "toml",
        initial_cursor: (3, 12),
        content: r#"[package]
name = "demo-app"
version = "0.1.0"
edition = "2021"

[dependencies]
serde = { version = "1.0", features = ["derive"] }

[profile.release]
opt-level = 3
lto = "thin"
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

struct InRamTab {
    filename: &'static str,
    badge: &'static str,
    badge_color: &'static str,
    uri: String,
    status: LanguageServerStatus,
    initial_rev: u64,
    handle: CodeEditorHandle,
}

fn main() -> Result<(), String> {
    let workspace_root = std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir());
    let lsp_manager =
        LanguageServerManager::for_app(&workspace_root, "strata-editor").with_auto_install(true);

    // Create all 6 file buffers 100% in RAM and attach each through the central LanguageServerManager.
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
                let uri = format!("file:///in-ram/{}", spec.filename);
                let status =
                    lsp_manager.attach_handle(&handle, uri.clone(), LanguageId::new(spec.language_id));
                let initial_rev = handle.edit_revision();
                InRamTab {
                    filename: spec.filename,
                    badge: spec.badge,
                    badge_color: spec.badge_color,
                    uri,
                    status,
                    initial_rev,
                    handle,
                }
            })
            .collect(),
    );

    let active_tab = Signal::new(0usize);

    let config = WindowConfig {
        title: "Strata Editor — Multi-File In-RAM IntelliSense Workbench".to_string(),
        width: 1180,
        height: 740,
        ..WindowConfig::default()
    }
    .with_low_latency_text_input(true);

    let tabs_for_view = Rc::clone(&tabs);
    let active_for_view = active_tab.clone();
    let manager_for_view = lsp_manager.clone();
    let ws_root_str = workspace_root.to_string_lossy().into_owned();

    strata::launch_with_config(
        move || {
            let current_idx = active_for_view.get().min(tabs_for_view.len() - 1);
            let current_tab = &tabs_for_view[current_idx];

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

            let status_color = if current_tab.status.is_lsp_connected() {
                "text-[#34d399]"
            } else {
                "text-[#38bdf8]"
            };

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
                        vec![format!("font-medium {status_color}")],
                        Vec::new(),
                        vec![NodeBlueprint::text(current_tab.status.short_label())],
                    ),
                    NodeBlueprint::element(
                        Tag::Span,
                        Vec::new(),
                        Vec::new(),
                        vec![NodeBlueprint::text(
                            "Auto-Complete · Ctrl+Space · Ctrl+Shift+Space · Ctrl+F",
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
                language_registry: Some(manager_for_view.registry().clone()),
                document_uri: Some(current_tab.uri.clone()),
                workspace_root: Some(ws_root_str.clone()),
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
