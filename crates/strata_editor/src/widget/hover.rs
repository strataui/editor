//! Hover popup markdown parsing and syntax-highlighted fenced code rendering.

use strata_dom::{Attribute, NodeBlueprint, Tag};

use crate::language::HoverInfo;
#[cfg(feature = "builtin-syntax")]
use crate::syntax::Language;
use crate::theme::EditorTheme;

#[cfg(feature = "builtin-syntax")]
use super::spans::char_slice_to_str;

fn strip_hover_heading_decor(line: &str) -> &str {
    let mut s = line.trim().trim_start_matches('#').trim();
    loop {
        if let Some(inner) = s.strip_prefix("**").and_then(|v| v.strip_suffix("**")) {
            s = inner.trim();
        } else if let Some(inner) = s.strip_prefix('`').and_then(|v| v.strip_suffix('`')) {
            s = inner.trim();
        } else {
            break;
        }
    }
    s
}

fn is_markdown_hr(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 3
        && (t.chars().all(|c| c == '-')
            || t.chars().all(|c| c == '*')
            || t.chars().all(|c| c == '_'))
}

fn parse_hover_inline_spans(text: &str) -> Vec<NodeBlueprint> {
    let push_plain = |nodes: &mut Vec<NodeBlueprint>, slice: &str| {
        let trimmed = slice.trim_matches(' ');
        if !trimmed.is_empty() {
            nodes.push(NodeBlueprint::text(trimmed));
        }
    };
    let mut nodes = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let tick_pos = rest.find('`');
        let bold_pos = rest.find("**");
        let next = match (tick_pos, bold_pos) {
            (Some(a), Some(b)) => {
                if a <= b {
                    Some((a, true))
                } else {
                    Some((b, false))
                }
            }
            (Some(a), None) => Some((a, true)),
            (None, Some(b)) => Some((b, false)),
            (None, None) => None,
        };
        let Some((idx, is_code)) = next else {
            push_plain(&mut nodes, rest);
            break;
        };
        if idx > 0 {
            push_plain(&mut nodes, &rest[..idx]);
        }
        if is_code {
            let after = &rest[idx + 1..];
            if let Some(end) = after.find('`') {
                let code_txt = &after[..end];
                nodes.push(NodeBlueprint::element(
                    Tag::Span,
                    vec!["w-fit inline-flex font-mono text-[11.5px] leading-snug px-1 py-0 rounded".to_string()],
                    vec![
                        Attribute::property("data-hover-inline-code", "true"),
                        Attribute::property("style", "background-color: rgba(128,128,128,0.16);"),
                    ],
                    vec![NodeBlueprint::text(code_txt)],
                ));
                rest = &after[end + 1..];
            } else {
                nodes.push(NodeBlueprint::text("`"));
                rest = after;
            }
        } else {
            let after = &rest[idx + 2..];
            if let Some(end) = after.find("**") {
                let bold_txt = &after[..end];
                nodes.push(NodeBlueprint::element(
                    Tag::Span,
                    vec!["w-fit inline-flex font-semibold leading-snug".to_string()],
                    Vec::new(),
                    vec![NodeBlueprint::text(bold_txt)],
                ));
                rest = &after[end + 2..];
            } else {
                nodes.push(NodeBlueprint::text("**"));
                rest = after;
            }
        }
    }
    if nodes.is_empty() {
        nodes.push(NodeBlueprint::text(""));
    }
    nodes
}

