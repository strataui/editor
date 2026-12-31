//! Layout regressions: highlighted code segments must advance exactly like the caret math, and
//! hover-popup code lines must flow horizontally.

use strata::prelude::*;
use strata_dom::{Attribute, NodeBlueprint};
use strata_editor::widget::__test_support as support;
use strata_editor::Language;
use strata_layout::tree::LayoutNode;
use strata_layout::Rect;

fn flat<'a>(bp: &'a NodeBlueprint, out: &mut Vec<&'a NodeBlueprint>) {
    match bp {
        NodeBlueprint::Fragment(c) => c.iter().for_each(|x| flat(x, out)),
        NodeBlueprint::Empty => {}
        o => out.push(o),
    }
}

fn find_pair<'a>(
    bp: &'a NodeBlueprint,
    lo: &'a LayoutNode,
    key: &str,
    val: &str,
) -> Option<(&'a NodeBlueprint, &'a LayoutNode)> {
    if let NodeBlueprint::Element {
        attributes,
        children,
        ..
    } = bp
    {
        if attributes
            .iter()
            .any(|a| matches!(a, Attribute::Property { key: k, value: v } if k == key && v == val))
        {
            return Some((bp, lo));
        }
        let mut f = Vec::new();
        children.iter().for_each(|c| flat(c, &mut f));
        for (cb, cl) in f.iter().zip(lo.children.iter()) {
            if let Some(r) = find_pair(cb, cl, key, val) {
                return Some(r);
            }
        }
    }
    None
}

fn run(root: NodeBlueprint, w: f32, h: f32) -> AppRuntime {
    AppRuntime::new(View::new(root), w, h, 1.0)
}

#[test]
fn multi_segment_highlighted_line_caret_matches_last_span_right_edge() {
    let line = "def set_mode(self, mode: str) -> None:";
    let nodes = support::highlighted_line_with_eol_caret(line, Language::Python, 13.0);
    let root = NodeBlueprint::element(
        Tag::Div,
        vec!["relative w-[800px] h-[22px] flex items-center pl-2.5 whitespace-pre font-mono".to_string()],
        vec![Attribute::property("style", "font-size: 13px;")],
        nodes,
    );
    let rt = run(root, 900.0, 60.0);

    let (wrapper_bp, wrapper) =
        find_pair(&rt.root_blueprint, &rt.layout_root, "data-editor-line-text", "true")
            .expect("line text wrapper");
    let mut kids = Vec::new();
    if let NodeBlueprint::Element { children, .. } = wrapper_bp {
        children.iter().for_each(|c| flat(c, &mut kids));
    }
    let text_boxes: Vec<Rect> = kids
        .iter()
        .zip(wrapper.children.iter())
        .filter(|(bp, _)| match bp {
            NodeBlueprint::Element { attributes, .. } => !attributes.iter().any(
                |a| matches!(a, Attribute::Property { key, .. } if key == "data-editor-caret-anchor"),
            ),
            _ => true,
        })
        .map(|(_, l)| l.geometry.border_box)
        .collect();
    assert!(text_boxes.len() >= 4, "expected multiple rendered segments");

    // Segments are contiguous: each starts exactly where the previous one ends.
    for pair in text_boxes.windows(2) {
        assert!(
            (pair[1].x - (pair[0].x + pair[0].width)).abs() < 0.01,
            "segments must tile without gaps: {pair:?}"
        );
    }
    // Every segment advances by a whole multiple of one cell.
    let cell = text_boxes
        .iter()
        .map(|b| b.width)
        .fold(f32::MAX, f32::min);
    for b in &text_boxes {
        let n = b.width / cell;
        assert!((n - n.round()).abs() < 0.01, "width {} not N * {cell}", b.width);
    }

    let last = *text_boxes.last().unwrap();
    let right_edge = last.x + last.width;
    let (_, caret) = find_pair(
        &rt.root_blueprint,
        &rt.layout_root,
        "data-editor-caret-col",
        &line.len().to_string(),
    )
    .expect("caret");
    let caret_x = caret.geometry.border_box.x;
    assert!(
        (caret_x - right_edge).abs() < 0.5,
        "caret x {caret_x} must equal last span right edge {right_edge}"
    );
}

