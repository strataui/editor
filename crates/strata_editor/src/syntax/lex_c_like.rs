//! Incremental line lexer for C-like languages (Rust, C/C++, JavaScript, TypeScript).

use crate::language::{SyntaxToken, TokenType};

use super::highlighter::SyntaxHighlighter;
use super::language::{Language, LineLexState};

impl SyntaxHighlighter {
    pub(super) fn scan_c_like_line(
        line: &str,
        lang: Language,
        entry_state: &LineLexState,
    ) -> (Vec<SyntaxToken>, LineLexState) {
        let mut tokens = Vec::new();
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut i = match scan_c_like_entry_state(line, bytes, lang, entry_state, &mut tokens) {
            Ok(pos) => pos,
            Err(state) => return (tokens, state),
        };

        // C/C++ preprocessor directive lines (`#include`, `#define`, `#ifdef`, `#endif`)
        if lang == Language::Cpp && i == 0 {
            i = scan_cpp_preprocessor(line, bytes, &mut tokens);
        }

        while i < len {
            let b = bytes[i];
            if b.is_ascii_whitespace() {
                i += 1;
                continue;
            }
            // Line comments
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                let is_doc = bytes.get(i + 2).is_some_and(|&c| c == b'/' || c == b'!');
                tokens.push(SyntaxToken {
                    token_type: if is_doc {
                        TokenType::DocComment
                    } else {
                        TokenType::Comment
                    },
                    start_col: i,
                    end_col: len,
                    text: line[i..len].to_string(),
                });
                break;
            }
            // Block comments `/* ... */`
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                match scan_c_block_comment(line, bytes, i, lang, &mut tokens) {
                    Ok(next) => {
                        i = next;
                        continue;
                    }
                    Err(state) => return (tokens, state),
                }
            }
            // Rust raw strings `r#"..."#`
            if lang == Language::Rust && b == b'r' {
                if let Some(res) = scan_rust_raw_string(line, bytes, i, &mut tokens) {
                    match res {
                        Ok(next) => {
                            i = next;
                            continue;
                        }
                        Err(state) => return (tokens, state),
                    }
                }
            }
            // Rust attributes `#[...]` / `#![...]`
            if lang == Language::Rust
                && b == b'#'
                && (bytes.get(i + 1) == Some(&b'[')
                    || (bytes.get(i + 1) == Some(&b'!') && bytes.get(i + 2) == Some(&b'[')))
            {
                let start = i;
                while i < len && bytes[i] != b']' {
                    i += 1;
                }
                if i < len {
                    i += 1;
                }
                tokens.push(SyntaxToken {
                    token_type: TokenType::Attribute,
                    start_col: start,
                    end_col: i,
                    text: line[start..i].to_string(),
                });
                continue;
            }
            // Strings (`"..."`, `'...'`, `` `...` ``)
            if b == b'"' || b == b'`' || (b == b'\'' && lang != Language::Rust) {
                let quote = b;
                let start = i;
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' && i + 1 < len {
                        i += 2;
                    } else if bytes[i] == quote {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                tokens.push(SyntaxToken {
                    token_type: TokenType::String,
                    start_col: start,
                    end_col: i,
                    text: line[start..i].to_string(),
                });
                continue;
            }
            // Rust char literal vs lifetime `'a`
            if b == b'\'' && lang == Language::Rust {
                i = scan_rust_char_or_lifetime(line, bytes, i, &mut tokens);
                continue;
            }
            // Numeric literals (hex, binary, float, suffixes)
            if b.is_ascii_digit() {
                let start = i;
                while i < len
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'_'))
                {
                    i += 1;
                }
                tokens.push(SyntaxToken {
                    token_type: TokenType::Number,
                    start_col: start,
                    end_col: i,
                    text: line[start..i].to_string(),
                });
                continue;
            }
            // Identifiers, keywords, macros, types, functions
            let ch = line[i..].chars().next().unwrap();
            if ch.is_alphabetic() || ch == '_' {
                i = scan_c_like_word(line, bytes, i, lang, &mut tokens);
                continue;
            }
            // Operators and punctuation
            let ch_len = ch.len_utf8();
            let tt = if matches!(
                b,
                b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'<' | b'>' | b'!' | b'&' | b'|' | b'^'
            ) {
                TokenType::Operator
            } else {
                TokenType::Punctuation
            };
            tokens.push(SyntaxToken {
                token_type: tt,
                start_col: i,
                end_col: i + ch_len,
                text: line[i..i + ch_len].to_string(),
            });
            i += ch_len;
        }

        (tokens, LineLexState::Normal)
    }
}

