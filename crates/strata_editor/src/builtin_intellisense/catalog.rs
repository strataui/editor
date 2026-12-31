//! Static keyword and stdlib builtin catalogs for C/C++, Rust, and TypeScript/JavaScript.

use crate::language::CompletionItemKind;

pub(super) struct BuiltinEntry {
    pub(super) name: &'static str,
    pub(super) kind: CompletionItemKind,
    pub(super) signature: &'static str,
    pub(super) params: &'static [&'static str],
    pub(super) doc: &'static str,
}

pub(super) const CPP_KEYWORDS: &[&str] = &[
    "auto", "bool", "break", "case", "catch", "char", "class", "const", "constexpr", "continue",
    "default", "delete", "do", "double", "else", "enum", "explicit", "extern", "false", "float",
    "for", "if", "inline", "int", "int32_t", "int64_t", "long", "namespace", "new", "noexcept",
    "nullptr", "operator", "override", "private", "protected", "public", "return", "short",
    "signed", "size_t", "sizeof", "static", "struct", "switch", "template", "this", "throw",
    "true", "try", "typedef", "typename", "uint16_t", "uint32_t", "uint64_t", "uint8_t", "union",
    "unsigned", "using", "virtual", "void", "volatile", "while",
];

pub(super) const CPP_BUILTINS: &[BuiltinEntry] = &[
    BuiltinEntry {
        name: "vector",
        kind: CompletionItemKind::Class,
        signature: "template <class T> class std::vector",
        params: &[],
        doc: "Contiguous growable sequence container (`<vector>`).",
    },
    BuiltinEntry {
        name: "string",
        kind: CompletionItemKind::Class,
        signature: "class std::string",
        params: &[],
        doc: "Owned mutable character sequence (`<string>`).",
    },
    BuiltinEntry {
        name: "clamp",
        kind: CompletionItemKind::Function,
        signature: "constexpr const T& std::clamp(const T& v, const T& lo, const T& hi)",
        params: &["const T& v", "const T& lo", "const T& hi"],
        doc: "Clamps `v` into `[lo, hi]` (`<algorithm>`).",
    },
    BuiltinEntry {
        name: "sqrt",
        kind: CompletionItemKind::Function,
        signature: "double std::sqrt(double arg)",
        params: &["double arg"],
        doc: "Computes the square root of `arg` (`<cmath>`).",
    },
    BuiltinEntry {
        name: "printf",
        kind: CompletionItemKind::Function,
        signature: "int printf(const char* format, ...)",
        params: &["const char* format", "..."],
        doc: "Writes formatted output to `stdout` (`<stdio.h>`).",
    },
    BuiltinEntry {
        name: "snprintf",
        kind: CompletionItemKind::Function,
        signature: "int snprintf(char* buf, size_t size, const char* format, ...)",
        params: &["char* buf", "size_t size", "const char* format", "..."],
        doc: "Writes bounded formatted output into `buf` (`<stdio.h>`).",
    },
    BuiltinEntry {
        name: "memcpy",
        kind: CompletionItemKind::Function,
        signature: "void* memcpy(void* dest, const void* src, size_t n)",
        params: &["void* dest", "const void* src", "size_t n"],
        doc: "Copies `n` bytes from `src` to non-overlapping `dest` (`<string.h>`).",
    },
];

pub(super) const RUST_KEYWORDS: &[&str] = &[
    "Self", "as", "async", "await", "bool", "break", "char", "const", "continue", "crate", "dyn",
    "else", "enum", "extern", "f32", "f64", "false", "fn", "for", "i16", "i32", "i64", "i8", "if",
    "impl", "in", "isize", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
    "self", "static", "str", "struct", "super", "trait", "true", "type", "u16", "u32", "u64", "u8",
    "unsafe", "use", "usize", "where", "while",
];

