//! Incremental line lexers for XML/SDF/HTML and Markdown.

use crate::language::{SyntaxToken, TokenType};

use super::highlighter::SyntaxHighlighter;
use super::language::{Language, LineLexState};
use super::lex_data::{find_bytes, is_numeric_literal};

impl SyntaxHighlighter {
    pub(super) fn scan_xml_line(
        line: &str,
        entry_state: &LineLexState,
    ) -> (Vec<SyntaxToken>, LineLexState) {
        let mut tokens = Vec::new();
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut i = match scan_xml_entry_state(line, bytes, entry_state, &mut tokens) {
            Ok(pos) => pos,
            Err(state) => return (tokens, state),
        };

        while i < len {
            let b = bytes[i];
            if b.is_ascii_whitespace() {
                i += 1;
                continue;
            }
            if bytes[i..].starts_with(b"<!--") {
                let start = i;
                if let Some(rel) = find_bytes(&bytes[i + 4..], b"-->") {
                    i = i + 4 + rel + 3;
                    tokens.push(SyntaxToken {
                        token_type: TokenType::Comment,
                        start_col: start,
                        end_col: i,
                        text: line[start..i].to_string(),
                    });
                    continue;
                } else {
                    tokens.push(SyntaxToken {
                        token_type: TokenType::Comment,
                        start_col: start,
                        end_col: len,
                        text: line[start..len].to_string(),
                    });
                    return (tokens, LineLexState::XmlComment);
                }
            }
            if bytes[i..].starts_with(b"<![CDATA[") {
                let start = i;
                if let Some(rel) = find_bytes(&bytes[i + 9..], b"]]>") {
                    i = i + 9 + rel + 3;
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
                    return (tokens, LineLexState::XmlCdata);
                }
            }
            if b == b'<' {
                i = scan_xml_tag(line, bytes, i, &mut tokens);
                continue;
            }
            // Text / numeric payload between XML/SDF tags (e.g. `<pose>0 0 1.2 0 0 0</pose>`)
            let start = i;
            while i < len && bytes[i] != b'<' && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let word = &line[start..i];
            let tt = if is_numeric_literal(word) {
                TokenType::Number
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
        }
        (tokens, LineLexState::Normal)
    }

    pub(super) fn scan_markdown_line(
        line: &str,
        entry_state: &LineLexState,
    ) -> (Vec<SyntaxToken>, LineLexState) {
        let indent = line.bytes().take_while(|&b| b == b' ').count();
        let trimmed = &line[indent..];

        if let LineLexState::MarkdownFence {
            fence_char,
            fence_len,
            embedded,
        } = *entry_state
        {
            let run = trimmed.bytes().take_while(|&b| b == fence_char).count();
            if run >= fence_len as usize && trimmed[run..].trim().is_empty() {
                return (
                    vec![SyntaxToken {
                        token_type: TokenType::Punctuation,
                        start_col: indent,
                        end_col: line.len(),
                        text: trimmed.to_string(),
                    }],
                    LineLexState::Normal,
                );
            }
            let (toks, _) = Self::scan_line_with_state(line, embedded, &LineLexState::Normal);
            return (
                toks,
                LineLexState::MarkdownFence {
                    fence_char,
                    fence_len,
                    embedded,
                },
            );
        }

        // Opening fenced code block ```lang or ~~~lang
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fc = trimmed.as_bytes()[0];
            let fl = trimmed.bytes().take_while(|&b| b == fc).count().min(255) as u8;
            let info = trimmed[fl as usize..].trim();
            let embedded = if info.is_empty() {
                Language::PlainText
            } else {
                Language::from_extension(info.split_whitespace().next().unwrap_or(""))
            };
            let mut toks = vec![SyntaxToken {
                token_type: TokenType::Punctuation,
                start_col: indent,
                end_col: indent + fl as usize,
                text: line[indent..indent + fl as usize].to_string(),
            }];
            if !info.is_empty() {
                let info_start = indent + fl as usize;
                toks.push(SyntaxToken {
                    token_type: TokenType::Type,
                    start_col: info_start,
                    end_col: line.len(),
                    text: line[info_start..].to_string(),
                });
            }
            return (
                toks,
                LineLexState::MarkdownFence {
                    fence_char: fc,
                    fence_len: fl,
                    embedded,
                },
            );
        }

        // ATX Headings `# ...`
        if trimmed.starts_with('#') {
            let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
            if (1..=6).contains(&hashes)
                && trimmed.as_bytes().get(hashes).is_none_or(|b| *b == b' ')
            {
                return (
                    vec![SyntaxToken {
                        token_type: TokenType::Heading,
                        start_col: indent,
                        end_col: line.len(),
                        text: trimmed.to_string(),
                    }],
                    LineLexState::Normal,
                );
            }
        }

        // Blockquote `> ...`
        if trimmed.starts_with('>') {
            return (
                vec![SyntaxToken {
                    token_type: TokenType::Comment,
                    start_col: indent,
                    end_col: line.len(),
                    text: trimmed.to_string(),
                }],
                LineLexState::Normal,
            );
        }

        let mut tokens = Vec::new();
        scan_markdown_inline(line, indent, &mut tokens);
        (tokens, LineLexState::Normal)
    }
}