fn scan_c_like_entry_state(
    line: &str,
    bytes: &[u8],
    lang: Language,
    entry_state: &LineLexState,
    tokens: &mut Vec<SyntaxToken>,
) -> Result<usize, LineLexState> {
    let len = bytes.len();
    match *entry_state {
        LineLexState::BlockComment { mut depth, doc } => {
            let mut i = 0;
            while i + 1 < len {
                if lang == Language::Rust && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth = depth.saturating_sub(1);
                    i += 2;
                    if depth == 0 {
                        tokens.push(SyntaxToken {
                            token_type: if doc {
                                TokenType::DocComment
                            } else {
                                TokenType::Comment
                            },
                            start_col: 0,
                            end_col: i,
                            text: line[0..i].to_string(),
                        });
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            if depth > 0 {
                if !line.is_empty() {
                    tokens.push(SyntaxToken {
                        token_type: if doc {
                            TokenType::DocComment
                        } else {
                            TokenType::Comment
                        },
                        start_col: 0,
                        end_col: len,
                        text: line.to_string(),
                    });
                }
                Err(LineLexState::BlockComment { depth, doc })
            } else {
                Ok(i)
            }
        }
        LineLexState::RustRawString { hashes } => {
            if let Some(end) = find_rust_raw_string_end(bytes, 0, hashes) {
                tokens.push(SyntaxToken {
                    token_type: TokenType::String,
                    start_col: 0,
                    end_col: end,
                    text: line[0..end].to_string(),
                });
                Ok(end)
            } else {
                if !line.is_empty() {
                    tokens.push(SyntaxToken {
                        token_type: TokenType::String,
                        start_col: 0,
                        end_col: len,
                        text: line.to_string(),
                    });
                }
                Err(LineLexState::RustRawString { hashes })
            }
        }
        _ => Ok(0),
    }
}

fn scan_cpp_preprocessor(line: &str, bytes: &[u8], tokens: &mut Vec<SyntaxToken>) -> usize {
    let len = bytes.len();
    let ws = line.bytes().take_while(|b| b.is_ascii_whitespace()).count();
    if bytes.get(ws) != Some(&b'#') {
        return 0;
    }
    let mut d_end = ws + 1;
    while d_end < len && bytes[d_end].is_ascii_whitespace() {
        d_end += 1;
    }
    while d_end < len && (bytes[d_end].is_ascii_alphanumeric() || bytes[d_end] == b'_') {
        d_end += 1;
    }
    tokens.push(SyntaxToken {
        token_type: TokenType::Macro,
        start_col: ws,
        end_col: d_end,
        text: line[ws..d_end].to_string(),
    });
    let mut i = d_end;
    // Highlight `<header.h>` right after `#include`
    if line[ws..d_end].contains("include") {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) == Some(&b'<') {
            let s = i;
            if let Some(rel) = line[i..].find('>') {
                i += rel + 1;
                tokens.push(SyntaxToken {
                    token_type: TokenType::String,
                    start_col: s,
                    end_col: i,
                    text: line[s..i].to_string(),
                });
            }
        }
    }
    i
}

fn scan_c_block_comment(
    line: &str,
    bytes: &[u8],
    start: usize,
    lang: Language,
    tokens: &mut Vec<SyntaxToken>,
) -> Result<usize, LineLexState> {
    let len = bytes.len();
    let doc = bytes.get(start + 2) == Some(&b'*') && bytes.get(start + 3) != Some(&b'/');
    let mut depth = 1u16;
    let mut i = start + 2;
    while i + 1 < len {
        if lang == Language::Rust && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                break;
            }
        } else {
            i += 1;
        }
    }
    if depth > 0 {
        tokens.push(SyntaxToken {
            token_type: if doc {
                TokenType::DocComment
            } else {
                TokenType::Comment
            },
            start_col: start,
            end_col: len,
            text: line[start..len].to_string(),
        });
        Err(LineLexState::BlockComment { depth, doc })
    } else {
        tokens.push(SyntaxToken {
            token_type: if doc {
                TokenType::DocComment
            } else {
                TokenType::Comment
            },
            start_col: start,
            end_col: i,
            text: line[start..i].to_string(),
        });
        Ok(i)
    }
}