pub(super) fn highlight_hover_code_line(
    line: &str,
    lang_tag: &str,
    theme: &EditorTheme,
) -> NodeBlueprint {
    #[cfg(feature = "builtin-syntax")]
    {
        let lang = Language::from_extension(lang_tag);
        if !lang_tag.is_empty() && lang != Language::PlainText {
            let tokens = crate::syntax::SyntaxHighlighter::tokenize_line_lexical(line, lang);
            if !tokens.is_empty() {
                let total_chars = line.chars().count();
                let mut kids = Vec::with_capacity(tokens.len() * 2);
                let gap_span = |text: &str| {
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-pre".to_string()],
                        Vec::new(),
                        vec![NodeBlueprint::text(text)],
                    )
                };
                let mut col = 0usize;
                for tok in tokens {
                    let s = tok.start_col.min(total_chars);
                    let e = tok.end_col.min(total_chars);
                    if s > col {
                        kids.push(gap_span(char_slice_to_str(line, col, s)));
                    }
                    if e > s {
                        kids.push(NodeBlueprint::element(
                            Tag::Span,
                            vec!["whitespace-pre".to_string()],
                            vec![Attribute::property(
                                "style",
                                format!("color: {};", theme.token_css(tok.token_type)),
                            )],
                            vec![NodeBlueprint::text(char_slice_to_str(line, s, e))],
                        ));
                    }
                    col = col.max(e);
                }
                if col < total_chars {
                    kids.push(gap_span(char_slice_to_str(line, col, total_chars)));
                }
                return NodeBlueprint::element(
                    Tag::Div,
                    vec![
                        "flex flex-row flex-wrap items-baseline whitespace-pre-wrap break-words leading-snug shrink-0"
                            .to_string(),
                    ],
                    vec![Attribute::property(
                        "style",
                        "overflow-wrap: anywhere; word-break: break-word;",
                    )],
                    kids,
                );
            }
        }
    }
    let _ = (lang_tag, theme);
    NodeBlueprint::element(
        Tag::Div,
        vec!["whitespace-pre-wrap break-words leading-snug shrink-0".to_string()],
        vec![Attribute::property(
            "style",
            "overflow-wrap: anywhere; word-break: break-word;",
        )],
        vec![NodeBlueprint::text(line)],
    )
}

fn flush_hover_paragraph(para: &mut Vec<&str>, out: &mut Vec<NodeBlueprint>) {
    if para.is_empty() {
        return;
    }
    for line in para.drain(..) {
        out.push(NodeBlueprint::element(
            Tag::Div,
            vec![
                "flex flex-row flex-wrap items-baseline gap-x-1 text-[12px] leading-snug shrink-0"
                    .to_string(),
            ],
            Vec::new(),
            parse_hover_inline_spans(line),
        ));
    }
}

fn flush_hover_code_block(
    code: &mut Vec<&str>,
    lang_tag: &mut String,
    out: &mut Vec<NodeBlueprint>,
    theme: &EditorTheme,
) {
    let code_children: Vec<NodeBlueprint> = if code.is_empty() {
        Vec::new()
    } else {
        code.drain(..)
            .map(|ln| highlight_hover_code_line(ln, lang_tag.as_str(), theme))
            .collect()
    };
    let mut attrs = vec![
        Attribute::property("data-hover-code-block", "true"),
        Attribute::property(
            "style",
            format!(
                "background-color: rgba(128,128,128,0.12); color: {}; overflow-wrap: anywhere; word-break: break-word;",
                theme.fg
            ),
        ),
    ];
    if !lang_tag.is_empty() {
        attrs.push(Attribute::property(
            "data-hover-code-lang",
            std::mem::take(lang_tag),
        ));
    }
    out.push(NodeBlueprint::element(
        Tag::Div,
        vec!["font-mono text-[11.5px] leading-snug rounded px-2 py-1 my-0.5 whitespace-pre-wrap break-words shrink-0 flex flex-col".to_string()],
        attrs,
        code_children,
    ));
}

