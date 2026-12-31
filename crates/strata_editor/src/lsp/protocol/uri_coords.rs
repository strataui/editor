//! File URI conversion, LSP snippet stripping, and coordinate/delta encoders.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::buffer::{
    byte_col_to_char_col, byte_col_to_utf16, char_col_to_byte_col, char_col_to_utf16, LineBuffer,
};
use crate::cursor::Position;
use crate::language::TextEditDelta;

use super::types::PositionEncoding;

/// Converts a filesystem path into a standards-compliant `file://` URI.
pub fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::with_capacity(raw.len() + 16);
    encoded.push_str("file://");
    if !raw.starts_with('/') {
        encoded.push('/');
    }
    for byte in raw.bytes() {
        let is_unreserved = byte.is_ascii_alphanumeric()
            || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~' | b':');
        if is_unreserved {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{:02X}", byte));
        }
    }
    encoded
}

/// Converts a `file://` URI back into a [`PathBuf`], percent-decoding UTF-8 sequences.
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path_part = if let Some(after_host) = rest.strip_prefix("localhost") {
        after_host
    } else {
        rest
    };
    let bytes = percent_decode(path_part);
    let mut s = String::from_utf8(bytes).ok()?;
    // Handle Windows drive URIs like `/C:/foo/bar`
    if s.len() >= 3
        && s.as_bytes()[0] == b'/'
        && s.as_bytes()[1].is_ascii_alphabetic()
        && s.as_bytes()[2] == b':'
    {
        s.remove(0);
    }
    Some(PathBuf::from(s))
}

fn percent_decode(input: &str) -> Vec<u8> {
    let raw = input.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            if let (Some(hi), Some(lo)) = (hex_val(raw[i + 1]), hex_val(raw[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

#[inline]
fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Strips LSP snippet syntax (`$0`, `$1`, `${1:default}`, `${1|a,b|}`) into plain text.
pub fn strip_lsp_snippet(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            if matches!(next, b'$' | b'}' | b'\\') {
                out.push(next as char);
                i += 2;
                continue;
            }
        }
        if bytes[i] == b'$' && i + 1 < bytes.len() {
            if bytes[i + 1].is_ascii_digit() {
                i += 2;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'{' {
                let mut depth = 1usize;
                let mut j = i + 2;
                let mut colon_pos = None;
                let mut pipe_pos = None;
                while j < bytes.len() && depth > 0 {
                    if bytes[j] == b'\\' && j + 1 < bytes.len() {
                        j += 2;
                        continue;
                    }
                    if bytes[j] == b'{' {
                        depth += 1;
                    } else if bytes[j] == b'}' {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    } else if depth == 1 && colon_pos.is_none() && pipe_pos.is_none() {
                        if bytes[j] == b':' {
                            colon_pos = Some(j);
                        } else if bytes[j] == b'|' {
                            pipe_pos = Some(j);
                        }
                    }
                    j += 1;
                }
                if depth == 0 {
                    if let Some(cpos) = colon_pos {
                        let inner = &input[cpos + 1..j];
                        out.push_str(&strip_lsp_snippet(inner));
                    } else if let Some(ppos) = pipe_pos {
                        let inner = &input[ppos + 1..j];
                        let first = inner
                            .trim_end_matches('|')
                            .split(',')
                            .next()
                            .unwrap_or("");
                        out.push_str(first);
                    }
                    i = j + 1;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Converts a 0-indexed character [`Position`] into an LSP `{ line, character }` JSON object.
pub fn position_to_lsp(buf: &LineBuffer, pos: Position, encoding: PositionEncoding) -> Value {
    let character = match encoding {
        PositionEncoding::Utf16 => buf.char_col_to_utf16(pos.line, pos.col) as usize,
        PositionEncoding::Utf8 => buf.char_col_to_byte_col(pos.line, pos.col),
    };
    json!({
        "line": pos.line,
        "character": character,
    })
}

/// Converts an LSP `{ line, character }` JSON object into a 0-indexed character [`Position`].
pub fn lsp_to_position(
    buf: Option<&LineBuffer>,
    val: &Value,
    encoding: PositionEncoding,
) -> Option<Position> {
    let line = val.get("line")?.as_u64()? as usize;
    let raw_col = val.get("character")?.as_u64()? as u32;
    let col = match (buf, encoding) {
        (Some(b), PositionEncoding::Utf16) => b.utf16_to_char_col(line, raw_col),
        (Some(b), PositionEncoding::Utf8) => b.byte_col_to_char_col(line, raw_col as usize),
        (None, _) => raw_col as usize,
    };
    Some(Position::new(line, col))
}

/// Converts an LSP `Range` JSON object into `(start, end)` character [`Position`]s.
pub fn lsp_to_range(
    buf: Option<&LineBuffer>,
    val: &Value,
    encoding: PositionEncoding,
) -> Option<(Position, Position)> {
    let start = lsp_to_position(buf, val.get("start")?, encoding)?;
    let end = lsp_to_position(buf, val.get("end")?, encoding)?;
    Some((start, end))
}

/// Converts a [`TextEditDelta`] (whose `TextPoint` columns are UTF-8 byte offsets) into an
/// LSP incremental `TextDocumentContentChangeEvent` JSON value.
///
/// `before_buf` MUST reflect the document state immediately prior to applying `delta`.
pub fn text_edit_delta_to_lsp(
    before_buf: &LineBuffer,
    delta: &TextEditDelta,
    encoding: PositionEncoding,
) -> Value {
    let start_line = delta.start_position.row;
    let end_line = delta.old_end_position.row;
    let start_char = match encoding {
        PositionEncoding::Utf16 => before_buf
            .line(start_line)
            .map_or(0, |l| byte_col_to_utf16(l, delta.start_position.column))
            as usize,
        PositionEncoding::Utf8 => delta.start_position.column,
    };
    let end_char = match encoding {
        PositionEncoding::Utf16 => before_buf
            .line(end_line)
            .map_or(0, |l| byte_col_to_utf16(l, delta.old_end_position.column))
            as usize,
        PositionEncoding::Utf8 => delta.old_end_position.column,
    };
    json!({
        "range": {
            "start": { "line": start_line, "character": start_char },
            "end": { "line": end_line, "character": end_char },
        },
        "text": delta.inserted_text,
    })
}

/// Applies a [`TextEditDelta`] directly to a shadow [`LineBuffer`] to keep it in exact sync.
pub fn apply_delta_to_buffer(buf: &mut LineBuffer, delta: &TextEditDelta) {
    let start_line = delta
        .start_position
        .row
        .min(buf.line_count().saturating_sub(1));
    let end_line = delta
        .old_end_position
        .row
        .min(buf.line_count().saturating_sub(1));
    let start_col = buf
        .line(start_line)
        .map_or(0, |l| byte_col_to_char_col(l, delta.start_position.column));
    let end_col = buf
        .line(end_line)
        .map_or(0, |l| byte_col_to_char_col(l, delta.old_end_position.column));
    if (start_line, start_col) < (end_line, end_col) {
        buf.delete_range(start_line, start_col, end_line, end_col);
    }
    if !delta.inserted_text.is_empty() {
        buf.insert_str(start_line, start_col, &delta.inserted_text);
    }
}

/// Helper re-export for UTF-16 column conversion in tests & adapters.
#[allow(dead_code)]
pub fn char_col_for_lsp_line(line: &str, col: usize, encoding: PositionEncoding) -> usize {
    match encoding {
        PositionEncoding::Utf16 => char_col_to_utf16(line, col) as usize,
        PositionEncoding::Utf8 => char_col_to_byte_col(line, col),
    }
}