fn scan_xml_entry_state(
    line: &str,
    bytes: &[u8],
    entry_state: &LineLexState,
    tokens: &mut Vec<SyntaxToken>,
) -> Result<usize, LineLexState> {
    let len = bytes.len();
    match entry_state {
        LineLexState::XmlComment => {
            if let Some(rel) = find_bytes(bytes, b"-->") {
                let end = rel + 3;
                tokens.push(SyntaxToken {
                    token_type: TokenType::Comment,
                    start_col: 0,
                    end_col: end,
                    text: line[0..end].to_string(),
                });
                Ok(end)
            } else {
                if !line.is_empty() {
                    tokens.push(SyntaxToken {
                        token_type: TokenType::Comment,
                        start_col: 0,
                        end_col: len,
                        text: line.to_string(),
                    });
                }
                Err(LineLexState::XmlComment)
            }
        }
        LineLexState::XmlCdata => {
            if let Some(rel) = find_bytes(bytes, b"]]>") {
                let end = rel + 3;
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
                Err(LineLexState::XmlCdata)
            }
        }
        _ => Ok(0),
    }
}

fn scan_xml_tag(line: &str, bytes: &[u8], mut i: usize, tokens: &mut Vec<SyntaxToken>) -> usize {
    let len = bytes.len();
    let p_start = i;
    i += 1;
    if i < len && (bytes[i] == b'/' || bytes[i] == b'?' || bytes[i] == b'!') {
        i += 1;
    }
    tokens.push(SyntaxToken {
        token_type: TokenType::Punctuation,
        start_col: p_start,
        end_col: i,
        text: line[p_start..i].to_string(),
    });
    // Tag name
    let tag_start = i;
    while i < len
        && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b':' | b'.'))
    {
        i += 1;
    }
    if i > tag_start {
        tokens.push(SyntaxToken {
            token_type: TokenType::Tag,
            start_col: tag_start,
            end_col: i,
            text: line[tag_start..i].to_string(),
        });
    }
    scan_xml_tag_attributes(line, bytes, i, tokens)
}

fn scan_xml_tag_attributes(
    line: &str,
    bytes: &[u8],
    mut i: usize,
    tokens: &mut Vec<SyntaxToken>,
) -> usize {
    let len = bytes.len();
    // Attributes until `>`
    while i < len {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i] == b'>' {
            tokens.push(SyntaxToken {
                token_type: TokenType::Punctuation,
                start_col: i,
                end_col: i + 1,
                text: ">".to_string(),
            });
            i += 1;
            break;
        }
        if (bytes[i] == b'/' || bytes[i] == b'?') && i + 1 < len && bytes[i + 1] == b'>' {
            tokens.push(SyntaxToken {
                token_type: TokenType::Punctuation,
                start_col: i,
                end_col: i + 2,
                text: line[i..i + 2].to_string(),
            });
            i += 2;
            break;
        }
        if bytes[i] == b'=' {
            tokens.push(SyntaxToken {
                token_type: TokenType::Operator,
                start_col: i,
                end_col: i + 1,
                text: "=".to_string(),
            });
            i += 1;
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            let s_start = i;
            i += 1;
            while i < len && bytes[i] != q {
                i += 1;
            }
            if i < len {
                i += 1;
            }
            tokens.push(SyntaxToken {
                token_type: TokenType::String,
                start_col: s_start,
                end_col: i,
                text: line[s_start..i].to_string(),
            });
            continue;
        }
        let a_start = i;
        while i < len
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'=' | b'>' | b'/' | b'?')
        {
            i += 1;
        }
        if i > a_start {
            tokens.push(SyntaxToken {
                token_type: TokenType::Attribute,
                start_col: a_start,
                end_col: i,
                text: line[a_start..i].to_string(),
            });
        } else {
            i += 1;
        }
    }
    i
}

fn scan_markdown_inline(line: &str, mut i: usize, tokens: &mut Vec<SyntaxToken>) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    while i < len {
        if bytes[i] == b'`' {
            let start = i;
            i += 1;
            while i < len && bytes[i] != b'`' {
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
            continue;
        }
        if bytes[i] == b'[' {
            if let Some(close_br) = line[i..].find("](") {
                let link_start = i;
                let after_mid = i + close_br + 2;
                if let Some(close_par) = line[after_mid..].find(')') {
                    let end = after_mid + close_par + 1;
                    tokens.push(SyntaxToken {
                        token_type: TokenType::Link,
                        start_col: link_start,
                        end_col: end,
                        text: line[link_start..end].to_string(),
                    });
                    i = end;
                    continue;
                }
            }
        }
        if bytes[i..].starts_with(b"**") {
            if let Some(close) = line[i + 2..].find("**") {
                let end = i + 2 + close + 2;
                tokens.push(SyntaxToken {
                    token_type: TokenType::Keyword,
                    start_col: i,
                    end_col: end,
                    text: line[i..end].to_string(),
                });
                i = end;
                continue;
            }
        }
        i += line[i..].chars().next().map_or(1, char::len_utf8);
    }
}
