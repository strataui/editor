//! Floating inline Find & Replace overlay bar.

use strata_dom::{Attribute, Event, EventType, NodeBlueprint, Tag};

use crate::code_editor::CodeEditor;
use crate::search::FindReplaceState;
use crate::theme::EditorTheme;

use super::handle::CodeEditorHandle;
use super::options::CodeEditorOptions;

fn make_find_toggle_btn(
    theme: &EditorTheme,
    label: &str,
    title: &str,
    active: bool,
    attr: &str,
    on_click: Box<dyn Fn(Event)>,
) -> NodeBlueprint {
    let style = if active {
        format!(
            "background-color: {}; color: {}; border-color: {};",
            theme.selection_bg, theme.fg, theme.caret
        )
    } else {
        format!(
            "background-color: transparent; color: {}; border-color: transparent;",
            theme.gutter_fg
        )
    };
    NodeBlueprint::element(
        Tag::Button,
        vec!["px-1 py-0.5 text-[11px] font-sans rounded-[3px] border cursor-pointer whitespace-nowrap shrink-0 hover:bg-white/10".to_string()],
        vec![
            Attribute::property("data-find-action", attr),
            Attribute::property("title", title),
            Attribute::property("style", style),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Click, move |e: Event| {
                e.stop_propagation();
                on_click(e);
            }),
        ],
        vec![NodeBlueprint::text(label)],
    )
}

fn build_find_row(
    handle: &CodeEditorHandle,
    search: &FindReplaceState,
    theme: &EditorTheme,
) -> NodeBlueprint {
    let status = if search.query.is_empty() {
        "No results".to_string()
    } else {
        search.status_label()
    };

    let h_query = handle.clone();
    let h_case = handle.clone();
    let h_word = handle.clone();
    let h_regex = handle.clone();
    let h_prev = handle.clone();
    let h_next = handle.clone();
    let h_close = handle.clone();
    let h_find_key = handle.clone();

    let find_input_box = NodeBlueprint::element(
        Tag::Div,
        vec!["flex items-center flex-1 min-w-[160px] rounded-[2px] border px-1".to_string()],
        vec![Attribute::property(
            "style",
            format!(
                "background-color: {}; border-color: {};",
                theme.bg, theme.panel_border
            ),
        )],
        vec![
            NodeBlueprint::element(
                Tag::Input,
                vec!["flex-1 min-w-[84px] px-1 py-0.5 text-xs font-sans bg-transparent border-0 outline-none".to_string()],
                vec![
                    Attribute::property("id", handle.find_input_dom_id()),
                    Attribute::property("autofocus", "true"),
                    Attribute::property("type", "text"),
                    Attribute::property("placeholder", "Find"),
                    Attribute::property("value", search.query.clone()),
                    Attribute::property("data-find-input", "query"),
                    Attribute::property("style", format!("color: {};", theme.fg)),
                    Attribute::event_listener(EventType::MouseDown, |e: Event| {
                        e.stop_propagation();
                    }),
                    Attribute::event_listener(EventType::Input, move |e: Event| {
                        e.stop_propagation();
                        h_query.with_editor_mut(|editor| editor.set_find_query(e.value.clone()));
                    }),
                    Attribute::event_listener(EventType::KeyDown, move |e: Event| {
                        match e.key.as_str() {
                            "Escape" | "Esc" | "\u{1b}" => {
                                e.prevent_default();
                                e.stop_propagation();
                                h_find_key.with_editor_mut(CodeEditor::close_find);
                            }
                            "Enter" => {
                                e.prevent_default();
                                e.stop_propagation();
                                let shift = e.shift_key;
                                h_find_key.with_editor_mut(|editor| {
                                    if shift {
                                        let _ = editor.find_prev();
                                    } else {
                                        let _ = editor.find_next();
                                    }
                                });
                            }
                            _ => {
                                e.stop_propagation();
                            }
                        }
                    }),
                ],
                Vec::new(),
            ),
            make_find_toggle_btn(
                theme,
                "Aa",
                "Match Case (Alt+C)",
                search.case_sensitive,
                "case",
                Box::new(move |_| {
                    h_case.with_editor_mut(|editor| {
                        let mut s = std::mem::take(editor.search_mut());
                        s.toggle_case_sensitive(editor.buffer());
                        *editor.search_mut() = s;
                    });
                }),
            ),
            make_find_toggle_btn(
                theme,
                "ab",
                "Match Whole Word (Alt+W)",
                search.whole_word,
                "whole-word",
                Box::new(move |_| {
                    h_word.with_editor_mut(|editor| {
                        let mut s = std::mem::take(editor.search_mut());
                        s.toggle_whole_word(editor.buffer());
                        *editor.search_mut() = s;
                    });
                }),
            ),
            make_find_toggle_btn(
                theme,
                ".*",
                "Use Regular Expression (Alt+R)",
                search.use_regex,
                "regex",
                Box::new(move |_| {
                    h_regex.with_editor_mut(|editor| {
                        let mut s = std::mem::take(editor.search_mut());
                        s.toggle_regex(editor.buffer());
                        *editor.search_mut() = s;
                    });
                }),
            ),
        ],
    );

    NodeBlueprint::element(
        Tag::Div,
        vec!["flex items-center gap-1 w-full".to_string()],
        Vec::new(),
        vec![
            find_input_box,
            NodeBlueprint::element(
                Tag::Span,
                vec!["text-[11px] font-sans px-1 min-w-[60px] text-center select-none whitespace-nowrap shrink-0".to_string()],
                vec![
                    Attribute::property("data-find-status", "true"),
                    Attribute::property("style", format!("color: {};", theme.gutter_active_fg)),
                ],
                vec![NodeBlueprint::text(status)],
            ),
            make_find_toggle_btn(
                theme,
                "↑",
                "Previous Match (Shift+Enter)",
                false,
                "prev",
                Box::new(move |_| {
                    h_prev.with_editor_mut(|editor| {
                        let _ = editor.find_prev();
                    });
                }),
            ),
            make_find_toggle_btn(
                theme,
                "↓",
                "Next Match (Enter)",
                false,
                "next",
                Box::new(move |_| {
                    h_next.with_editor_mut(|editor| {
                        let _ = editor.find_next();
                    });
                }),
            ),
            make_find_toggle_btn(
                theme,
                "×",
                "Close (Escape)",
                false,
                "close",
                Box::new(move |_| {
                    h_close.with_editor_mut(CodeEditor::close_find);
                }),
            ),
        ],
    )
}