fn scan_rust_raw_string(
    line: &str,
    bytes: &[u8],
    start: usize,
    tokens: &mut Vec<SyntaxToken>,
) -> Option<Result<usize, LineLexState>> {
    let len = bytes.len();
    let mut probe = start + 1;
    let mut hashes = 0u8;
    while probe < len && bytes[probe] == b'#' && hashes < 250 {
        hashes += 1;
        probe += 1;
    }
    if probe >= len || bytes[probe] != b'"' {
        return None;
    }
    if let Some(end) = find_rust_raw_string_end(bytes, probe + 1, hashes) {
        tokens.push(SyntaxToken {
            token_type: TokenType::String,
            start_col: start,
            end_col: end,
            text: line[start..end].to_string(),
        });
        Some(Ok(end))
    } else {
        tokens.push(SyntaxToken {
            token_type: TokenType::String,
            start_col: start,
            end_col: len,
            text: line[start..len].to_string(),
        });
        Some(Err(LineLexState::RustRawString { hashes }))
    }
}

fn scan_rust_char_or_lifetime(
    line: &str,
    bytes: &[u8],
    start: usize,
    tokens: &mut Vec<SyntaxToken>,
) -> usize {
    let len = bytes.len();
    let mut i = start;
    if i + 2 < len && bytes[i + 1] == b'\\' {
        i += 3;
        while i < len && bytes[i] != b'\'' {
            i += 1;
        }
        if i < len {
            i += 1;
        }
        tokens.push(SyntaxToken {
            token_type: TokenType::String,
            start_col: start,
            end_col: i,
            text: line[start..i].to_string(),
        });
        return i;
    }
    if let Some(ch) = line[i + 1..].chars().next() {
        let after = i + 1 + ch.len_utf8();
        if bytes.get(after) == Some(&b'\'') {
            i = after + 1;
            tokens.push(SyntaxToken {
                token_type: TokenType::String,
                start_col: start,
                end_col: i,
                text: line[start..i].to_string(),
            });
            return i;
        }
    }
    // Lifetime `'a`, `'static`
    i += 1;
    while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    tokens.push(SyntaxToken {
        token_type: TokenType::Namespace,
        start_col: start,
        end_col: i,
        text: line[start..i].to_string(),
    });
    i
}

fn scan_c_like_word(
    line: &str,
    bytes: &[u8],
    start: usize,
    lang: Language,
    tokens: &mut Vec<SyntaxToken>,
) -> usize {
    let len = bytes.len();
    let mut i = start;
    while i < len {
        let c = line[i..].chars().next().unwrap();
        if c.is_alphanumeric() || c == '_' {
            i += c.len_utf8();
        } else {
            break;
        }
    }
    let word = &line[start..i];
    let tt = if lang == Language::Rust && bytes.get(i) == Some(&b'!') {
        i += 1;
        TokenType::Macro
    } else if word == "true" || word == "false" {
        TokenType::Boolean
    } else if SyntaxHighlighter::is_control_flow_keyword(word, lang) {
        TokenType::ControlFlow
    } else if SyntaxHighlighter::is_keyword(word, lang) {
        TokenType::Keyword
    } else if SyntaxHighlighter::is_type(word, lang) {
        TokenType::Type
    } else if bytes.get(i) == Some(&b'(') {
        TokenType::Function
    } else if bytes.get(i) == Some(&b':') && bytes.get(i + 1) == Some(&b':') {
        TokenType::Namespace
    } else {
        TokenType::Identifier
    };
    tokens.push(SyntaxToken {
        token_type: tt,
        start_col: start,
        end_col: i,
        text: line[start..i].to_string(),
    });
    i
}

fn find_rust_raw_string_end(bytes: &[u8], mut i: usize, hashes: u8) -> Option<usize> {
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let mut h = 0u8;
            while h < hashes
                && i + 1 + (h as usize) < bytes.len()
                && bytes[i + 1 + h as usize] == b'#'
            {
                h += 1;
            }
            if h == hashes {
                return Some(i + 1 + hashes as usize);
            }
        }
        i += 1;
    }
    None
}
