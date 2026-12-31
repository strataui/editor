//! Tree-Sitter parser initialization and AST token, fold, and diagnostic extraction.

use tree_sitter::{Node, Parser};

use crate::cursor::Position;
use crate::language::{FoldRange, SyntaxDiagnostic, SyntaxToken, TokenType};

use super::language::Language;

pub(super) fn create_parser_for_lang(lang: Language) -> Option<Parser> {
    let mut parser = Parser::new();
    match lang {
        Language::Rust => {
            parser
                .set_language(&tree_sitter_rust::LANGUAGE.into())
                .ok()?;
            Some(parser)
        }
        Language::JavaScript => {
            parser
                .set_language(&tree_sitter_javascript::LANGUAGE.into())
                .ok()?;
            Some(parser)
        }
        Language::Cpp => {
            parser
                .set_language(&tree_sitter_cpp::LANGUAGE.into())
                .ok()?;
            Some(parser)
        }
        Language::Python => {
            parser
                .set_language(&tree_sitter_python::LANGUAGE.into())
                .ok()?;
            Some(parser)
        }
        _ => None,
    }
}

fn classify_tree_sitter_kind(kind: &str, parent_kind: &str, text: &str) -> TokenType {
    match kind {
        "line_comment" | "block_comment" | "comment" => {
            if text.starts_with("///") || text.starts_with("//!") || text.starts_with("/**") {
                TokenType::DocComment
            } else {
                TokenType::Comment
            }
        }

        "string_literal"
        | "raw_string_literal"
        | "char_literal"
        | "string"
        | "template_string"
        | "string_content"
        | "string_fragment"
        | "string_start"
        | "string_end"
        | "system_lib_string" => TokenType::String,

        "escape_sequence" => TokenType::StringEscape,

        "integer_literal" | "float_literal" | "number_literal" | "number" | "integer" | "float" => {
            TokenType::Number
        }

        "true" | "false" | "boolean_literal" | "True" | "False" => TokenType::Boolean,

        "primitive_type"
        | "type_identifier"
        | "predefined_type"
        | "sized_type_specifier"
        | "auto" => TokenType::Type,

        "lifetime" | "label" | "namespace_identifier" => TokenType::Namespace,

        "attribute_item" | "inner_attribute_item" | "meta_item" | "decorator" => {
            TokenType::Attribute
        }

        "#include"
        | "#define"
        | "#ifdef"
        | "#ifndef"
        | "#endif"
        | "#if"
        | "#else"
        | "#elif"
        | "#pragma"
        | "preproc_directive" => TokenType::Macro,

        "identifier"
            if parent_kind == "macro_invocation"
                || parent_kind == "macro_definition"
                || parent_kind == "preproc_def"
                || parent_kind == "preproc_function_def" =>
        {
            TokenType::Macro
        }

        "identifier"
            if parent_kind == "decorator"
                || (parent_kind == "attribute" && text.starts_with('@')) =>
        {
            TokenType::Attribute
        }

        "identifier"
            if parent_kind == "call_expression"
                || parent_kind == "call"
                || parent_kind == "function_item"
                || parent_kind == "function_declaration"
                || parent_kind == "function_declarator"
                || parent_kind == "function_definition"
                || parent_kind == "method_definition" =>
        {
            TokenType::Function
        }

        "identifier" if parent_kind == "class_definition" => TokenType::Type,

        "identifier"
            if parent_kind == "parameter"
                || parent_kind == "formal_parameters"
                || parent_kind == "parameters"
                || parent_kind == "parameter_declaration"
                || parent_kind == "typed_parameter"
                || parent_kind == "default_parameter" =>
        {
            TokenType::Parameter
        }

        "if" | "else" | "elif" | "match" | "return" | "for" | "in" | "while" | "loop" | "do"
        | "break" | "continue" | "try" | "catch" | "except" | "finally" | "switch" | "case"
        | "throw" | "raise" | "yield" | "await" | "with" | "pass" | "goto" | "co_await"
        | "import" | "export" | "from" | "co_return" | "co_yield" => TokenType::ControlFlow,

        "fn" | "let" | "mut" | "pub" | "struct" | "enum" | "union" | "impl" | "trait" | "async"
        | "use" | "using" | "mod" | "crate" | "const" | "static" | "type" | "typedef"
        | "typename" | "template" | "namespace" | "where" | "as" | "ref" | "move" | "unsafe"
        | "dyn" | "super" | "self" | "Self" | "function" | "var" | "default" | "class"
        | "interface" | "extends" | "new" | "delete" | "this" | "typeof" | "instanceof"
        | "debugger" | "null" | "nullptr" | "undefined" | "None" | "def" | "lambda" | "assert"
        | "del" | "global" | "nonlocal" | "and" | "or" | "not" | "is" | "virtual" | "override"
        | "final" | "constexpr" | "consteval" | "constinit" | "noexcept" | "explicit"
        | "friend" | "inline" | "extern" | "volatile" | "mutable" | "public" | "private"
        | "protected" | "operator" | "sizeof" | "decltype" | "alignof" | "static_cast"
        | "dynamic_cast" | "reinterpret_cast" | "const_cast" | "concept" | "requires"
        | "storage_class_specifier" | "type_qualifier" => TokenType::Keyword,

        "+" | "-" | "*" | "/" | "%" | "=" | "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||"
        | "!" | "&" | "|" | "^" | "<<" | ">>" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|="
        | "^=" | "=>" | "->" | "?" | ".." | "..=" | "**" | "//" | ":=" | "~" => TokenType::Operator,

        "(" | ")" | "[" | "]" | "{" | "}" | ";" | ":" | "::" | "," | "." => TokenType::Punctuation,

        "tag_name" | "jsx_opening_element" | "jsx_closing_element" => TokenType::Tag,
        "property_identifier" | "field_identifier" | "shorthand_property_identifier" => {
            TokenType::Property
        }

        "identifier" if parent_kind == "attribute" => TokenType::Property,

        _ => TokenType::Identifier,
    }
}

