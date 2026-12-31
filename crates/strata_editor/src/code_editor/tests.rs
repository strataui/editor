use super::*;
use strata_dom::Event;
use crate::decorations::CompletionPopupState;
use crate::language::{CompletionItem, CompletionItemKind};

fn dummy_item(label: &str) -> CompletionItem {
    CompletionItem {
        label: label.to_string(),
        insert_text: label.to_string(),
        kind: CompletionItemKind::Variable,
        detail: None,
        documentation: None,
        sort_priority: 0,
    }
}

fn key(k: &str, ctrl: bool) -> Event {
    let mut ev = Event::new(strata_dom::EventType::KeyDown);
    ev.key = k.to_string();
    ev.ctrl_key = ctrl;
    ev
}

fn open_popup(ed: &mut CodeEditor, line: usize, col: usize) {
    ed.decorations_mut().completion =
        CompletionPopupState::open(line, col, vec![dummy_item("foobar")]);
    assert!(ed.decorations().completion.visible);
}

#[test]
fn cursor_navigation_clicks_and_set_cursor_dismiss_completion_popup() {
    let mut ed = CodeEditor::new("alpha\nbeta\ngamma\n", Language::Rust);

    // ArrowRight wrapping onto next line
    ed.set_cursor(Position::new(0, 5));
    open_popup(&mut ed, 0, 5);
    assert!(ed.handle_key_event(&key("ArrowRight", false)));
    assert_eq!(ed.cursors().primary().focus, Position::new(1, 0));
    assert!(!ed.decorations().completion.visible, "ArrowRight wrap must close completion");

    for k in ["ArrowLeft", "ArrowRight", "Home", "End", "PageUp", "PageDown"] {
        ed.set_cursor(Position::new(1, 2));
        open_popup(&mut ed, 1, 2);
        assert!(ed.handle_key_event(&key(k, false)));
        assert!(
            !ed.decorations().completion.visible,
            "{k} must dismiss completion popup"
        );
    }

    for k in ["ArrowLeft", "ArrowRight", "Home", "End"] {
        ed.set_cursor(Position::new(1, 2));
        open_popup(&mut ed, 1, 2);
        assert!(ed.handle_key_event(&key(k, true)));
        assert!(
            !ed.decorations().completion.visible,
            "Ctrl+{k} must dismiss completion popup"
        );
    }

    open_popup(&mut ed, 1, 2);
    ed.set_cursor(Position::new(0, 1));
    assert!(!ed.decorations().completion.visible, "set_cursor must close completion");

    open_popup(&mut ed, 0, 1);
    ed.handle_pointer_down_ex(120.0, 20.0, 1, false, false, false, 0, 88.0);
    assert!(!ed.decorations().completion.visible, "pointer click must close completion");
}

#[test]
fn backspace_never_opens_completion_from_scratch_only_refreshes_open_popup() {
    let mut ed = CodeEditor::new("foo\nfoo->bar\n", Language::Rust);

    // Backspace over identifier when popup is closed: must NOT queue completion
    ed.set_cursor(Position::new(0, 3));
    assert!(!ed.decorations().completion.visible);
    assert!(ed.handle_key_event(&key("Backspace", false)));
    assert!(!ed.decorations().completion.visible);
    assert!(
        ed.take_intelligence_requests()
            .iter()
            .all(|r| !matches!(r, EditorIntelligenceRequest::Completion { .. })),
        "Backspace must not open completion popup from scratch on identifier"
    );

    // Backspace into `->` when popup is closed: must NOT queue completion
    ed.set_cursor(Position::new(1, 6));
    assert!(ed.handle_key_event(&key("Backspace", false)));
    assert!(
        ed.take_intelligence_requests()
            .iter()
            .all(|r| !matches!(r, EditorIntelligenceRequest::Completion { .. })),
        "Backspace into `->` must not open completion popup from scratch"
    );

    // When completion IS visible, Backspace refreshes while identifier remains valid,
    // then closes when prefix becomes empty.
    ed.set_cursor(Position::new(0, 2));
    open_popup(&mut ed, 0, 2);
    assert!(ed.handle_key_event(&key("Backspace", false)));
    let reqs = ed.take_intelligence_requests();
    assert!(
        reqs.iter().any(|r| matches!(
            r,
            EditorIntelligenceRequest::Completion { pos, trigger: None }
                if *pos == Position::new(0, 1)
        )),
        "Backspace while popup open should refresh completion: {reqs:?}"
    );
    assert!(ed.handle_key_event(&key("Backspace", false)));
    assert!(
        !ed.decorations().completion.visible,
        "Backspace to empty prefix must close open completion popup"
    );
}

#[test]
fn inlay_hints_coordinate_mapping_and_hit_testing() {
    let mut ed = CodeEditor::new("compute(10, 20)", Language::Rust);
    ed.set_char_width(8.0);
    ed.decorations_mut().set_inlay_hints(
        "lsp",
        vec![
            crate::language::InlayHint {
                line: 0,
                col: 8,
                label: "a: ".to_string(),
                is_type: false,
            },
            crate::language::InlayHint {
                line: 0,
                col: 12,
                label: "b: ".to_string(),
                is_type: false,
            },
        ],
    );

    let cw = ed.char_width();
    let w_a = inlay_hint_visual_width("a: ");
    let w_b = inlay_hint_visual_width("b: ");
    let gutter = 88.0_f32;

    // Before hints
    assert!((ed.col_to_x(0, 4) - 4.0 * cw).abs() < 0.01);
    assert_eq!(ed.position_from_point(gutter + ed.col_to_x(0, 4), 5.0, gutter), Position::new(0, 4));

    // Clicking directly on the first hint snaps to its anchor col (8)
    let hint_a_mid = gutter + 8.0 * cw + w_a * 0.5;
    assert_eq!(ed.position_from_point(hint_a_mid, 5.0, gutter), Position::new(0, 8));

    // Between hints (col 10)
    let x10 = ed.col_to_x(0, 10);
    assert!((x10 - (10.0 * cw + w_a)).abs() < 0.01);
    assert_eq!(ed.position_from_point(gutter + x10, 5.0, gutter), Position::new(0, 10));

    // End of line (col 15) shifted by both hints
    let x15 = ed.col_to_x(0, 15);
    assert!((x15 - (15.0 * cw + w_a + w_b)).abs() < 0.01);
    assert_eq!(ed.position_from_point(gutter + x15, 5.0, gutter), Position::new(0, 15));
}
