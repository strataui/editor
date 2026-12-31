//! Incremental line lexers for JSON, YAML, and TOML plus shared byte/number helpers.

use crate::language::{SyntaxToken, TokenType};

use super::highlighter::SyntaxHighlighter;
use super::language::LineLexState;

impl SyntaxHighlighter {
    pub(super) fn scan_json_line(line: &str) -> Vec<SyntaxToken> {
        let mut tokens = Vec::new();
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut i = 0;

        while i < len {
            let b = bytes[i];
            if b.is_ascii_whitespace() {
                i += 1;
                continue;
            }
            // JSONC comments
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                tokens.push(SyntaxToken {
                    token_type: TokenType::Comment,
                    start_col: i,
                    end_col: len,
                    text: line[i..len].to_string(),
                });
                break;
            }
            // Strings (distinguish object property keys followed by `:`)
            if b == b'"' {
                let start = i;
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' && i + 1 < len {
                        i += 2;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                let mut look = i;
                while look < len && bytes[look].is_ascii_whitespace() {
                    look += 1;
                }
                let tt = if look < len && bytes[look] == b':' {
                    TokenType::Property
                } else {
                    TokenType::String
                };
                tokens.push(SyntaxToken {
                    token_type: tt,
                    start_col: start,
                    end_col: i,
                    text: line[start..i].to_string(),
                });
                continue;
            }
            // Numbers (including negative and scientific notation)
            if b.is_ascii_digit() || (b == b'-' && i + 1 < len && bytes[i + 1].is_ascii_digit()) {
                let start = i;
                i += 1;
                while i < len
                    && (bytes[i].is_ascii_digit()
                        || matches!(bytes[i], b'.' | b'e' | b'E' | b'+' | b'-'))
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
            // Booleans & null
            if b.is_ascii_alphabetic() {
                let start = i;
                while i < len && bytes[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                let word = &line[start..i];
                let tt = match word {
                    "true" | "false" => TokenType::Boolean,
                    "null" => TokenType::Keyword,
                    _ => TokenType::Identifier,
                };
                tokens.push(SyntaxToken {
                    token_type: tt,
                    start_col: start,
                    end_col: i,
                    text: word.to_string(),
                });
                continue;
            }
            let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
            tokens.push(SyntaxToken {
                token_type: TokenType::Punctuation,
                start_col: i,
                end_col: i + ch_len,
                text: line[i..i + ch_len].to_string(),
            });
            i += ch_len;
        }
        tokens
    }

    pub(super) fn scan_yaml_line(
        line: &str,
        entry_state: &LineLexState,
    ) -> (Vec<SyntaxToken>, LineLexState) {
        let indent = line.bytes().take_while(|&b| b == b' ').count();
        let trimmed = line.trim();

        if let LineLexState::YamlBlockScalar { base_indent } = *entry_state {
            if trimmed.is_empty() || indent > base_indent {
                let mut toks = Vec::new();
                if !trimmed.is_empty() {
                    toks.push(SyntaxToken {
                        token_type: TokenType::String,
                        start_col: indent,
                        end_col: line.len(),
                        text: line[indent..].to_string(),
                    });
                }
                return (toks, LineLexState::YamlBlockScalar { base_indent });
            }
        }

        let mut tokens = Vec::new();
        if trimmed.is_empty() {
            return (tokens, LineLexState::Normal);
        }
        if trimmed == "---" || trimmed == "..." {
            tokens.push(SyntaxToken {
                token_type: TokenType::Keyword,
                start_col: indent,
                end_col: indent + trimmed.len(),
                text: trimmed.to_string(),
            });
            return (tokens, LineLexState::Normal);
        }
        if trimmed.starts_with('#') {
            tokens.push(SyntaxToken {
                token_type: TokenType::Comment,
                start_col: indent,
                end_col: line.len(),
                text: line[indent..].to_string(),
            });
            return (tokens, LineLexState::Normal);
        }

        let mut pos = indent;
        let bytes = line.as_bytes();
        // Leading list dash `- `
        if bytes.get(pos) == Some(&b'-')
            && bytes.get(pos + 1).is_none_or(|b| b.is_ascii_whitespace())
        {
            tokens.push(SyntaxToken {
                token_type: TokenType::Punctuation,
                start_col: pos,
                end_col: pos + 1,
                text: "-".to_string(),
            });
            pos += 1;
            while pos < line.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
        }

        // Check for `key:` pair
        let mut exit_state = LineLexState::Normal;
        if let Some(colon_rel) = find_yaml_mapping_colon(&line[pos..]) {
            let colon_abs = pos + colon_rel;
            let key_str = line[pos..colon_abs].trim_end();
            if !key_str.is_empty() {
                tokens.push(SyntaxToken {
                    token_type: TokenType::Property,
                    start_col: pos,
                    end_col: pos + key_str.len(),
                    text: key_str.to_string(),
                });
            }
            tokens.push(SyntaxToken {
                token_type: TokenType::Punctuation,
                start_col: colon_abs,
                end_col: colon_abs + 1,
                text: ":".to_string(),
            });
            pos = colon_abs + 1;
        }

        scan_yaml_value_tokens(line, bytes, pos, indent, &mut tokens, &mut exit_state);
        (tokens, exit_state)
    }

    pub(super) fn scan_toml_line(
        line: &str,
        entry_state: &LineLexState,
    ) -> (Vec<SyntaxToken>, LineLexState) {
        let mut tokens = Vec::new();
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut i = 0;

        if let LineLexState::TripleString { quote } = *entry_state {
            match scan_toml_triple_entry(line, bytes, quote, &mut tokens) {
                Some(end) => i = end,
                None => return (tokens, LineLexState::TripleString { quote }),
            }
        }

        let trimmed_start = line.bytes().take_while(|b| b.is_ascii_whitespace()).count();
        if i == 0 && bytes.get(trimmed_start) == Some(&b'[') {
            // Section header `[table]` or `[[array]]`
            let mut end = len;
            if let Some(comment_pos) = line[trimmed_start..].find('#') {
                end = trimmed_start + comment_pos;
            }
            let header = line[trimmed_start..end].trim_end();
            tokens.push(SyntaxToken {
                token_type: TokenType::Heading,
                start_col: trimmed_start,
                end_col: trimmed_start + header.len(),
                text: header.to_string(),
            });
            if end < len {
                tokens.push(SyntaxToken {
                    token_type: TokenType::Comment,
                    start_col: end,
                    end_col: len,
                    text: line[end..].to_string(),
                });
            }
            return (tokens, LineLexState::Normal);
        }

        let exit_state = scan_toml_body(line, bytes, i, &mut tokens);
        (tokens, exit_state)
    }
}

fn scan_yaml_value_tokens(
    line: &str,
    bytes: &[u8],
    mut i: usize,
    indent: usize,
    tokens: &mut Vec<SyntaxToken>,
    exit_state: &mut LineLexState,
) {
    while i < line.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'#' {
            tokens.push(SyntaxToken {
                token_type: TokenType::Comment,
                start_col: i,
                end_col: line.len(),
                text: line[i..].to_string(),
            });
            break;
        }
        if b == b'|' || b == b'>' {
            let start = i;
            i += 1;
            while i < line.len() && matches!(bytes[i], b'-' | b'+' | b'0'..=b'9') {
                i += 1;
            }
            tokens.push(SyntaxToken {
                token_type: TokenType::Operator,
                start_col: start,
                end_col: i,
                text: line[start..i].to_string(),
            });
            *exit_state = LineLexState::YamlBlockScalar {
                base_indent: indent,
            };
            continue;
        }
        if b == b'&' || b == b'*' {
            let start = i;
            i += 1;
            while i < line.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            tokens.push(SyntaxToken {
                token_type: TokenType::Namespace,
                start_col: start,
                end_col: i,
                text: line[start..i].to_string(),
            });
            continue;
        }
        if b == b'!' {
            let start = i;
            while i < line.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            tokens.push(SyntaxToken {
                token_type: TokenType::Type,
                start_col: start,
                end_col: i,
                text: line[start..i].to_string(),
            });
            continue;
        }
        if b == b'"' || b == b'\'' {
            let quote = b;
            let start = i;
            i += 1;
            while i < line.len() {
                if quote == b'"' && bytes[i] == b'\\' && i + 1 < line.len() {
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
        if matches!(b, b'[' | b']' | b'{' | b'}' | b',') {
            tokens.push(SyntaxToken {
                token_type: TokenType::Punctuation,
                start_col: i,
                end_col: i + 1,
                text: line[i..i + 1].to_string(),
            });
            i += 1;
            continue;
        }
        // Scalar word / number / bool
        let start = i;
        while i < line.len()
            && !matches!(bytes[i], b',' | b']' | b'}' | b'#')
            && !bytes[i].is_ascii_whitespace()
        {
            i += 1;
        }
        let word = &line[start..i];
        let tt = match word {
            "true" | "false" | "yes" | "no" | "on" | "off" => TokenType::Boolean,
            "null" | "~" => TokenType::Keyword,
            _ if is_numeric_literal(word) => TokenType::Number,
            _ => TokenType::String,
        };
        tokens.push(SyntaxToken {
            token_type: tt,
            start_col: start,
            end_col: i,
            text: word.to_string(),
        });
    }
}

fn scan_toml_triple_entry(
    line: &str,
    bytes: &[u8],
    quote: u8,
    tokens: &mut Vec<SyntaxToken>,
) -> Option<usize> {
    let delim = [quote, quote, quote];
    if let Some(pos) = find_bytes(bytes, &delim) {
        let end = pos + 3;
        tokens.push(SyntaxToken {
            token_type: TokenType::String,
            start_col: 0,
            end_col: end,
            text: line[0..end].to_string(),
        });
        Some(end)
    } else {
        if !line.is_empty() {
            tokens.push(SyntaxToken {
                token_type: TokenType::String,
                start_col: 0,
                end_col: bytes.len(),
                text: line.to_string(),
            });
        }
        None
    }
}

fn scan_toml_body(
    line: &str,
    bytes: &[u8],
    mut i: usize,
    tokens: &mut Vec<SyntaxToken>,
) -> LineLexState {
    let len = bytes.len();
    let mut seen_eq = false;
    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'#' {
            tokens.push(SyntaxToken {
                token_type: TokenType::Comment,
                start_col: i,
                end_col: len,
                text: line[i..].to_string(),
            });
            break;
        }
        // Triple-quoted strings
        if (b == b'"' || b == b'\'') && i + 2 < len && bytes[i + 1] == b && bytes[i + 2] == b {
            let start = i;
            let delim = [b, b, b];
            i += 3;
            if let Some(rel) = find_bytes(&bytes[i..], &delim) {
                i += rel + 3;
                tokens.push(SyntaxToken {
                    token_type: TokenType::String,
                    start_col: start,
                    end_col: i,
                    text: line[start..i].to_string(),
                });
                continue;
            } else {
                tokens.push(SyntaxToken {
                    token_type: TokenType::String,
                    start_col: start,
                    end_col: len,
                    text: line[start..len].to_string(),
                });
                return LineLexState::TripleString { quote: b };
            }
        }
        if b == b'"' || b == b'\'' {
            let start = i;
            let q = b;
            i += 1;
            while i < len {
                if q == b'"' && bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else if bytes[i] == q {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            tokens.push(SyntaxToken {
                token_type: if !seen_eq {
                    TokenType::Property
                } else {
                    TokenType::String
                },
                start_col: start,
                end_col: i,
                text: line[start..i].to_string(),
            });
            continue;
        }
        if b == b'=' {
            seen_eq = true;
            tokens.push(SyntaxToken {
                token_type: TokenType::Operator,
                start_col: i,
                end_col: i + 1,
                text: "=".to_string(),
            });
            i += 1;
            continue;
        }
        if b.is_ascii_digit()
            || (b == b'-' && seen_eq && i + 1 < len && bytes[i + 1].is_ascii_digit())
        {
            let start = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'.' | b'_' | b'-' | b':' | b'+' | b'T' | b'Z'))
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
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-')) {
                i += 1;
            }
            let word = &line[start..i];
            let tt = if !seen_eq {
                TokenType::Property
            } else if word == "true" || word == "false" {
                TokenType::Boolean
            } else {
                TokenType::Identifier
            };
            tokens.push(SyntaxToken {
                token_type: tt,
                start_col: start,
                end_col: i,
                text: word.to_string(),
            });
            continue;
        }
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        tokens.push(SyntaxToken {
            token_type: TokenType::Punctuation,
            start_col: i,
            end_col: i + ch_len,
            text: line[i..i + ch_len].to_string(),
        });
        i += ch_len;
    }
    LineLexState::Normal
}

pub(super) fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn find_yaml_mapping_colon(slice: &str) -> Option<usize> {
    let bytes = slice.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\'' && !in_double {
            in_single = !in_single;
        } else if b == b'"' && !in_single {
            in_double = !in_double;
        } else if !in_single && !in_double {
            if b == b'#' {
                return None;
            }
            if b == b':' && bytes.get(i + 1).is_none_or(|nb| nb.is_ascii_whitespace()) {
                return Some(i);
            }
        }
    }
    None
}

pub(super) fn is_numeric_literal(word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let s = word
        .strip_prefix('-')
        .or_else(|| word.strip_prefix('+'))
        .unwrap_or(word);
    if s.is_empty() {
        return false;
    }
    let mut has_digit = false;
    for b in s.bytes() {
        if b.is_ascii_digit() {
            has_digit = true;
        } else if !matches!(
            b,
            b'.' | b'_' | b'e' | b'E' | b'+' | b'-' | b'x' | b'X' | b'a'..=b'f' | b'A'..=b'F'
        ) {
            return false;
        }
    }
    has_digit
}