fn snap_char_boundary(s: &str, mut byte_idx: usize) -> usize {
    byte_idx = byte_idx.min(s.len());
    while byte_idx > 0 && !s.is_char_boundary(byte_idx) {
        byte_idx -= 1;
    }
    byte_idx
}

pub(super) fn collect_leaf_tokens(
    node: Node,
    line_idx: usize,
    out: &mut Vec<SyntaxToken>,
    line_text: &str,
) {
    let mut cursor = node.walk();
    collect_leaf_tokens_cursor(&mut cursor, line_idx, out, line_text);
}

fn collect_leaf_tokens_cursor(
    cursor: &mut tree_sitter::TreeCursor,
    line_idx: usize,
    out: &mut Vec<SyntaxToken>,
    line_text: &str,
) {
    let node = cursor.node();
    if node.start_position().row > line_idx || node.end_position().row < line_idx {
        return;
    }

    // Keep string / comment literals cohesive rather than splitting quotes from content if no escapes.
    let kind = node.kind();
    let is_atomic = matches!(
        kind,
        "line_comment" | "block_comment" | "comment" | "raw_string_literal" | "char_literal"
    );

    if node.child_count() == 0 || is_atomic {
        let start_pt = node.start_position();
        let end_pt = node.end_position();

        let raw_start = if start_pt.row == line_idx {
            start_pt.column
        } else {
            0
        };
        let raw_end = if end_pt.row == line_idx {
            end_pt.column
        } else {
            line_text.len()
        };

        let start_col = snap_char_boundary(line_text, raw_start);
        let end_col = snap_char_boundary(line_text, raw_end);

        if start_col < end_col && start_col < line_text.len() {
            let text = &line_text[start_col..end_col];
            if !text.trim().is_empty() {
                let parent_kind = node.parent().map(|p| p.kind()).unwrap_or("");
                let token_type = classify_tree_sitter_kind(kind, parent_kind, text);
                out.push(SyntaxToken {
                    token_type,
                    start_col,
                    end_col,
                    text: text.to_string(),
                });
            }
        }
        return;
    }

    // Jump straight to the first child overlapping `line_idx` in O(log N), then walk only
    // siblings that touch `line_idx` (stopping as soon as a sibling starts after `line_idx`).
    if cursor
        .goto_first_child_for_point(tree_sitter::Point::new(line_idx, 0))
        .is_some()
    {
        loop {
            if cursor.node().start_position().row > line_idx {
                break;
            }
            collect_leaf_tokens_cursor(cursor, line_idx, out, line_text);
            if !cursor.goto_next_sibling() {
                break;
            }
        }
        cursor.goto_parent();
    }
}