fn build_replace_row(
    handle: &CodeEditorHandle,
    search: &FindReplaceState,
    theme: &EditorTheme,
    options: &CodeEditorOptions,
) -> NodeBlueprint {
    let h_repl_in = handle.clone();
    let h_repl_key = handle.clone();
    let h_preserve = handle.clone();
    let h_repl_one = handle.clone();
    let h_repl_all = handle.clone();
    let cb_repl_enter = options.on_change.clone();
    let cb_one = options.on_change.clone();
    let cb_all = options.on_change.clone();
    let rev_repl_enter = options.on_change_revision.clone();
    let rev_one = options.on_change_revision.clone();
    let rev_all = options.on_change_revision.clone();
    let on_change_debounce_ms = options.on_change_debounce_ms;
    let diagnostics_debounce_ms = options.diagnostics_debounce_ms;

    let replace_input_box = NodeBlueprint::element(
        Tag::Div,
        vec!["flex items-center flex-1 min-w-[160px] rounded-[2px] border px-1".to_string()],
        vec![Attribute::property(
            "style",
            format!(
                "background-color: {}; border-color: {};",
                theme.bg, theme.panel_border
            ),
        )],
        vec![
            NodeBlueprint::element(
                Tag::Input,
                vec!["flex-1 min-w-[84px] px-1 py-0.5 text-xs font-sans bg-transparent border-0 outline-none".to_string()],
                vec![
                    Attribute::property("type", "text"),
                    Attribute::property("placeholder", "Replace"),
                    Attribute::property("value", search.replacement.clone()),
                    Attribute::property("data-find-input", "replace"),
                    Attribute::property("style", format!("color: {};", theme.fg)),
                    Attribute::event_listener(EventType::MouseDown, |e: Event| {
                        e.stop_propagation();
                    }),
                    Attribute::event_listener(EventType::Input, move |e: Event| {
                        e.stop_propagation();
                        h_repl_in.with_editor_mut(|editor| {
                            editor.set_replace_text(e.value.clone());
                        });
                    }),
                    Attribute::event_listener(EventType::KeyDown, move |e: Event| {
                        match e.key.as_str() {
                            "Escape" | "Esc" | "\u{1b}" => {
                                e.prevent_default();
                                e.stop_propagation();
                                h_repl_key.with_editor_mut(CodeEditor::close_find);
                            }
                            "Enter" => {
                                e.prevent_default();
                                e.stop_propagation();
                                let (replaced, before_rev) =
                                    h_repl_key.with_editor_mut(|editor| {
                                        let before_rev = editor.edit_revision();
                                        (editor.replace_current(), before_rev)
                                    });
                                if replaced {
                                    h_repl_key.notify_edit_change(
                                        before_rev,
                                        cb_repl_enter.as_ref(),
                                        rev_repl_enter.as_ref(),
                                        on_change_debounce_ms,
                                        diagnostics_debounce_ms,
                                    );
                                }
                            }
                            _ => {
                                e.stop_propagation();
                            }
                        }
                    }),
                ],
                Vec::new(),
            ),
            make_find_toggle_btn(
                theme,
                "AB",
                "Preserve Case (Alt+P)",
                search.preserve_case,
                "preserve-case",
                Box::new(move |_| {
                    h_preserve.with_editor_mut(|editor| {
                        editor.search_mut().toggle_preserve_case();
                    });
                }),
            ),
        ],
    );

    NodeBlueprint::element(
        Tag::Div,
        vec!["flex items-center gap-1 mt-1 w-full".to_string()],
        Vec::new(),
        vec![
            replace_input_box,
            make_find_toggle_btn(
                theme,
                "Replace",
                "Replace (Enter)",
                false,
                "replace",
                Box::new(move |_| {
                    let (replaced, before_rev) = h_repl_one.with_editor_mut(|editor| {
                        let before_rev = editor.edit_revision();
                        (editor.replace_current(), before_rev)
                    });
                    if replaced {
                        h_repl_one.notify_edit_change(
                            before_rev,
                            cb_one.as_ref(),
                            rev_one.as_ref(),
                            on_change_debounce_ms,
                            diagnostics_debounce_ms,
                        );
                    }
                }),
            ),
            make_find_toggle_btn(
                theme,
                "All",
                "Replace All (Ctrl+Alt+Enter)",
                false,
                "replace-all",
                Box::new(move |_| {
                    let (count, before_rev) = h_repl_all.with_editor_mut(|editor| {
                        let before_rev = editor.edit_revision();
                        (editor.replace_all(), before_rev)
                    });
                    if count > 0 {
                        h_repl_all.notify_edit_change(
                            before_rev,
                            cb_all.as_ref(),
                            rev_all.as_ref(),
                            on_change_debounce_ms,
                            diagnostics_debounce_ms,
                        );
                    }
                }),
            ),
        ],
    )
}