pub(super) fn render_hover_markdown(info: &HoverInfo, theme: &EditorTheme) -> Vec<NodeBlueprint> {
    let mut kids = Vec::new();
    let title_clean = strip_hover_heading_decor(info.title.trim());
    let lines: Vec<&str> = info.markdown.lines().collect();

    // Check whether the first non-empty markdown line repeats `info.title`
    let mut skip_first_non_empty = false;
    if !title_clean.is_empty() {
        if let Some(first_non_empty) = lines.iter().copied().find(|l| !l.trim().is_empty()) {
            let cleaned = strip_hover_heading_decor(first_non_empty);
            if cleaned.eq_ignore_ascii_case(title_clean) {
                skip_first_non_empty = true;
            }
        }
    }

    let mut body_nodes = Vec::new();
    let mut in_code_block = false;
    let mut code_lang = String::new();
    let mut code_lines: Vec<&str> = Vec::new();
    let mut para_lines: Vec<&str> = Vec::new();
    let mut skipped_title_line = false;

    for raw_line in lines {
        if skip_first_non_empty && !skipped_title_line {
            if raw_line.trim().is_empty() {
                continue;
            }
            skipped_title_line = true;
            continue;
        }

        let trimmed_start = raw_line.trim_start();
        if trimmed_start.starts_with("```") {
            flush_hover_paragraph(&mut para_lines, &mut body_nodes);
            if in_code_block {
                flush_hover_code_block(&mut code_lines, &mut code_lang, &mut body_nodes, theme);
                in_code_block = false;
            } else {
                code_lang = trimmed_start
                    .trim_start_matches('`')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string();
                in_code_block = true;
            }
            continue;
        }
        if in_code_block {
            code_lines.push(raw_line);
            continue;
        }
        if raw_line.trim().is_empty() {
            flush_hover_paragraph(&mut para_lines, &mut body_nodes);
            continue;
        }
        if is_markdown_hr(raw_line) {
            flush_hover_paragraph(&mut para_lines, &mut body_nodes);
            body_nodes.push(NodeBlueprint::element(
                Tag::Div,
                vec!["border-t my-1 opacity-50 shrink-0".to_string()],
                vec![
                    Attribute::property("data-hover-hr", "true"),
                    Attribute::property("style", format!("border-color: {};", theme.panel_border)),
                ],
                Vec::new(),
            ));
            continue;
        }
        if trimmed_start.starts_with('#') {
            let hashes = trimmed_start.bytes().take_while(|&b| b == b'#').count();
            let rest = &trimmed_start[hashes..];
            if hashes <= 6 && (rest.is_empty() || rest.starts_with(char::is_whitespace)) {
                flush_hover_paragraph(&mut para_lines, &mut body_nodes);
                let heading_txt = rest.trim();
                if !heading_txt.is_empty() {
                    body_nodes.push(NodeBlueprint::element(
                        Tag::Div,
                        vec!["flex flex-row flex-wrap items-baseline gap-x-1 font-semibold text-[12px] leading-snug shrink-0".to_string()],
                        vec![
                            Attribute::property("data-hover-heading", "true"),
                            Attribute::property("style", format!("color: {};", theme.caret)),
                        ],
                        parse_hover_inline_spans(heading_txt),
                    ));
                }
                continue;
            }
        }
        para_lines.push(raw_line);
    }

    if in_code_block {
        flush_hover_code_block(&mut code_lines, &mut code_lang, &mut body_nodes, theme);
    } else {
        flush_hover_paragraph(&mut para_lines, &mut body_nodes);
    }

    if !title_clean.is_empty() {
        let title_cls = if body_nodes.is_empty() {
            "font-semibold font-mono text-[12px] leading-snug shrink-0"
        } else {
            "font-semibold font-mono text-[12px] leading-snug pb-1 mb-0.5 border-b shrink-0"
        };
        kids.push(NodeBlueprint::element(
            Tag::Div,
            vec![title_cls.to_string()],
            vec![
                Attribute::property("data-hover-title", "true"),
                Attribute::property(
                    "style",
                    format!("border-color: {}; color: {};", theme.panel_border, theme.caret),
                ),
            ],
            vec![NodeBlueprint::text(title_clean)],
        ));
    }
    kids.extend(body_nodes);
    kids
}
