//! Column coordinate conversions between UTF-8 bytes, Unicode scalar chars, and UTF-16 code units.

/// Converts a 0-indexed Unicode scalar (`char`) column on `line` into a UTF-16 code unit offset.
pub fn char_col_to_utf16(line: &str, char_col: usize) -> u32 {
    let mut utf16 = 0u32;
    for ch in line.chars().take(char_col) {
        utf16 = utf16.saturating_add(ch.len_utf16() as u32);
    }
    utf16
}

/// Converts a UTF-16 code unit offset on `line` into a 0-indexed Unicode scalar (`char`) column.
pub fn utf16_to_char_col(line: &str, utf16_col: u32) -> usize {
    let mut acc = 0u32;
    let mut chars = 0usize;
    for ch in line.chars() {
        let step = ch.len_utf16() as u32;
        if acc.saturating_add(step) > utf16_col {
            break;
        }
        acc = acc.saturating_add(step);
        chars += 1;
    }
    chars
}

/// Converts a UTF-8 byte column on `line` into a UTF-16 code unit offset.
pub fn byte_col_to_utf16(line: &str, byte_col: usize) -> u32 {
    let mut end = byte_col.min(line.len());
    while end > 0 && !line.is_char_boundary(end) {
        end -= 1;
    }
    let mut utf16 = 0u32;
    for ch in line[..end].chars() {
        utf16 = utf16.saturating_add(ch.len_utf16() as u32);
    }
    utf16
}

/// Converts a UTF-16 code unit offset on `line` into a UTF-8 byte column.
pub fn utf16_to_byte_col(line: &str, utf16_col: u32) -> usize {
    let mut acc = 0u32;
    let mut byte_idx = 0usize;
    for ch in line.chars() {
        let step = ch.len_utf16() as u32;
        if acc.saturating_add(step) > utf16_col {
            break;
        }
        acc = acc.saturating_add(step);
        byte_idx += ch.len_utf8();
    }
    byte_idx
}

/// Converts a UTF-8 byte column on `line` into a 0-indexed Unicode scalar (`char`) column.
pub fn byte_col_to_char_col(line: &str, byte_col: usize) -> usize {
    let mut end = byte_col.min(line.len());
    while end > 0 && !line.is_char_boundary(end) {
        end -= 1;
    }
    line[..end].chars().count()
}

/// Converts a 0-indexed Unicode scalar (`char`) column on `line` into a UTF-8 byte column.
pub fn char_col_to_byte_col(line: &str, char_col: usize) -> usize {
    line.char_indices()
        .nth(char_col)
        .map_or(line.len(), |(idx, _)| idx)
}