fn build_replace_chevron(
    handle: &CodeEditorHandle,
    show_replace: bool,
    theme: &EditorTheme,
) -> NodeBlueprint {
    let h_toggle_replace = handle.clone();
    NodeBlueprint::element(
        Tag::Button,
        vec!["w-4 h-6 self-start flex items-center justify-center text-[11px] font-sans bg-transparent border-0 rounded-[3px] cursor-pointer shrink-0 hover:bg-white/10".to_string()],
        vec![
            Attribute::property("data-find-action", "toggle-replace"),
            Attribute::property("title", "Toggle Replace"),
            Attribute::property("style", format!("color: {};", theme.gutter_active_fg)),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Click, move |e: Event| {
                e.stop_propagation();
                h_toggle_replace.with_editor_mut(|editor| {
                    editor.search_mut().show_replace = !editor.search().show_replace;
                });
            }),
        ],
        vec![NodeBlueprint::text(if show_replace { "▾" } else { "▸" })],
    )
}

pub(super) fn build_find_replace_bar(
    handle: &CodeEditorHandle,
    ed: &CodeEditor,
    theme: &EditorTheme,
    options: &CodeEditorOptions,
) -> NodeBlueprint {
    let search = ed.search();
    let mut rows = vec![build_find_row(handle, search, theme)];
    if search.show_replace {
        rows.push(build_replace_row(handle, search, theme, options));
    }

    let replace_chevron = build_replace_chevron(handle, search.show_replace, theme);
    let h_bar_esc = handle.clone();

    NodeBlueprint::element(
        Tag::Div,
        vec!["absolute top-1 right-4 z-30 w-[412px] max-w-[94%] px-1.5 py-1.5 rounded-[4px] border shadow-xl flex items-start gap-1 cursor-default font-sans".to_string()],
        vec![
            Attribute::property("data-find-replace-bar", "true"),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; border-color: {};",
                    theme.panel_bg, theme.panel_border
                ),
            ),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Input, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::KeyDown, move |e: Event| {
                if matches!(e.key.as_str(), "Escape" | "Esc" | "\u{1b}") {
                    e.prevent_default();
                    e.stop_propagation();
                    h_bar_esc.with_editor_mut(CodeEditor::close_find);
                }
            }),
        ],
        vec![
            replace_chevron,
            NodeBlueprint::element(
                Tag::Div,
                vec!["flex-1 min-w-0 flex flex-col".to_string()],
                Vec::new(),
                rows,
            ),
        ],
    )
}
