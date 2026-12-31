//! Unit tests for `widget` rendering, selection stability, sticky scroll, and Find & Replace.

mod editor_ux_tests;

mod selection_stability_tests {
    use strata_dom::{Attribute, NodeBlueprint};

    use crate::code_editor::RenderWhitespace;
    use crate::theme::EditorTheme;
    use crate::widget::spans::build_themed_line_spans;

    fn all_text(nodes: &[NodeBlueprint]) -> String {
        fn walk(n: &NodeBlueprint, out: &mut String) {
            match n {
                NodeBlueprint::Text(s) => out.push_str(s),
                NodeBlueprint::Element { children, .. } => {
                    for c in children {
                        walk(c, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = String::new();
        for n in nodes {
            walk(n, &mut out);
        }
        out
    }

    fn has_attr(nodes: &[NodeBlueprint], key: &str) -> bool {
        fn walk(n: &NodeBlueprint, key: &str) -> bool {
            if let NodeBlueprint::Element {
                attributes,
                children,
                ..
            } = n
            {
                for a in attributes {
                    if let Attribute::Property { key: k, .. } = a {
                        if k == key {
                            return true;
                        }
                    }
                }
                return children.iter().any(|c| walk(c, key));
            }
            false
        }
        nodes.iter().any(|n| walk(n, key))
    }

    fn build(sel: &[(usize, usize)], carets: &[usize]) -> Vec<NodeBlueprint> {
        build_themed_line_spans(
            "let value = 42;  ",
            &[],
            &EditorTheme::default(),
            &[],
            0,
            sel,
            None,
            carets,
            &[],
            &[],
            &[],
            22.0,
            RenderWhitespace::Selection,
            false,
            13.0,
            true,
            "line",
        )
    }

    #[test]
    fn matching_bracket_never_splits_or_shifts_text_spans() {
        let build_b = |b: Option<usize>| {
            build_themed_line_spans(
                "foo(bar) baz",
                &[],
                &EditorTheme::default(),
                &[],
                0,
                &[],
                b,
                &[],
                &[],
                &[],
                &[],
                22.0,
                RenderWhitespace::Selection,
                false,
                13.0,
                true,
                "line",
            )
        };
        let (a, b) = (build_b(None), build_b(Some(3)));
        assert_eq!(all_text(&a), all_text(&b));
        assert_eq!(a.len() + 1, b.len());
        assert!(has_attr(&b, "data-editor-bracket-match"));
        assert!(!has_attr(&a, "data-editor-bracket-match"));
    }

    #[test]
    fn selection_and_caret_never_change_rendered_text() {
        let plain = build(&[], &[0]);
        let selected = build(&[(4, 9)], &[9]);
        assert_eq!(all_text(&plain), all_text(&selected));
        assert_eq!(all_text(&selected), "let value = 42;  ");
        assert!(has_attr(&selected, "data-editor-selection"));
        assert!(has_attr(&selected, "data-editor-caret-col"));
        assert!(!has_attr(&plain, "data-editor-selection"));
    }
}

mod sticky_highlight_tests {
    use crate::syntax::Language;
    use crate::widget::{CodeEditorHandle, CodeEditorOptions};

    #[test]
    fn sticky_rows_are_syntax_colored() {
        let src = "fn outer() {\n    let a = 1;\n}\n";
        let handle = CodeEditorHandle::new(src, Language::Rust);
        handle.with_editor_mut(|ed| {
            ed.decorations_mut()
                .set_sticky_scopes(vec![crate::language::StickyScope {
                    line_idx: 0,
                    text: "fn outer() {".to_string(),
                    depth: 0,
                }]);
        });
        let tree = handle.render_interactive(&CodeEditorOptions::default());
        let dbg = format!("{tree:?}");
        let idx = dbg.find("data-sticky-line").expect("sticky row");
        assert!(
            dbg[idx..].contains("color: "),
            "sticky row must carry token colors"
        );
    }
}

mod find_bar_tests {
    use strata_dom::{Attribute, Event, EventType, NodeBlueprint};

    use crate::code_editor::CodeEditor;
    use crate::syntax::Language;
    use crate::widget::{CodeEditorHandle, CodeEditorOptions};

    fn find_element<'a>(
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
                    if let Some(found) = find_element(child, attr_key, attr_val) {
                        return Some(found);
                    }
                }
                None
            }
            NodeBlueprint::Fragment(children) => {
                for child in children {
                    if let Some(found) = find_element(child, attr_key, attr_val) {
                        return Some(found);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn collect_find_bar_classes(bp: &NodeBlueprint, out: &mut Vec<String>) {
        match bp {
            NodeBlueprint::Element {
                classes, children, ..
            } => {
                out.extend(classes.iter().map(str::to_string));
                for child in children {
                    collect_find_bar_classes(child, out);
                }
            }
            NodeBlueprint::Fragment(children) => {
                for child in children {
                    collect_find_bar_classes(child, out);
                }
            }
            _ => {}
        }
    }

    fn prop_value(bp: &NodeBlueprint, key_name: &str) -> Option<String> {
        if let NodeBlueprint::Element { attributes, .. } = bp {
            attributes.iter().find_map(|a| match a {
                Attribute::Property { key, value } if key == key_name => Some(value.clone()),
                _ => None,
            })
        } else {
            None
        }
    }

    #[test]
    fn find_bar_uses_sans_font_and_top_aligned_chevron() {
        let handle = CodeEditorHandle::new("fn main() {\n    let x = 1;\n}\n", Language::Rust);
        handle.open_replace();
        let tree = handle.render_interactive(&CodeEditorOptions::default());

        let bar = find_element(&tree, "data-find-replace-bar", "true").expect("find bar");
        let mut all_classes = Vec::new();
        collect_find_bar_classes(bar, &mut all_classes);
        let joined = all_classes.join(" ");
        assert!(
            joined.contains("font-sans"),
            "find bar chrome must use font-sans"
        );
        assert!(
            !joined.contains("font-mono"),
            "find bar chrome must not use font-mono: {joined}"
        );

        for (attr, val) in [
            ("data-find-input", "query"),
            ("data-find-input", "replace"),
            ("data-find-status", "true"),
            ("data-find-action", "case"),
            ("data-find-action", "toggle-replace"),
        ] {
            let el =
                find_element(bar, attr, val).unwrap_or_else(|| panic!("missing {attr}={val}"));
            let mut cls = Vec::new();
            collect_find_bar_classes(el, &mut cls);
            let s = cls.join(" ");
            assert!(
                s.contains("font-sans"),
                "{attr}={val} missing font-sans: {s}"
            );
            assert!(
                !s.contains("font-mono"),
                "{attr}={val} must not have font-mono: {s}"
            );
        }

        let chevron = find_element(bar, "data-find-action", "toggle-replace").expect("chevron");
        if let NodeBlueprint::Element { classes, .. } = chevron {
            let s = classes.join(" ");
            assert!(
                s.contains("h-6") && s.contains("self-start"),
                "chevron classes: {s}"
            );
            assert!(
                !s.contains("self-stretch"),
                "chevron must not self-stretch: {s}"
            );
        }
    }

    #[test]
    fn find_and_replace_inputs_stop_input_propagation_and_have_autofocus() {
        let initial = "alpha beta\n";
        let handle = CodeEditorHandle::new(initial, Language::PlainText);
        handle.open_replace();
        let tree = handle.render_interactive(&CodeEditorOptions::default());

        let query_input = find_element(&tree, "data-find-input", "query").expect("query input");
        assert_eq!(prop_value(query_input, "autofocus").as_deref(), Some("true"));
        assert_eq!(
            prop_value(query_input, "id").as_deref(),
            Some(handle.find_input_dom_id().as_str())
        );

        if let NodeBlueprint::Element { attributes, .. } = query_input {
            let on_input = attributes
                .iter()
                .find_map(|a| match a {
                    Attribute::EventListener {
                        event: EventType::Input,
                        handler,
                    } => Some(handler),
                    _ => None,
                })
                .expect("query input listener");
            let ev = Event::with_value(EventType::Input, "beta");
            on_input(ev.clone());
            assert!(
                ev.propagation_stopped.get(),
                "query Input must stop propagation"
            );
        }
        assert_eq!(handle.with_editor(|ed| ed.search().query.clone()), "beta");
        assert_eq!(handle.text(), initial);

        let replace_input =
            find_element(&tree, "data-find-input", "replace").expect("replace input");
        if let NodeBlueprint::Element { attributes, .. } = replace_input {
            let on_input = attributes
                .iter()
                .find_map(|a| match a {
                    Attribute::EventListener {
                        event: EventType::Input,
                        handler,
                    } => Some(handler),
                    _ => None,
                })
                .expect("replace input listener");
            let ev = Event::with_value(EventType::Input, "gamma");
            on_input(ev.clone());
            assert!(
                ev.propagation_stopped.get(),
                "replace Input must stop propagation"
            );
        }
        assert_eq!(
            handle.with_editor(|ed| ed.search().replacement.clone()),
            "gamma"
        );
        assert_eq!(handle.text(), initial);
    }

    fn key_ev(k: &str) -> Event {
        let mut ev = Event::new(EventType::KeyDown);
        ev.key = k.to_string();
        ev
    }

    #[test]
    fn escape_closes_find_and_never_inserts_characters() {
        let initial = "let a = 1;\n";
        let mut ed = CodeEditor::new(initial, Language::Rust);
        ed.open_find();
        ed.decorations_mut().hover.visible = true;

        assert!(ed.search().is_open);
        assert!(ed.handle_key_event(&key_ev("Escape")));
        assert!(!ed.search().is_open, "Escape must close open Find bar");
        assert!(ed.decorations().hover.visible, "Find closes before hover");
        assert!(ed.handle_key_event(&key_ev("Escape")));
        assert!(!ed.decorations().hover.visible, "Next Escape hides hover");
        assert_eq!(ed.text(), initial);

        for k in ["Escape", "Esc", "\u{1b}"] {
            ed.open_find();
            assert!(ed.handle_key_event(&key_ev(k)));
            assert!(!ed.search().is_open, "{k} must close open Find bar");
            assert!(!ed.handle_key_event(&key_ev(k)));

            let mut inp = Event::with_value(EventType::Input, k);
            inp.key = k.to_string();
            assert!(!ed.handle_input_event(&inp));
        }
        assert_eq!(ed.text(), initial);
    }

    fn cmd_key(k: &str, shift: bool) -> Event {
        let mut ev = Event::new(EventType::KeyDown);
        ev.key = k.to_string();
        ev.ctrl_key = true;
        ev.shift_key = shift;
        ev
    }

    #[test]
    fn undo_redo_steps_through_cursor_selection_and_edits() {
        let mut ed = CodeEditor::new("abc\ndef\n", Language::PlainText);
        let start = ed.cursors().primary().focus;
        ed.handle_key_event(&cmd_key("a", false));
        let selected = ed.cursors().all().to_vec();
        assert!(!selected[0].is_collapsed());
        ed.handle_key_event(&cmd_key("z", false));
        assert_eq!(ed.cursors().primary().focus, start);
        assert!(ed.cursors().primary().is_collapsed());
        assert_eq!(ed.text(), "abc\ndef\n");
        ed.redo();
        assert_eq!(ed.cursors().all(), selected.as_slice());
    }
}