pub(super) fn collect_ast_fold_ranges(node: Node, out: &mut Vec<FoldRange>) {
    let mut cursor = node.walk();
    let mut by_start: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    collect_ast_fold_ranges_cursor(&mut cursor, out, &mut by_start);
}

fn collect_ast_fold_ranges_cursor(
    cursor: &mut tree_sitter::TreeCursor,
    out: &mut Vec<FoldRange>,
    by_start: &mut std::collections::HashMap<usize, usize>,
) {
    let node = cursor.node();
    let start_row = node.start_position().row;
    let end_row = node.end_position().row;

    if end_row <= start_row {
        return;
    }

    let is_foldable = matches!(
        node.kind(),
        "block"
            | "declaration_list"
            | "match_block"
            | "statement_block"
            | "field_declaration_list"
            | "enum_variant_list"
            | "enumerator_list"
            | "object"
            | "array"
            | "function_item"
            | "impl_item"
            | "struct_item"
            | "enum_item"
            | "trait_item"
            | "mod_item"
            | "function_declaration"
            | "class_declaration"
            | "class_body"
            | "switch_body"
            | "block_comment"
            // C / C++
            | "compound_statement"
            | "namespace_definition"
            | "class_specifier"
            | "struct_specifier"
            | "function_definition"
            | "preproc_if"
            | "preproc_ifdef"
            | "initializer_list"
            // Python
            | "class_definition"
            | "if_statement"
            | "for_statement"
            | "while_statement"
            | "try_statement"
            | "with_statement"
            | "match_statement"
            | "dictionary"
            | "list"
            | "tuple"
            | "parenthesized_expression"
    );

    if is_foldable {
        if let Some(&idx) = by_start.get(&start_row) {
            if end_row > out[idx].end_line {
                out[idx].end_line = end_row;
            }
        } else {
            let idx = out.len();
            by_start.insert(start_row, idx);
            out.push(FoldRange {
                start_line: start_row,
                end_line: end_row,
                collapsed: false,
            });
        }
    }

    if cursor.goto_first_child() {
        loop {
            collect_ast_fold_ranges_cursor(cursor, out, by_start);
            if !cursor.goto_next_sibling() {
                break;
            }
        }
        cursor.goto_parent();
    }
}

pub(super) fn collect_tree_sitter_errors(node: Node, out: &mut Vec<SyntaxDiagnostic>) {
    let mut cursor = node.walk();
    collect_tree_sitter_errors_cursor(&mut cursor, out);
}

fn collect_tree_sitter_errors_cursor(
    cursor: &mut tree_sitter::TreeCursor,
    out: &mut Vec<SyntaxDiagnostic>,
) {
    let node = cursor.node();
    if node.is_error() || node.is_missing() {
        let s = node.start_position();
        let e = node.end_position();
        let msg = if node.is_missing() {
            format!("Missing expected syntax token `{}`", node.kind())
        } else {
            "Syntax error".to_string()
        };
        out.push(SyntaxDiagnostic {
            start: Position::new(s.row, s.column),
            end: Position::new(e.row, e.column.max(s.column + 1)),
            message: msg,
            is_warning: false,
        });
        return;
    }
    if !node.has_error() {
        return;
    }
    if cursor.goto_first_child() {
        loop {
            collect_tree_sitter_errors_cursor(cursor, out);
            if !cursor.goto_next_sibling() {
                break;
            }
        }
        cursor.goto_parent();
    }
}