#[test]
fn hover_highlighted_code_line_flows_tokens_horizontally() {
    let line = support::hover_code_line("str(object='') -> str", "python");
    let root = NodeBlueprint::element(
        Tag::Div,
        vec!["w-[380px]".to_string()],
        Vec::new(),
        vec![line],
    );
    let rt = run(root, 400.0, 200.0);
    let line_layout = &rt.layout_root.children[0];
    let boxes: Vec<Rect> = line_layout
        .children
        .iter()
        .map(|c| c.geometry.border_box)
        .collect();
    assert!(boxes.len() >= 5, "expected several token nodes, got {}", boxes.len());
    let y0 = boxes[0].y;
    for b in &boxes {
        assert!((b.y - y0).abs() < 1.0, "tokens must share one row: {boxes:?}");
    }
    for pair in boxes.windows(2) {
        assert!(pair[1].x >= pair[0].x - 0.01, "x must be non-decreasing: {boxes:?}");
    }
    assert!(boxes.last().unwrap().x > boxes[0].width);
}

#[test]
fn context_menu_flips_upward_and_clamps_within_viewport_bounds() {
    use strata_dom::{Event, EventType};
    use strata_editor::{render_interactive_editor, CodeEditorHandle, CodeEditorOptions};

    fn find_by_attr<'a>(
        bp: &'a NodeBlueprint,
        key: &str,
        val: &str,
    ) -> Option<&'a NodeBlueprint> {
        match bp {
            NodeBlueprint::Element {
                attributes,
                children,
                ..
            } => {
                if attributes.iter().any(
                    |a| matches!(a, Attribute::Property { key: k, value: v } if k == key && v == val),
                ) {
                    return Some(bp);
                }
                children.iter().find_map(|c| find_by_attr(c, key, val))
            }
            NodeBlueprint::Fragment(children) => {
                children.iter().find_map(|c| find_by_attr(c, key, val))
            }
            _ => None,
        }
    }

    let open_and_measure = |vh: f32, click_y: f32| -> (Rect, Rect) {
        let handle = CodeEditorHandle::new("let a = 1;\nlet b = 2;\n", Language::Rust);
        let opts = CodeEditorOptions {
            viewport_height: Some(vh),
            show_minimap: false,
            ..CodeEditorOptions::default()
        };
        let tree = render_interactive_editor(&handle, &opts);
        let vp_bp = find_by_attr(&tree, "data-editor-viewport", "true").expect("viewport bp");
        let mut rclick = Event::new(EventType::MouseDown);
        rclick.button = 2;
        rclick.offset_x = 120.0;
        rclick.offset_y = click_y as f64;
        if let NodeBlueprint::Element { attributes, .. } = vp_bp {
            for attr in attributes {
                if let Attribute::EventListener {
                    event: EventType::MouseDown,
                    handler,
                } = attr
                {
                    handler(rclick.clone());
                }
            }
        }
        let with_menu = NodeBlueprint::element(
            Tag::Div,
            vec!["w-[800px] flex flex-col".to_string()],
            Vec::new(),
            vec![
                render_interactive_editor(&handle, &opts),
                NodeBlueprint::element(
                    Tag::Div,
                    vec!["h-[24px] shrink-0".to_string()],
                    vec![Attribute::property("data-footer", "true")],
                    vec![NodeBlueprint::text("footer")],
                ),
            ],
        );
        let rt = run(with_menu, 800.0, vh + 60.0);
        let (_, vp_lo) = find_pair(&rt.root_blueprint, &rt.layout_root, "data-editor-viewport", "true")
            .expect("viewport layout");
        let (_, menu_lo) =
            find_pair(&rt.root_blueprint, &rt.layout_root, "data-editor-context-menu", "true")
                .expect("context menu layout");
        (vp_lo.geometry.border_box, menu_lo.geometry.border_box)
    };

    // Normal viewport, right-click near bottom: must flip upward and stay inside viewport.
    let (vp, menu) = open_and_measure(360.0, 330.0);
    assert!(
        menu.y >= vp.y,
        "menu top ({}) must stay at/below viewport top ({})",
        menu.y,
        vp.y
    );
    assert!(
        menu.y + menu.height <= vp.y + vp.height + 0.5,
        "menu bottom ({}) must not extend past viewport bottom ({})",
        menu.y + menu.height,
        vp.y + vp.height
    );
    assert!(
        menu.y < vp.y + 330.0 - 100.0,
        "expected menu to flip upward above click_y=330, got top={}",
        menu.y - vp.y
    );

    // Very short viewport: max-height clamp keeps menu inside viewport bounds.
    let (vp_s, menu_s) = open_and_measure(180.0, 160.0);
    assert!(
        menu_s.y >= vp_s.y,
        "short-viewport menu top ({}) must stay >= viewport top ({})",
        menu_s.y,
        vp_s.y
    );
    assert!(
        menu_s.y + menu_s.height <= vp_s.y + vp_s.height + 0.5,
        "short-viewport menu bottom ({}) must not extend past viewport bottom ({})",
        menu_s.y + menu_s.height,
        vp_s.y + vp_s.height
    );
}