pub(super) const RUST_BUILTINS: &[BuiltinEntry] = &[
    BuiltinEntry {
        name: "Vec",
        kind: CompletionItemKind::Struct,
        signature: "pub struct Vec<T>",
        params: &[],
        doc: "A contiguous growable array type (`std::vec::Vec`).",
    },
    BuiltinEntry {
        name: "String",
        kind: CompletionItemKind::Struct,
        signature: "pub struct String",
        params: &[],
        doc: "A UTF-8–encoded, growable string (`std::string::String`).",
    },
    BuiltinEntry {
        name: "Option",
        kind: CompletionItemKind::Enum,
        signature: "pub enum Option<T> { None, Some(T) }",
        params: &[],
        doc: "Represents an optional value.",
    },
    BuiltinEntry {
        name: "Result",
        kind: CompletionItemKind::Enum,
        signature: "pub enum Result<T, E> { Ok(T), Err(E) }",
        params: &[],
        doc: "Error-handling return type (`Ok` or `Err`).",
    },
    BuiltinEntry {
        name: "Arc",
        kind: CompletionItemKind::Struct,
        signature: "pub struct Arc<T: ?Sized>",
        params: &[],
        doc: "Thread-safe reference-counting pointer (`std::sync::Arc`).",
    },
    BuiltinEntry {
        name: "HashMap",
        kind: CompletionItemKind::Struct,
        signature: "pub struct HashMap<K, V>",
        params: &[],
        doc: "Hash map implemented with quadratic probing and SIMD lookup.",
    },
    BuiltinEntry {
        name: "println!",
        kind: CompletionItemKind::Function,
        signature: "macro_rules! println!($fmt:expr, ...)",
        params: &["fmt", "...args"],
        doc: "Prints formatted text to standard output with a trailing newline.",
    },
];

pub(super) const TS_KEYWORDS: &[&str] = &[
    "any", "as", "async", "await", "boolean", "break", "case", "catch", "class", "const",
    "continue", "default", "else", "enum", "export", "extends", "false", "finally", "for", "from",
    "function", "if", "implements", "import", "in", "instanceof", "interface", "keyof", "let",
    "namespace", "never", "new", "null", "number", "private", "protected", "public", "readonly",
    "return", "static", "string", "super", "switch", "this", "throw", "true", "try", "type",
    "typeof", "undefined", "unknown", "var", "void", "while",
];

pub(super) const TS_BUILTINS: &[BuiltinEntry] = &[
    BuiltinEntry {
        name: "Promise",
        kind: CompletionItemKind::Class,
        signature: "interface Promise<T>",
        params: &[],
        doc: "Represents the eventual completion or failure of an asynchronous operation.",
    },
    BuiltinEntry {
        name: "Array",
        kind: CompletionItemKind::Class,
        signature: "interface Array<T>",
        params: &[],
        doc: "Indexed mutable list type.",
    },
    BuiltinEntry {
        name: "Map",
        kind: CompletionItemKind::Class,
        signature: "interface Map<K, V>",
        params: &[],
        doc: "Key-value collection preserving insertion order.",
    },
    BuiltinEntry {
        name: "Set",
        kind: CompletionItemKind::Class,
        signature: "interface Set<T>",
        params: &[],
        doc: "Collection of unique values.",
    },
    BuiltinEntry {
        name: "Record",
        kind: CompletionItemKind::TypeParameter,
        signature: "type Record<K extends keyof any, T>",
        params: &[],
        doc: "Constructs an object type whose property keys are `K` and values are `T`.",
    },
    BuiltinEntry {
        name: "console",
        kind: CompletionItemKind::Module,
        signature: "declare var console: Console",
        params: &[],
        doc: "Standard runtime debugging console.",
    },
    BuiltinEntry {
        name: "JSON",
        kind: CompletionItemKind::Module,
        signature: "declare var JSON: JSON",
        params: &[],
        doc: "Intrinsic object providing `JSON.parse` and `JSON.stringify`.",
    },
    BuiltinEntry {
        name: "Math",
        kind: CompletionItemKind::Module,
        signature: "declare var Math: Math",
        params: &[],
        doc: "Intrinsic mathematical constants and functions.",
    },
];
