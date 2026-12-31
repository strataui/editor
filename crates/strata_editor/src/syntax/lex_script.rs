//! Incremental line lexers for Shell and Python.

use crate::language::{SyntaxToken, TokenType};

use super::highlighter::SyntaxHighlighter;
use super::language::{Language, LineLexState};
use super::lex_data::find_bytes;

impl SyntaxHighlighter {
    pub(super) fn scan_shell_line(
        line: &str,
        entry_state: &LineLexState,
    ) -> (Vec<SyntaxToken>, LineLexState) {
        if let LineLexState::ShellHeredoc { ref delimiter } = *entry_state {
            return scan_shell_heredoc_line(line, delimiter, entry_state);
        }

        let mut tokens = Vec::new();
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut i = 0;
        let mut exit_state = LineLexState::Normal;

        // Shebang
        if line.starts_with("#!") {
            return (
                vec![SyntaxToken {
                    token_type: TokenType::DocComment,
                    start_col: 0,
                    end_col: len,
                    text: line.to_string(),
                }],
                LineLexState::Normal,
            );
        }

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
            // Heredoc `<<EOF` / `<<-'EOF'`
            if b == b'<' && i + 1 < len && bytes[i + 1] == b'<' && bytes.get(i + 2) != Some(&b'<')
            {
                i = scan_shell_heredoc_open(line, bytes, i, &mut tokens, &mut exit_state);
                continue;
            }
            if b == b'$' {
                i = scan_shell_variable(line, bytes, i, &mut tokens);
                continue;
            }
            if b == b'"' || b == b'\'' {
                let q = b;
                let start = i;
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
                    token_type: TokenType::String,
                    start_col: start,
                    end_col: i,
                    text: line[start..i].to_string(),
                });
                continue;
            }
            if b == b'-'
                && i + 1 < len
                && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'-')
            {
                let start = i;
                while i < len
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b'_'))
                {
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
            if b.is_ascii_digit() {
                let start = i;
                while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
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
                i = scan_shell_word(line, bytes, i, &mut tokens);
                continue;
            }
            let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
            let tt = if matches!(b, b'|' | b'&' | b'>' | b'<' | b'=' | b'!') {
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
        (tokens, exit_state)
    }

    pub(super) fn scan_python_line(
        line: &str,
        entry_state: &LineLexState,
    ) -> (Vec<SyntaxToken>, LineLexState) {
        let mut tokens = Vec::new();
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut i = 0;

        if let LineLexState::TripleString { quote } = *entry_state {
            let delim = [quote, quote, quote];
            if let Some(rel) = find_bytes(&bytes[i..], &delim) {
                let end = i + rel + 3;
                tokens.push(SyntaxToken {
                    token_type: TokenType::String,
                    start_col: 0,
                    end_col: end,
                    text: line[0..end].to_string(),
                });
                i = end;
            } else {
                if !line.is_empty() {
                    tokens.push(SyntaxToken {
                        token_type: TokenType::String,
                        start_col: 0,
                        end_col: len,
                        text: line.to_string(),
                    });
                }
                return (tokens, LineLexState::TripleString { quote });
            }
        }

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
            // Decorators `@dataclass`
            if b == b'@' {
                let start = i;
                i += 1;
                while i < len
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.'))
                {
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
            // Prefixed strings (`f"..."`, `r"..."`, `b"..."`, `"""..."""`)
            let str_prefix_len =
                if matches!(b, b'f' | b'r' | b'b' | b'u' | b'F' | b'R' | b'B' | b'U')
                    && bytes.get(i + 1).is_some_and(|&nb| nb == b'"' || nb == b'\'')
                {
                    1
                } else if i + 2 < len
                    && matches!(b, b'f' | b'r' | b'b' | b'F' | b'R' | b'B')
                    && matches!(bytes[i + 1], b'f' | b'r' | b'b' | b'F' | b'R' | b'B')
                    && matches!(bytes[i + 2], b'"' | b'\'')
                {
                    2
                } else {
                    0
                };
            if str_prefix_len > 0 || b == b'"' || b == b'\'' {
                match scan_python_string(line, bytes, i, str_prefix_len, &mut tokens) {
                    Ok(next) => {
                        i = next;
                        continue;
                    }
                    Err(state) => return (tokens, state),
                }
            }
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
            let ch = line[i..].chars().next().unwrap();
            if ch.is_alphabetic() || ch == '_' {
                i = scan_python_word(line, bytes, i, &mut tokens);
                continue;
            }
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

fn scan_shell_heredoc_line(
    line: &str,
    delimiter: &str,
    entry_state: &LineLexState,
) -> (Vec<SyntaxToken>, LineLexState) {
    if line.trim() == delimiter {
        return (
            vec![SyntaxToken {
                token_type: TokenType::Keyword,
                start_col: 0,
                end_col: line.len(),
                text: line.to_string(),
            }],
            LineLexState::Normal,
        );
    }
    let toks = if line.is_empty() {
        Vec::new()
    } else {
        vec![SyntaxToken {
            token_type: TokenType::String,
            start_col: 0,
            end_col: line.len(),
            text: line.to_string(),
        }]
    };
    (toks, entry_state.clone())
}

fn scan_shell_heredoc_open(
    line: &str,
    bytes: &[u8],
    start: usize,
    tokens: &mut Vec<SyntaxToken>,
    exit_state: &mut LineLexState,
) -> usize {
    let len = bytes.len();
    let mut i = start + 2;
    if i < len && bytes[i] == b'-' {
        i += 1;
    }
    while i < len && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let delim_start = i;
    while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b';' {
        i += 1;
    }
    let raw_delim = line[delim_start..i].trim_matches(|c| c == '\'' || c == '"');
    tokens.push(SyntaxToken {
        token_type: TokenType::Operator,
        start_col: start,
        end_col: i,
        text: line[start..i].to_string(),
    });
    if !raw_delim.is_empty() {
        *exit_state = LineLexState::ShellHeredoc {
            delimiter: raw_delim.to_string(),
        };
    }
    i
}

fn scan_shell_variable(
    line: &str,
    bytes: &[u8],
    start: usize,
    tokens: &mut Vec<SyntaxToken>,
) -> usize {
    let len = bytes.len();
    let mut i = start + 1;
    if i < len && bytes[i] == b'{' {
        i += 1;
        while i < len && bytes[i] != b'}' {
            i += 1;
        }
        if i < len {
            i += 1;
        }
    } else {
        while i < len
            && (bytes[i].is_ascii_alphanumeric()
                || matches!(bytes[i], b'_' | b'?' | b'#' | b'@' | b'*' | b'$'))
        {
            i += 1;
        }
    }
    tokens.push(SyntaxToken {
        token_type: TokenType::Variable,
        start_col: start,
        end_col: i,
        text: line[start..i].to_string(),
    });
    i
}

fn scan_shell_word(
    line: &str,
    bytes: &[u8],
    start: usize,
    tokens: &mut Vec<SyntaxToken>,
) -> usize {
    let len = bytes.len();
    let mut i = start;
    while i < len && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-')) {
        i += 1;
    }
    let word = &line[start..i];
    let tt = if matches!(
        word,
        "if" | "then"
            | "else"
            | "elif"
            | "fi"
            | "for"
            | "while"
            | "until"
            | "do"
            | "done"
            | "case"
            | "esac"
            | "in"
            | "return"
            | "break"
            | "continue"
            | "exit"
    ) {
        TokenType::ControlFlow
    } else if matches!(
        word,
        "function"
            | "local"
            | "export"
            | "readonly"
            | "declare"
            | "unset"
            | "set"
            | "source"
            | "eval"
            | "exec"
    ) {
        TokenType::Keyword
    } else if matches!(
        word,
        "echo" | "printf" | "cd" | "pwd" | "test" | "grep" | "sed" | "awk" | "cargo" | "git"
    ) {
        TokenType::Function
    } else if bytes.get(i) == Some(&b'=') {
        TokenType::Variable
    } else {
        TokenType::Identifier
    };
    tokens.push(SyntaxToken {
        token_type: tt,
        start_col: start,
        end_col: i,
        text: word.to_string(),
    });
    i
}

fn scan_python_string(
    line: &str,
    bytes: &[u8],
    start: usize,
    str_prefix_len: usize,
    tokens: &mut Vec<SyntaxToken>,
) -> Result<usize, LineLexState> {
    let len = bytes.len();
    let q_pos = start + str_prefix_len;
    let q = bytes[q_pos];
    if q_pos + 2 < len && bytes[q_pos + 1] == q && bytes[q_pos + 2] == q {
        let delim = [q, q, q];
        let body_start = q_pos + 3;
        if let Some(rel) = find_bytes(&bytes[body_start..], &delim) {
            let end = body_start + rel + 3;
            tokens.push(SyntaxToken {
                token_type: TokenType::String,
                start_col: start,
                end_col: end,
                text: line[start..end].to_string(),
            });
            return Ok(end);
        } else {
            tokens.push(SyntaxToken {
                token_type: TokenType::String,
                start_col: start,
                end_col: len,
                text: line[start..len].to_string(),
            });
            return Err(LineLexState::TripleString { quote: q });
        }
    }
    let mut i = q_pos + 1;
    while i < len {
        if bytes[i] == b'\\' && i + 1 < len {
            i += 2;
        } else if bytes[i] == q {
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
    Ok(i)
}

fn scan_python_word(
    line: &str,
    bytes: &[u8],
    start: usize,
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
    let tt = if matches!(word, "True" | "False") {
        TokenType::Boolean
    } else if SyntaxHighlighter::is_control_flow_keyword(word, Language::Python) {
        TokenType::ControlFlow
    } else if SyntaxHighlighter::is_keyword(word, Language::Python) {
        TokenType::Keyword
    } else if SyntaxHighlighter::is_type(word, Language::Python) {
        TokenType::Type
    } else if bytes.get(i) == Some(&b'(') {
        TokenType::Function
    } else {
        TokenType::Identifier
    };
    tokens.push(SyntaxToken {
        token_type: tt,
        start_col: start,
        end_col: i,
        text: word.to_string(),
    });
    i
}
