//! Language-specific structural fold range builders and XML/JSON validators.

use crate::buffer::LineBuffer;
use crate::cursor::Position;
use crate::language::{FoldRange, SyntaxDiagnostic};

use super::language::Language;
use super::lex_data::find_bytes;

pub(super) fn compute_brace_fold_ranges(
    buffer: &LineBuffer,
    include_brackets: bool,
) -> Vec<FoldRange> {
    let mut ranges = Vec::new();
    let mut brace_stack = Vec::new();
    let mut bracket_stack = Vec::new();

    for l in 0..buffer.line_count() {
        if let Some(text) = buffer.line(l) {
            let mut in_str: Option<char> = None;
            let mut prev_esc = false;
            for ch in text.chars() {
                if let Some(q) = in_str {
                    if prev_esc {
                        prev_esc = false;
                    } else if ch == '\\' {
                        prev_esc = true;
                    } else if ch == q {
                        in_str = None;
                    }
                    continue;
                }
                match ch {
                    '"' | '\'' => in_str = Some(ch),
                    '{' => brace_stack.push(l),
                    '}' => {
                        if let Some(start_l) = brace_stack.pop() {
                            if l > start_l {
                                ranges.push(FoldRange {
                                    start_line: start_l,
                                    end_line: l,
                                    collapsed: false,
                                });
                            }
                        }
                    }
                    '[' if include_brackets => bracket_stack.push(l),
                    ']' if include_brackets => {
                        if let Some(start_l) = bracket_stack.pop() {
                            if l > start_l {
                                ranges.push(FoldRange {
                                    start_line: start_l,
                                    end_line: l,
                                    collapsed: false,
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    ranges
}

pub(super) fn compute_cpp_preproc_fold_ranges(buffer: &LineBuffer) -> Vec<FoldRange> {
    let mut ranges = Vec::new();
    let mut stack = Vec::new();
    for l in 0..buffer.line_count() {
        if let Some(text) = buffer.line(l) {
            let trimmed = text.trim_start();
            if trimmed.starts_with("#if") {
                stack.push(l);
            } else if trimmed.starts_with("#endif") {
                if let Some(start_l) = stack.pop() {
                    if l > start_l {
                        ranges.push(FoldRange {
                            start_line: start_l,
                            end_line: l,
                            collapsed: false,
                        });
                    }
                }
            }
        }
    }
    ranges
}

pub(super) fn compute_indent_fold_ranges(buffer: &LineBuffer) -> Vec<FoldRange> {
    let n = buffer.line_count();
    let mut ranges = Vec::new();
    let mut non_empty: Vec<(usize, usize)> = Vec::new();

    for l in 0..n {
        if let Some(text) = buffer.line(l) {
            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent = text.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
            non_empty.push((l, indent));
        }
    }

    for idx in 0..non_empty.len() {
        let (start_line, base_indent) = non_empty[idx];
        let mut last_child = start_line;
        for &(cand_line, cand_indent) in &non_empty[idx + 1..] {
            if cand_indent > base_indent {
                last_child = cand_line;
            } else {
                break;
            }
        }
        if last_child > start_line {
            ranges.push(FoldRange {
                start_line,
                end_line: last_child,
                collapsed: false,
            });
        }
    }
    ranges
}

pub(super) fn compute_toml_fold_ranges(buffer: &LineBuffer) -> Vec<FoldRange> {
    let mut ranges = Vec::new();
    let mut headers = Vec::new();
    let n = buffer.line_count();
    for l in 0..n {
        if let Some(text) = buffer.line(l) {
            let trimmed = text.trim();
            if trimmed.starts_with('[') && trimmed.contains(']') {
                headers.push(l);
            }
        }
    }
    for (idx, &start_l) in headers.iter().enumerate() {
        let next_start = headers.get(idx + 1).copied().unwrap_or(n);
        let mut end_l = next_start.saturating_sub(1);
        while end_l > start_l && buffer.line(end_l).is_some_and(|s| s.trim().is_empty()) {
            end_l -= 1;
        }
        if end_l > start_l {
            ranges.push(FoldRange {
                start_line: start_l,
                end_line: end_l,
                collapsed: false,
            });
        }
    }
    ranges
}

pub(super) fn compute_xml_fold_ranges(buffer: &LineBuffer) -> Vec<FoldRange> {
    let mut ranges = Vec::new();
    let mut stack: Vec<(String, usize)> = Vec::new();
    for l in 0..buffer.line_count() {
        if let Some(text) = buffer.line(l) {
            let mut i = 0;
            let bytes = text.as_bytes();
            while i < bytes.len() {
                if bytes[i] == b'<' {
                    if bytes[i..].starts_with(b"<!--") {
                        if let Some(rel) = find_bytes(&bytes[i + 4..], b"-->") {
                            i += 4 + rel + 3;
                            continue;
                        } else {
                            break;
                        }
                    }
                    if bytes.get(i + 1) == Some(&b'/') {
                        let name_start = i + 2;
                        let mut name_end = name_start;
                        while name_end < bytes.len()
                            && !bytes[name_end].is_ascii_whitespace()
                            && bytes[name_end] != b'>'
                        {
                            name_end += 1;
                        }
                        let close_name = &text[name_start..name_end];
                        if let Some(pos) = stack.iter().rposition(|(n, _)| n == close_name) {
                            let (_, start_l) = stack.remove(pos);
                            if l > start_l {
                                ranges.push(FoldRange {
                                    start_line: start_l,
                                    end_line: l,
                                    collapsed: false,
                                });
                            }
                        }
                        i = name_end;
                        continue;
                    } else if bytes
                        .get(i + 1)
                        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
                    {
                        let name_start = i + 1;
                        let mut name_end = name_start;
                        while name_end < bytes.len()
                            && (bytes[name_end].is_ascii_alphanumeric()
                                || matches!(bytes[name_end], b'_' | b'-' | b':' | b'.'))
                        {
                            name_end += 1;
                        }
                        let tag_name = text[name_start..name_end].to_string();
                        if let Some(gt_rel) = text[name_end..].find('>') {
                            let gt_abs = name_end + gt_rel;
                            let self_closing = gt_abs > 0 && bytes[gt_abs - 1] == b'/';
                            if !self_closing {
                                stack.push((tag_name, l));
                            }
                            i = gt_abs + 1;
                            continue;
                        } else {
                            stack.push((tag_name, l));
                        }
                    }
                }
                i += 1;
            }
        }
    }
    ranges
}

pub(super) fn validate_xml_tags(buffer: &LineBuffer, out: &mut Vec<SyntaxDiagnostic>) {
    let mut stack: Vec<(String, usize, usize)> = Vec::new();
    let mut in_comment = false;
    for l in 0..buffer.line_count() {
        let Some(text) = buffer.line(l) else {
            continue;
        };
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if in_comment {
                if let Some(rel) = find_bytes(&bytes[i..], b"-->") {
                    i += rel + 3;
                    in_comment = false;
                } else {
                    break;
                }
                continue;
            }
            if bytes[i..].starts_with(b"<!--") {
                if let Some(rel) = find_bytes(&bytes[i + 4..], b"-->") {
                    i += 4 + rel + 3;
                } else {
                    in_comment = true;
                    break;
                }
                continue;
            }
            if bytes[i] == b'<' {
                if bytes.get(i + 1) == Some(&b'/') {
                    let ns = i + 2;
                    let mut ne = ns;
                    while ne < bytes.len()
                        && !bytes[ne].is_ascii_whitespace()
                        && bytes[ne] != b'>'
                    {
                        ne += 1;
                    }
                    let close_name = &text[ns..ne];
                    if let Some((open_name, _, _)) = stack.last() {
                        if open_name == close_name {
                            stack.pop();
                        } else {
                            out.push(SyntaxDiagnostic {
                                start: Position::new(l, i),
                                end: Position::new(l, (ne + 1).min(bytes.len())),
                                message: format!(
                                    "Mismatched closing tag `</{close_name}>`, expected `</{open_name}>`"
                                ),
                                is_warning: false,
                            });
                            if let Some(pos) = stack.iter().rposition(|(n, _, _)| n == close_name) {
                                stack.truncate(pos);
                            }
                        }
                    } else {
                        out.push(SyntaxDiagnostic {
                            start: Position::new(l, i),
                            end: Position::new(l, (ne + 1).min(bytes.len())),
                            message: format!("Unexpected closing tag `</{close_name}>`"),
                            is_warning: false,
                        });
                    }
                    i = ne;
                    continue;
                } else if bytes
                    .get(i + 1)
                    .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
                {
                    let ns = i + 1;
                    let mut ne = ns;
                    while ne < bytes.len()
                        && (bytes[ne].is_ascii_alphanumeric()
                            || matches!(bytes[ne], b'_' | b'-' | b':' | b'.'))
                    {
                        ne += 1;
                    }
                    let tag_name = text[ns..ne].to_string();
                    if let Some(gt_rel) = text[ne..].find('>') {
                        let gt_abs = ne + gt_rel;
                        if gt_abs == 0 || bytes[gt_abs - 1] != b'/' {
                            stack.push((tag_name, l, i));
                        }
                        i = gt_abs + 1;
                        continue;
                    }
                }
            }
            i += 1;
        }
    }
    for (name, line, col) in stack {
        out.push(SyntaxDiagnostic {
            start: Position::new(line, col),
            end: Position::new(line, col + name.len() + 1),
            message: format!("Unclosed XML/SDF tag `<{name}>`"),
            is_warning: false,
        });
    }
}

pub(super) fn compute_markdown_fold_ranges(buffer: &LineBuffer) -> Vec<FoldRange> {
    let n = buffer.line_count();
    let mut ranges = Vec::new();
    let mut heading_stack: Vec<(usize, usize)> = Vec::new(); // (level, line)
    let mut fence_open: Option<(u8, usize, usize)> = None; // (char, len, start_line)

    for l in 0..n {
        let Some(text) = buffer.line(l) else {
            continue;
        };
        let trimmed = text.trim_start();
        if let Some((fc, fl, start_l)) = fence_open {
            let run = trimmed.bytes().take_while(|&b| b == fc).count();
            if run >= fl && trimmed[run..].trim().is_empty() {
                if l > start_l {
                    ranges.push(FoldRange {
                        start_line: start_l,
                        end_line: l,
                        collapsed: false,
                    });
                }
                fence_open = None;
            }
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fc = trimmed.as_bytes()[0];
            let fl = trimmed.bytes().take_while(|&b| b == fc).count();
            fence_open = Some((fc, fl, l));
            continue;
        }
        if trimmed.starts_with('#') {
            let lvl = trimmed.bytes().take_while(|&b| b == b'#').count();
            if (1..=6).contains(&lvl) && trimmed.as_bytes().get(lvl).is_none_or(|&b| b == b' ') {
                while let Some(&(prev_lvl, start_l)) = heading_stack.last() {
                    if prev_lvl >= lvl {
                        heading_stack.pop();
                        let end_l = l.saturating_sub(1);
                        if end_l > start_l {
                            ranges.push(FoldRange {
                                start_line: start_l,
                                end_line: end_l,
                                collapsed: false,
                            });
                        }
                    } else {
                        break;
                    }
                }
                heading_stack.push((lvl, l));
            }
        }
    }
    for (_, start_l) in heading_stack {
        let end_l = n.saturating_sub(1);
        if end_l > start_l {
            ranges.push(FoldRange {
                start_line: start_l,
                end_line: end_l,
                collapsed: false,
            });
        }
    }
    ranges
}

pub(super) fn compute_shell_fold_ranges(buffer: &LineBuffer) -> Vec<FoldRange> {
    let mut ranges = compute_brace_fold_ranges(buffer, false);
    let mut if_stack = Vec::new();
    let mut loop_stack = Vec::new();
    let mut case_stack = Vec::new();

    for l in 0..buffer.line_count() {
        let Some(text) = buffer.line(l) else {
            continue;
        };
        let trimmed = text.trim();
        let first = trimmed.split_whitespace().next().unwrap_or("");
        match first {
            "if" => if_stack.push(l),
            "fi" => {
                if let Some(s) = if_stack.pop() {
                    if l > s {
                        ranges.push(FoldRange {
                            start_line: s,
                            end_line: l,
                            collapsed: false,
                        });
                    }
                }
            }
            "for" | "while" | "until" => loop_stack.push(l),
            "done" => {
                if let Some(s) = loop_stack.pop() {
                    if l > s {
                        ranges.push(FoldRange {
                            start_line: s,
                            end_line: l,
                            collapsed: false,
                        });
                    }
                }
            }
            "case" => case_stack.push(l),
            "esac" => {
                if let Some(s) = case_stack.pop() {
                    if l > s {
                        ranges.push(FoldRange {
                            start_line: s,
                            end_line: l,
                            collapsed: false,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    ranges
}

/// Evaluates full-buffer structural syntax diagnostics (`JSON`, `XML/SDF`, `HTML`) on an owned
/// text snapshot so background worker threads can validate large documents without blocking keystrokes.
pub fn compute_structural_diagnostics_for_text(
    lang: Language,
    text: &str,
) -> Vec<SyntaxDiagnostic> {
    let mut out = Vec::new();
    match lang {
        Language::Json => {
            if !text.trim().is_empty() {
                if let Err(err) = serde_json::from_str::<serde_json::Value>(text) {
                    let line = err.line().saturating_sub(1);
                    let col = err.column().saturating_sub(1);
                    out.push(SyntaxDiagnostic {
                        start: Position::new(line, col),
                        end: Position::new(line, col + 1),
                        message: err.to_string(),
                        is_warning: false,
                    });
                }
            }
        }
        Language::XmlSdf | Language::Html => {
            let buf = LineBuffer::from_str(text);
            validate_xml_tags(&buf, &mut out);
        }
        _ => {}
    }
    out
}
