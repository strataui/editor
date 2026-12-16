//! Built-in lightweight pure-Rust Python fallback intelligence provider.
//!
//! Provides zero-dependency Python completions (keywords, stdlib builtins, and local file
//! `def` / `async def` / `class` / variable / `import` symbols), hover documentation,
//! callable signature help (with active parameter tracking), and document outline symbols
//! even when no external Python LSP binary (`basedpyright`, `pyright`, `pylsp`) is installed.

use std::collections::HashSet;
use std::sync::Arc;

use crate::cursor::Position;
use crate::language::{
    CompletionItem, CompletionItemKind, CompletionProvider, DocumentSymbol, DocumentSymbolProvider,
    HoverInfo, HoverProvider, LanguageId, LanguageRegistry, ParameterInformation, RequestContext,
    SignatureHelp, SignatureHelpProvider, SignatureInformation, SymbolKind,
};

struct BuiltinSpec {
    name: &'static str,
    kind: CompletionItemKind,
    signature: &'static str,
    params: &'static [&'static str],
    doc: &'static str,
}

const PYTHON_KEYWORDS: &[(&str, &str)] = &[
    ("False", "Boolean false literal."),
    ("None", "The sole value of `NoneType`, representing the absence of a value."),
    ("True", "Boolean true literal."),
    ("and", "Logical short-circuit conjunction operator."),
    ("as", "Binds an alias in `import`, `with`, or `except` statements."),
    ("assert", "Raises `AssertionError` if the condition evaluates to false."),
    ("async", "Declares a coroutine function, async `for`, or async `with` block."),
    ("await", "Suspends execution of a coroutine until an awaitable completes."),
    ("break", "Exits the nearest enclosing `for` or `while` loop."),
    ("class", "Defines a new Python class."),
    ("continue", "Advances the nearest enclosing loop to its next iteration."),
    ("def", "Defines a function or method."),
    ("del", "Deletes a variable binding, attribute, or subscript target."),
    ("elif", "Conditional branch following `if` or another `elif`."),
    ("else", "Fallback branch for `if`, `for`, `while`, or `try`."),
    ("except", "Catches and handles an exception raised inside a `try` block."),
    ("finally", "Executes cleanup code unconditionally after `try`/`except`."),
    ("for", "Iterates over items produced by an iterable."),
    ("from", "Imports specific attributes from a module or delegates `yield from`."),
    ("global", "Declares that an identifier refers to a module-global binding."),
    ("if", "Conditionally executes a block of statements."),
    ("import", "Imports a module into the current namespace."),
    ("in", "Membership test operator or `for` iteration target separator."),
    ("is", "Object identity comparison operator."),
    ("lambda", "Creates an anonymous single-expression function."),
    ("nonlocal", "Binds an identifier to a variable in an enclosing non-global scope."),
    ("not", "Logical negation operator."),
    ("or", "Logical short-circuit disjunction operator."),
    ("pass", "No-op placeholder statement."),
    ("raise", "Raises an exception instance or re-raises the active exception."),
    ("return", "Exits a function and optionally returns a value."),
    ("try", "Begins an exception-handling block."),
    ("while", "Repeats a block while a condition remains true."),
    ("with", "Enters a context manager and guarantees cleanup on exit."),
    ("yield", "Produces a value from a generator function."),
];

const PYTHON_BUILTINS: &[BuiltinSpec] = &[
    BuiltinSpec {
        name: "print",
        kind: CompletionItemKind::Function,
        signature: "print(*values, sep=' ', end='\\n', file=None, flush=False) -> None",
        params: &["*values", "sep=' '", "end='\\n'", "file=None", "flush=False"],
        doc: "Prints values to a stream, or to `sys.stdout` by default.",
    },
    BuiltinSpec {
        name: "len",
        kind: CompletionItemKind::Function,
        signature: "len(obj) -> int",
        params: &["obj"],
        doc: "Return the number of items in a container.",
    },
    BuiltinSpec {
        name: "range",
        kind: CompletionItemKind::Class,
        signature: "range(start, stop, step=1) -> range",
        params: &["start", "stop", "step=1"],
        doc: "Return an immutable sequence of integers from `start` (inclusive) to `stop` (exclusive).",
    },
    BuiltinSpec {
        name: "enumerate",
        kind: CompletionItemKind::Class,
        signature: "enumerate(iterable, start=0) -> enumerate",
        params: &["iterable", "start=0"],
        doc: "Return an enumerate object yielding `(index, element)` pairs.",
    },
    BuiltinSpec {
        name: "zip",
        kind: CompletionItemKind::Class,
        signature: "zip(*iterables, strict=False) -> zip",
        params: &["*iterables", "strict=False"],
        doc: "Iterate over several iterables in parallel, producing tuples of items.",
    },
    BuiltinSpec {
        name: "map",
        kind: CompletionItemKind::Class,
        signature: "map(func, *iterables) -> map",
        params: &["func", "*iterables"],
        doc: "Return an iterator that applies `func` to every item of `iterables`.",
    },
    BuiltinSpec {
        name: "filter",
        kind: CompletionItemKind::Class,
        signature: "filter(function, iterable) -> filter",
        params: &["function", "iterable"],
        doc: "Construct an iterator from elements of `iterable` for which `function` returns true.",
    },
    BuiltinSpec {
        name: "sorted",
        kind: CompletionItemKind::Function,
        signature: "sorted(iterable, *, key=None, reverse=False) -> list",
        params: &["iterable", "key=None", "reverse=False"],
        doc: "Return a new sorted list from the items in `iterable`.",
    },
    BuiltinSpec {
        name: "reversed",
        kind: CompletionItemKind::Class,
        signature: "reversed(seq) -> reversed",
        params: &["seq"],
        doc: "Return a reverse iterator over the values of a sequence.",
    },
    BuiltinSpec {
        name: "min",
        kind: CompletionItemKind::Function,
        signature: "min(iterable, *, key=None, default=...)",
        params: &["iterable", "key=None", "default=..."],
        doc: "Return the smallest item in an iterable or among two or more arguments.",
    },
    BuiltinSpec {
        name: "max",
        kind: CompletionItemKind::Function,
        signature: "max(iterable, *, key=None, default=...)",
        params: &["iterable", "key=None", "default=..."],
        doc: "Return the largest item in an iterable or among two or more arguments.",
    },
    BuiltinSpec {
        name: "sum",
        kind: CompletionItemKind::Function,
        signature: "sum(iterable, /, start=0)",
        params: &["iterable", "start=0"],
        doc: "Sum `start` and the items of an iterable from left to right.",
    },
    BuiltinSpec {
        name: "abs",
        kind: CompletionItemKind::Function,
        signature: "abs(x)",
        params: &["x"],
        doc: "Return the absolute value of a number.",
    },
    BuiltinSpec {
        name: "round",
        kind: CompletionItemKind::Function,
        signature: "round(number, ndigits=None)",
        params: &["number", "ndigits=None"],
        doc: "Round a number to a given precision in decimal digits.",
    },
    BuiltinSpec {
        name: "pow",
        kind: CompletionItemKind::Function,
        signature: "pow(base, exp, mod=None)",
        params: &["base", "exp", "mod=None"],
        doc: "Return `base` to the power `exp`; if `mod` is present, return `base ** exp % mod`.",
    },
    BuiltinSpec {
        name: "divmod",
        kind: CompletionItemKind::Function,
        signature: "divmod(a, b) -> tuple",
        params: &["a", "b"],
        doc: "Return the pair `(a // b, a % b)`.",
    },
    BuiltinSpec {
        name: "any",
        kind: CompletionItemKind::Function,
        signature: "any(iterable) -> bool",
        params: &["iterable"],
        doc: "Return `True` if any element of `iterable` is true.",
    },
    BuiltinSpec {
        name: "all",
        kind: CompletionItemKind::Function,
        signature: "all(iterable) -> bool",
        params: &["iterable"],
        doc: "Return `True` if all elements of `iterable` are true (or if empty).",
    },
    BuiltinSpec {
        name: "isinstance",
        kind: CompletionItemKind::Function,
        signature: "isinstance(obj, class_or_tuple) -> bool",
        params: &["obj", "class_or_tuple"],
        doc: "Return whether `obj` is an instance of `class_or_tuple`.",
    },
    BuiltinSpec {
        name: "issubclass",
        kind: CompletionItemKind::Function,
        signature: "issubclass(cls, class_or_tuple) -> bool",
        params: &["cls", "class_or_tuple"],
        doc: "Return whether `cls` is a subclass of `class_or_tuple`.",
    },
    BuiltinSpec {
        name: "hasattr",
        kind: CompletionItemKind::Function,
        signature: "hasattr(obj, name) -> bool",
        params: &["obj", "name"],
        doc: "Return whether `obj` has an attribute with the given `name`.",
    },
    BuiltinSpec {
        name: "getattr",
        kind: CompletionItemKind::Function,
        signature: "getattr(obj, name, default=...)",
        params: &["obj", "name", "default=..."],
        doc: "Get a named attribute from an object; returns `default` if provided and missing.",
    },
    BuiltinSpec {
        name: "setattr",
        kind: CompletionItemKind::Function,
        signature: "setattr(obj, name, value) -> None",
        params: &["obj", "name", "value"],
        doc: "Set the named attribute on `obj` to `value`.",
    },
    BuiltinSpec {
        name: "delattr",
        kind: CompletionItemKind::Function,
        signature: "delattr(obj, name) -> None",
        params: &["obj", "name"],
        doc: "Delete the named attribute from `obj`.",
    },
    BuiltinSpec {
        name: "open",
        kind: CompletionItemKind::Function,
        signature: "open(file, mode='r', buffering=-1, encoding=None)",
        params: &["file", "mode='r'", "buffering=-1", "encoding=None"],
        doc: "Open `file` and return a corresponding file object.",
    },
    BuiltinSpec {
        name: "input",
        kind: CompletionItemKind::Function,
        signature: "input(prompt='') -> str",
        params: &["prompt=''"],
        doc: "Read a string from standard input after writing an optional prompt.",
    },
    BuiltinSpec {
        name: "iter",
        kind: CompletionItemKind::Function,
        signature: "iter(iterable) -> Iterator",
        params: &["iterable"],
        doc: "Return an iterator object for `iterable`.",
    },
    BuiltinSpec {
        name: "next",
        kind: CompletionItemKind::Function,
        signature: "next(iterator, default=...)",
        params: &["iterator", "default=..."],
        doc: "Retrieve the next item from `iterator`, or return `default` when exhausted.",
    },
    BuiltinSpec {
        name: "callable",
        kind: CompletionItemKind::Function,
        signature: "callable(obj) -> bool",
        params: &["obj"],
        doc: "Return whether `obj` appears callable.",
    },
    BuiltinSpec {
        name: "repr",
        kind: CompletionItemKind::Function,
        signature: "repr(obj) -> str",
        params: &["obj"],
        doc: "Return the canonical string representation of `obj`.",
    },
    BuiltinSpec {
        name: "id",
        kind: CompletionItemKind::Function,
        signature: "id(obj) -> int",
        params: &["obj"],
        doc: "Return the unique identity integer of an object.",
    },
    BuiltinSpec {
        name: "hash",
        kind: CompletionItemKind::Function,
        signature: "hash(obj) -> int",
        params: &["obj"],
        doc: "Return the hash value of `obj`.",
    },
    BuiltinSpec {
        name: "format",
        kind: CompletionItemKind::Function,
        signature: "format(value, format_spec='') -> str",
        params: &["value", "format_spec=''"],
        doc: "Convert `value` to a formatted representation controlled by `format_spec`.",
    },
    BuiltinSpec {
        name: "chr",
        kind: CompletionItemKind::Function,
        signature: "chr(i) -> str",
        params: &["i"],
        doc: "Return a Unicode string of one character with ordinal `i`.",
    },
    BuiltinSpec {
        name: "ord",
        kind: CompletionItemKind::Function,
        signature: "ord(c) -> int",
        params: &["c"],
        doc: "Return the Unicode code point for a one-character string `c`.",
    },
    BuiltinSpec {
        name: "hex",
        kind: CompletionItemKind::Function,
        signature: "hex(x) -> str",
        params: &["x"],
        doc: "Convert an integer to a lowercase hexadecimal string prefixed with `0x`.",
    },
    BuiltinSpec {
        name: "bin",
        kind: CompletionItemKind::Function,
        signature: "bin(x) -> str",
        params: &["x"],
        doc: "Convert an integer to a binary string prefixed with `0b`.",
    },
    BuiltinSpec {
        name: "oct",
        kind: CompletionItemKind::Function,
        signature: "oct(x) -> str",
        params: &["x"],
        doc: "Convert an integer to an octal string prefixed with `0o`.",
    },
    BuiltinSpec {
        name: "dir",
        kind: CompletionItemKind::Function,
        signature: "dir(object=...) -> list[str]",
        params: &["object=..."],
        doc: "Return a sorted list of attribute names in the local scope or on `object`.",
    },
    BuiltinSpec {
        name: "vars",
        kind: CompletionItemKind::Function,
        signature: "vars(object=...) -> dict[str, Any]",
        params: &["object=..."],
        doc: "Return the `__dict__` attribute of a module, class, instance, or local scope.",
    },
    BuiltinSpec {
        name: "globals",
        kind: CompletionItemKind::Function,
        signature: "globals() -> dict[str, Any]",
        params: &[],
        doc: "Return the dictionary implementing the current module namespace.",
    },
    BuiltinSpec {
        name: "locals",
        kind: CompletionItemKind::Function,
        signature: "locals() -> dict[str, Any]",
        params: &[],
        doc: "Return a dictionary representing the current local symbol table.",
    },
    // Builtin types & OOP classes
    BuiltinSpec {
        name: "str",
        kind: CompletionItemKind::Class,
        signature: "str(object='') -> str",
        params: &["object=''"],
        doc: "Immutable Unicode text sequence type.",
    },
    BuiltinSpec {
        name: "int",
        kind: CompletionItemKind::Class,
        signature: "int(x=0, base=10) -> int",
        params: &["x=0", "base=10"],
        doc: "Arbitrary-precision integer type.",
    },
    BuiltinSpec {
        name: "float",
        kind: CompletionItemKind::Class,
        signature: "float(x=0.0) -> float",
        params: &["x=0.0"],
        doc: "Double-precision IEEE 754 floating-point number.",
    },
    BuiltinSpec {
        name: "bool",
        kind: CompletionItemKind::Class,
        signature: "bool(x=False) -> bool",
        params: &["x=False"],
        doc: "Boolean truth value (`True` or `False`).",
    },
    BuiltinSpec {
        name: "bytes",
        kind: CompletionItemKind::Class,
        signature: "bytes(source=b'', encoding=...) -> bytes",
        params: &["source=b''", "encoding=..."],
        doc: "Immutable sequence of single bytes.",
    },
    BuiltinSpec {
        name: "list",
        kind: CompletionItemKind::Class,
        signature: "list(iterable=()) -> list",
        params: &["iterable=()"],
        doc: "Built-in mutable sequence.",
    },
    BuiltinSpec {
        name: "dict",
        kind: CompletionItemKind::Class,
        signature: "dict(mapping_or_iterable=(), **kwargs) -> dict",
        params: &["mapping_or_iterable=()", "**kwargs"],
        doc: "Built-in insertion-ordered key-value mapping.",
    },
    BuiltinSpec {
        name: "set",
        kind: CompletionItemKind::Class,
        signature: "set(iterable=()) -> set",
        params: &["iterable=()"],
        doc: "Built-in mutable unordered collection of unique hashable elements.",
    },
    BuiltinSpec {
        name: "tuple",
        kind: CompletionItemKind::Class,
        signature: "tuple(iterable=()) -> tuple",
        params: &["iterable=()"],
        doc: "Built-in immutable sequence.",
    },
    BuiltinSpec {
        name: "frozenset",
        kind: CompletionItemKind::Class,
        signature: "frozenset(iterable=()) -> frozenset",
        params: &["iterable=()"],
        doc: "Built-in immutable set.",
    },
    BuiltinSpec {
        name: "object",
        kind: CompletionItemKind::Class,
        signature: "object()",
        params: &[],
        doc: "Base class of all Python classes.",
    },
    BuiltinSpec {
        name: "type",
        kind: CompletionItemKind::Class,
        signature: "type(object) / type(name, bases, dict)",
        params: &["object"],
        doc: "Return the type of `object`, or dynamically construct a new class.",
    },
    BuiltinSpec {
        name: "super",
        kind: CompletionItemKind::Class,
        signature: "super(type=..., obj_or_type=...)",
        params: &["type=...", "obj_or_type=..."],
        doc: "Return a proxy object that delegates method calls to a parent or sibling class.",
    },
    BuiltinSpec {
        name: "property",
        kind: CompletionItemKind::Class,
        signature: "property(fget=None, fset=None, fdel=None, doc=None)",
        params: &["fget=None", "fset=None", "fdel=None", "doc=None"],
        doc: "Decorator/descriptor for managed class attributes.",
    },
    BuiltinSpec {
        name: "staticmethod",
        kind: CompletionItemKind::Class,
        signature: "staticmethod(function)",
        params: &["function"],
        doc: "Transform a method into a static method.",
    },
    BuiltinSpec {
        name: "classmethod",
        kind: CompletionItemKind::Class,
        signature: "classmethod(function)",
        params: &["function"],
        doc: "Transform a method into a class method receiving `cls` as its first argument.",
    },
    // Common built-in exceptions
    BuiltinSpec {
        name: "Exception",
        kind: CompletionItemKind::Class,
        signature: "Exception(*args)",
        params: &["*args"],
        doc: "Common base class for all non-exit exceptions.",
    },
    BuiltinSpec {
        name: "ValueError",
        kind: CompletionItemKind::Class,
        signature: "ValueError(*args)",
        params: &["*args"],
        doc: "Raised when an operation receives an argument of the right type but inappropriate value.",
    },
    BuiltinSpec {
        name: "TypeError",
        kind: CompletionItemKind::Class,
        signature: "TypeError(*args)",
        params: &["*args"],
        doc: "Raised when an operation or function is applied to an object of inappropriate type.",
    },
    BuiltinSpec {
        name: "KeyError",
        kind: CompletionItemKind::Class,
        signature: "KeyError(*args)",
        params: &["*args"],
        doc: "Raised when a mapping key is not found in the set of existing keys.",
    },
    BuiltinSpec {
        name: "IndexError",
        kind: CompletionItemKind::Class,
        signature: "IndexError(*args)",
        params: &["*args"],
        doc: "Raised when a sequence subscript is out of range.",
    },
    BuiltinSpec {
        name: "RuntimeError",
        kind: CompletionItemKind::Class,
        signature: "RuntimeError(*args)",
        params: &["*args"],
        doc: "Raised when an error is detected that does not fall in any other category.",
    },
    BuiltinSpec {
        name: "AttributeError",
        kind: CompletionItemKind::Class,
        signature: "AttributeError(*args)",
        params: &["*args"],
        doc: "Raised when an attribute reference or assignment fails.",
    },
    BuiltinSpec {
        name: "NotImplementedError",
        kind: CompletionItemKind::Class,
        signature: "NotImplementedError(*args)",
        params: &["*args"],
        doc: "Raised by abstract methods that subclasses are expected to override.",
    },
    BuiltinSpec {
        name: "StopIteration",
        kind: CompletionItemKind::Class,
        signature: "StopIteration(*args)",
        params: &["*args"],
        doc: "Signaled by an iterator's `__next__()` method to indicate no further items.",
    },
    BuiltinSpec {
        name: "OSError",
        kind: CompletionItemKind::Class,
        signature: "OSError(*args)",
        params: &["*args"],
        doc: "Base class for operating system and I/O errors.",
    },
    BuiltinSpec {
        name: "FileNotFoundError",
        kind: CompletionItemKind::Class,
        signature: "FileNotFoundError(*args)",
        params: &["*args"],
        doc: "Raised when a file or directory is requested but does not exist.",
    },
];

#[derive(Debug, Clone)]
struct LocalPythonSymbol {
    name: String,
    kind: CompletionItemKind,
    symbol_kind: SymbolKind,
    detail: Option<String>,
    signature: Option<String>,
    params: Vec<String>,
    doc: Option<String>,
    line: usize,
    col: usize,
    parent_class: Option<String>,
}

/// Lightweight pure-Rust Python IntelliSense provider (keywords, stdlib builtins, and
/// local file `def` / `class` / variable / `import` symbols) usable without any external
/// Python language server binary.
#[derive(Debug, Default)]
pub struct PythonFallbackProvider;

impl PythonFallbackProvider {
    pub fn new() -> Self {
        Self
    }

    /// Registers this provider for completions, hover, signature help, and document symbols
    /// on `registry` under [`LanguageId::new("python")`].
    pub fn register_all(self: &Arc<Self>, registry: &LanguageRegistry) {
        registry.register_completion_provider(Arc::clone(self) as Arc<dyn CompletionProvider>);
        registry.register_hover_provider(Arc::clone(self) as Arc<dyn HoverProvider>);
        registry.register_signature_help_provider(
            Arc::clone(self) as Arc<dyn SignatureHelpProvider>,
        );
        registry.register_symbol_provider(
            Arc::clone(self) as Arc<dyn DocumentSymbolProvider>,
        );
    }
}

/// Registers the built-in pure-Rust [`PythonFallbackProvider`] on `registry` for
/// `"python"` completions, hover, signature help, and document symbols.
pub fn register_python_fallback_provider(
    registry: &LanguageRegistry,
) -> Arc<PythonFallbackProvider> {
    let provider = Arc::new(PythonFallbackProvider::new());
    provider.register_all(registry);
    provider
}

impl CompletionProvider for PythonFallbackProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new("python")
    }

    fn trigger_characters(&self) -> &[char] {
        &['.', '@']
    }

    fn trigger_sequences(&self) -> &'static [&'static str] {
        &[".", "@"]
    }

    fn provide_completions(&self, text: &str, pos: Position) -> Vec<CompletionItem> {
        let prefix = identifier_prefix_at(text, pos);
        let prefix_lower = prefix.to_ascii_lowercase();
        let mut items = Vec::new();
        let mut seen = HashSet::new();

        // 1. Local file symbols (highest priority)
        let locals = extract_local_symbols(text);
        for sym in &locals {
            if !prefix.is_empty() && !sym.name.to_ascii_lowercase().starts_with(&prefix_lower) {
                continue;
            }
            if !seen.insert(sym.name.clone()) {
                continue;
            }
            items.push(CompletionItem {
                label: sym.name.clone(),
                insert_text: sym.name.clone(),
                kind: sym.kind,
                detail: sym.detail.clone().or_else(|| sym.signature.clone()),
                documentation: sym.doc.clone(),
                sort_priority: 10,
            });
        }

        // 2. Python stdlib builtins
        for b in PYTHON_BUILTINS {
            if !prefix.is_empty() && !b.name.to_ascii_lowercase().starts_with(&prefix_lower) {
                continue;
            }
            if !seen.insert(b.name.to_string()) {
                continue;
            }
            items.push(CompletionItem {
                label: b.name.to_string(),
                insert_text: b.name.to_string(),
                kind: b.kind,
                detail: Some(b.signature.to_string()),
                documentation: Some(b.doc.to_string()),
                sort_priority: 20,
            });
        }

        // 3. Python keywords
        for (kw, doc) in PYTHON_KEYWORDS {
            if !prefix.is_empty() && !kw.to_ascii_lowercase().starts_with(&prefix_lower) {
                continue;
            }
            if !seen.insert((*kw).to_string()) {
                continue;
            }
            items.push(CompletionItem {
                label: (*kw).to_string(),
                insert_text: (*kw).to_string(),
                kind: CompletionItemKind::Keyword,
                detail: Some("keyword".to_string()),
                documentation: Some((*doc).to_string()),
                sort_priority: 30,
            });
        }

        items.sort_by(|a, b| {
            a.sort_priority
                .cmp(&b.sort_priority)
                .then_with(|| a.label.cmp(&b.label))
        });
        items
    }
}

impl HoverProvider for PythonFallbackProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new("python")
    }

    fn provide_hover(&self, text: &str, pos: Position) -> Option<HoverInfo> {
        let (word, start_col, end_col) = identifier_at(text, pos)?;
        let range = Some((Position::new(pos.line, start_col), Position::new(pos.line, end_col)));

        // 1. Check local file symbols first
        let locals = extract_local_symbols(text);
        if let Some(sym) = locals.iter().find(|s| s.name == word) {
            let header = sym
                .signature
                .clone()
                .or_else(|| sym.detail.clone())
                .unwrap_or_else(|| sym.name.clone());
            let mut md = format!("```python\n{header}\n```");
            if let Some(ref doc) = sym.doc {
                md.push_str("\n\n");
                md.push_str(doc);
            }
            return Some(HoverInfo {
                title: sym.name.clone(),
                markdown: md,
                range,
            });
        }

        // 2. Check stdlib builtins
        if let Some(b) = PYTHON_BUILTINS.iter().find(|b| b.name == word) {
            return Some(HoverInfo {
                title: b.name.to_string(),
                markdown: format!("```python\n{}\n```\n\n{}", b.signature, b.doc),
                range,
            });
        }

        // 3. Check keywords
        if let Some((kw, doc)) = PYTHON_KEYWORDS.iter().find(|(kw, _)| *kw == word) {
            return Some(HoverInfo {
                title: (*kw).to_string(),
                markdown: format!("```python\nkeyword {kw}\n```\n\n{doc}"),
                range,
            });
        }

        None
    }
}

impl SignatureHelpProvider for PythonFallbackProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new("python")
    }

    fn provide_signature_help(
        &self,
        text: &str,
        pos: Position,
        _ctx: &RequestContext,
    ) -> Option<SignatureHelp> {
        let (callee, active_param) = find_enclosing_call(text, pos)?;
        let locals = extract_local_symbols(text);

        // 1. Check local functions / methods
        if let Some(sym) = locals.iter().find(|s| {
            s.name == callee
                && matches!(
                    s.kind,
                    CompletionItemKind::Function | CompletionItemKind::Method
                )
        }) {
            let label = sym
                .signature
                .clone()
                .unwrap_or_else(|| format!("{}({})", sym.name, sym.params.join(", ")));
            let clamped = if sym.params.is_empty() {
                None
            } else {
                Some(active_param.min(sym.params.len().saturating_sub(1)))
            };
            return Some(SignatureHelp {
                signatures: vec![SignatureInformation {
                    label,
                    documentation: sym.doc.clone(),
                    parameters: sym
                        .params
                        .iter()
                        .map(|p| ParameterInformation {
                            label: p.clone(),
                            documentation: None,
                        })
                        .collect(),
                    active_parameter: clamped,
                }],
                active_signature: 0,
                active_parameter: clamped,
            });
        }

        // 2. Check local classes (use their `__init__` parameters if defined)
        if let Some(cls) = locals
            .iter()
            .find(|s| s.name == callee && s.kind == CompletionItemKind::Class)
        {
            let init_sym = locals.iter().find(|s| {
                s.name == "__init__" && s.parent_class.as_deref() == Some(cls.name.as_str())
            });
            let params: Vec<String> = init_sym
                .map(|init| {
                    init.params
                        .iter()
                        .filter(|p| p.trim() != "self" && !p.trim().starts_with("self:"))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let label = format!("{}({})", cls.name, params.join(", "));
            let clamped = if params.is_empty() {
                None
            } else {
                Some(active_param.min(params.len().saturating_sub(1)))
            };
            return Some(SignatureHelp {
                signatures: vec![SignatureInformation {
                    label,
                    documentation: cls.doc.clone().or_else(|| init_sym.and_then(|i| i.doc.clone())),
                    parameters: params
                        .into_iter()
                        .map(|p| ParameterInformation {
                            label: p,
                            documentation: None,
                        })
                        .collect(),
                    active_parameter: clamped,
                }],
                active_signature: 0,
                active_parameter: clamped,
            });
        }

        // 3. Check stdlib builtins
        if let Some(b) = PYTHON_BUILTINS.iter().find(|b| b.name == callee) {
            let clamped = if b.params.is_empty() {
                None
            } else {
                Some(active_param.min(b.params.len().saturating_sub(1)))
            };
            return Some(SignatureHelp {
                signatures: vec![SignatureInformation {
                    label: b.signature.to_string(),
                    documentation: Some(b.doc.to_string()),
                    parameters: b
                        .params
                        .iter()
                        .map(|p| ParameterInformation {
                            label: (*p).to_string(),
                            documentation: None,
                        })
                        .collect(),
                    active_parameter: clamped,
                }],
                active_signature: 0,
                active_parameter: clamped,
            });
        }

        None
    }
}

impl DocumentSymbolProvider for PythonFallbackProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new("python")
    }

    fn provide_symbols(&self, text: &str) -> Vec<DocumentSymbol> {
        let locals = extract_local_symbols(text);
        let mut top_level: Vec<DocumentSymbol> = Vec::new();
        for sym in locals {
            if matches!(
                sym.symbol_kind,
                SymbolKind::Class | SymbolKind::Function | SymbolKind::Method
            ) {
                let doc_sym = DocumentSymbol {
                    name: sym.name,
                    detail: sym.detail.or(sym.signature),
                    kind: sym.symbol_kind,
                    start_line: sym.line,
                    end_line: sym.line,
                    selection_col: sym.col,
                    children: Vec::new(),
                };
                if let Some(ref cls_name) = sym.parent_class {
                    if let Some(parent) = top_level
                        .iter_mut()
                        .rev()
                        .find(|p| p.kind == SymbolKind::Class && &p.name == cls_name)
                    {
                        parent.children.push(doc_sym);
                        continue;
                    }
                }
                top_level.push(doc_sym);
            }
        }
        top_level
    }
}

// ---------------------------------------------------------------------------
// Lightweight Python Source Scanner Helpers
// ---------------------------------------------------------------------------

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn line_at(text: &str, line_idx: usize) -> Option<&str> {
    text.split('\n').nth(line_idx)
}

fn identifier_prefix_at(text: &str, pos: Position) -> String {
    let Some(line) = line_at(text, pos.line) else {
        return String::new();
    };
    let chars: Vec<char> = line.chars().collect();
    let end = pos.col.min(chars.len());
    let mut start = end;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    chars[start..end].iter().collect()
}

fn identifier_at(text: &str, pos: Position) -> Option<(String, usize, usize)> {
    let line = line_at(text, pos.line)?;
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut idx = pos.col.min(chars.len());
    if idx == chars.len() || !is_ident_char(chars[idx]) {
        if idx > 0 && is_ident_char(chars[idx - 1]) {
            idx -= 1;
        } else {
            return None;
        }
    }
    let mut start = idx;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_ident_char(chars[end]) {
        end += 1;
    }
    let word: String = chars[start..end].iter().collect();
    if word.chars().next().is_some_and(is_ident_start) {
        Some((word, start, end))
    } else {
        None
    }
}

/// Walks backwards from `pos` on the current line to locate an enclosing `callee(arg0, arg1`
/// call and returns `(callee_name, active_parameter_index)`.
fn find_enclosing_call(text: &str, pos: Position) -> Option<(String, usize)> {
    let line = line_at(text, pos.line)?;
    let chars: Vec<char> = line.chars().collect();
    let end = pos.col.min(chars.len());
    let mut depth = 0i32;
    let mut commas = 0usize;
    let mut open_paren_idx = None;
    let mut in_single = false;
    let mut in_double = false;

    for i in (0..end).rev() {
        let ch = chars[i];
        if ch == '\'' && !in_double {
            in_single = !in_single;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            continue;
        }
        if in_single || in_double {
            continue;
        }
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' => {
                if depth == 0 {
                    open_paren_idx = Some(i);
                    break;
                }
                depth -= 1;
            }
            '[' | '{' => {
                if depth > 0 {
                    depth -= 1;
                }
            }
            ',' if depth == 0 => commas += 1,
            _ => {}
        }
    }

    let mut name_end = open_paren_idx?;
    while name_end > 0 && chars[name_end - 1].is_ascii_whitespace() {
        name_end -= 1;
    }
    let mut name_start = name_end;
    while name_start > 0 && is_ident_char(chars[name_start - 1]) {
        name_start -= 1;
    }
    if name_start == name_end {
        return None;
    }
    let callee: String = chars[name_start..name_end].iter().collect();
    Some((callee, commas))
}

fn split_params(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    for ch in raw.chars() {
        if ch == '\'' && !in_double {
            in_single = !in_single;
            cur.push(ch);
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            cur.push(ch);
            continue;
        }
        if !in_single && !in_double {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = (depth - 1).max(0),
                ',' if depth == 0 => {
                    let trimmed = cur.trim();
                    if !trimmed.is_empty() && trimmed != "/" && trimmed != "*" {
                        out.push(trimmed.to_string());
                    }
                    cur.clear();
                    continue;
                }
                _ => {}
            }
        }
        cur.push(ch);
    }
    let trimmed = cur.trim();
    if !trimmed.is_empty() && trimmed != "/" && trimmed != "*" {
        out.push(trimmed.to_string());
    }
    out
}

fn extract_docstring(lines: &[&str], def_line: usize, def_indent: usize) -> Option<String> {
    let next = lines.get(def_line + 1)?;
    let trimmed = next.trim();
    let indent = next.len() - next.trim_start().len();
    if indent <= def_indent {
        return None;
    }
    let quote = if trimmed.starts_with("\"\"\"") {
        "\"\"\""
    } else if trimmed.starts_with("'''") {
        "'''"
    } else {
        return None;
    };
    let rest = &trimmed[3..];
    if let Some(end_idx) = rest.find(quote) {
        return Some(rest[..end_idx].trim().to_string());
    }
    let mut doc = rest.to_string();
    for line in lines.iter().skip(def_line + 2).take(12) {
        if let Some(end_idx) = line.find(quote) {
            if !doc.is_empty() {
                doc.push('\n');
            }
            doc.push_str(line[..end_idx].trim());
            return Some(doc.trim().to_string());
        }
        if !doc.is_empty() {
            doc.push('\n');
        }
        doc.push_str(line.trim());
    }
    Some(doc.trim().to_string())
}

fn extract_local_symbols(text: &str) -> Vec<LocalPythonSymbol> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut symbols = Vec::new();
    let mut class_stack: Vec<(usize, String)> = Vec::new();

    for (line_idx, raw_line) in lines.iter().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start().len();
        while class_stack
            .last()
            .is_some_and(|(cls_indent, _)| indent <= *cls_indent)
        {
            class_stack.pop();
        }
        let enclosing_class = class_stack.last().map(|(_, name)| name.clone());

        // 1. `class Name(Base):`
        if let Some(rest) = trimmed.strip_prefix("class ") {
            let name_end = rest
                .find(|c: char| !is_ident_char(c))
                .unwrap_or(rest.len());
            let name = &rest[..name_end];
            if !name.is_empty() && name.chars().next().is_some_and(is_ident_start) {
                let header = trimmed.trim_end_matches(':').to_string();
                let doc = extract_docstring(&lines, line_idx, indent);
                let col = indent + "class ".len();
                symbols.push(LocalPythonSymbol {
                    name: name.to_string(),
                    kind: CompletionItemKind::Class,
                    symbol_kind: SymbolKind::Class,
                    detail: Some(header.clone()),
                    signature: Some(header),
                    params: Vec::new(),
                    doc,
                    line: line_idx,
                    col,
                    parent_class: enclosing_class,
                });
                class_stack.push((indent, name.to_string()));
            }
            continue;
        }

        // 2. `def name(...):` / `async def name(...):`
        let def_rest = trimmed
            .strip_prefix("async def ")
            .or_else(|| trimmed.strip_prefix("def "));
        if let Some(rest) = def_rest {
            let name_end = rest
                .find(|c: char| !is_ident_char(c))
                .unwrap_or(rest.len());
            let name = &rest[..name_end];
            if !name.is_empty() && name.chars().next().is_some_and(is_ident_start) {
                let params = rest[name_end..]
                    .find('(')
                    .and_then(|open| {
                        let after_open = &rest[name_end + open + 1..];
                        after_open.rfind(')').map(|close| split_params(&after_open[..close]))
                    })
                    .unwrap_or_default();
                let sig = trimmed.trim_end_matches(':').to_string();
                let doc = extract_docstring(&lines, line_idx, indent);
                let is_method = enclosing_class.is_some();
                let prefix_len = if trimmed.starts_with("async def ") {
                    "async def ".len()
                } else {
                    "def ".len()
                };
                symbols.push(LocalPythonSymbol {
                    name: name.to_string(),
                    kind: if is_method {
                        CompletionItemKind::Method
                    } else {
                        CompletionItemKind::Function
                    },
                    symbol_kind: if is_method {
                        SymbolKind::Method
                    } else {
                        SymbolKind::Function
                    },
                    detail: Some(sig.clone()),
                    signature: Some(sig),
                    params: params.clone(),
                    doc,
                    line: line_idx,
                    col: indent + prefix_len,
                    parent_class: enclosing_class.clone(),
                });
                // Also expose function parameters as local variable completions (e.g. `err`, `dt`)
                for param in &params {
                    let p_name = param
                        .trim_start_matches('*')
                        .split([':', '='])
                        .next()
                        .unwrap_or("")
                        .trim();
                    if !p_name.is_empty()
                        && p_name != "self"
                        && p_name != "cls"
                        && p_name.chars().next().is_some_and(is_ident_start)
                        && p_name.chars().all(is_ident_char)
                    {
                        symbols.push(LocalPythonSymbol {
                            name: p_name.to_string(),
                            kind: CompletionItemKind::Variable,
                            symbol_kind: SymbolKind::Variable,
                            detail: Some(format!("parameter {param}")),
                            signature: None,
                            params: Vec::new(),
                            doc: None,
                            line: line_idx,
                            col: indent + prefix_len,
                            parent_class: enclosing_class.clone(),
                        });
                    }
                }
            }
            continue;
        }

        // 3. `import mod [as alias]` / `from pkg import item [as alias]`
        if let Some(rest) = trimmed.strip_prefix("import ") {
            for part in rest.split(',') {
                let p = part.trim();
                let bound = if let Some((_, alias)) = p.split_once(" as ") {
                    alias.trim()
                } else {
                    p.split('.').next().unwrap_or("").trim()
                };
                if !bound.is_empty() && bound.chars().all(is_ident_char) {
                    symbols.push(LocalPythonSymbol {
                        name: bound.to_string(),
                        kind: CompletionItemKind::Module,
                        symbol_kind: SymbolKind::Module,
                        detail: Some(format!("module {p}")),
                        signature: None,
                        params: Vec::new(),
                        doc: None,
                        line: line_idx,
                        col: indent,
                        parent_class: None,
                    });
                }
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("from ") {
            if let Some((pkg, imports)) = rest.split_once(" import ") {
                for part in imports.trim_matches(|c| c == '(' || c == ')').split(',') {
                    let p = part.trim();
                    let bound = if let Some((_, alias)) = p.split_once(" as ") {
                        alias.trim()
                    } else {
                        p
                    };
                    if !bound.is_empty() && bound != "*" && bound.chars().all(is_ident_char) {
                        symbols.push(LocalPythonSymbol {
                            name: bound.to_string(),
                            kind: CompletionItemKind::Variable,
                            symbol_kind: SymbolKind::Variable,
                            detail: Some(format!("from {} import {}", pkg.trim(), p)),
                            signature: None,
                            params: Vec::new(),
                            doc: None,
                            line: line_idx,
                            col: indent,
                            parent_class: None,
                        });
                    }
                }
            }
            continue;
        }

        // 4. Local / module variable assignment (`name = ...` or `name: Type = ...`)
        if let Some((lhs, rhs_or_ty)) = parse_python_assignment(trimmed) {
            if lhs.chars().next().is_some_and(is_ident_start)
                && lhs.chars().all(is_ident_char)
                && !PYTHON_KEYWORDS.iter().any(|(kw, _)| *kw == lhs)
            {
                let is_const = lhs.len() >= 2
                    && lhs
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
                symbols.push(LocalPythonSymbol {
                    name: lhs.to_string(),
                    kind: if is_const {
                        CompletionItemKind::Constant
                    } else {
                        CompletionItemKind::Variable
                    },
                    symbol_kind: if is_const {
                        SymbolKind::Constant
                    } else {
                        SymbolKind::Variable
                    },
                    detail: Some(rhs_or_ty),
                    signature: None,
                    params: Vec::new(),
                    doc: None,
                    line: line_idx,
                    col: indent,
                    parent_class: enclosing_class,
                });
            }
        }
    }

    symbols
}

fn parse_python_assignment(trimmed: &str) -> Option<(&str, String)> {
    // Skip control statements that contain `:` or `=`
    for kw in [
        "if ", "elif ", "while ", "for ", "with ", "return ", "yield ", "assert ", "raise ",
        "except ",
    ] {
        if trimmed.starts_with(kw) {
            return None;
        }
    }
    // Check typed annotation `name: Type` or `name: Type = value`
    if let Some(colon_idx) = trimmed.find(':') {
        let before = trimmed[..colon_idx].trim();
        if !before.is_empty() && before.chars().all(is_ident_char) {
            let after = trimmed[colon_idx + 1..].trim();
            if !after.is_empty() {
                let ty = after
                    .split('=')
                    .next()
                    .unwrap_or(after)
                    .trim();
                return Some((before, format!("{before}: {ty}")));
            }
        }
    }
    // Check plain assignment `name = value` (excluding `==`, `!=`, `<=`, `>=`)
    let bytes = trimmed.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'=' {
            let prev = if i > 0 { bytes[i - 1] } else { 0 };
            let next = bytes.get(i + 1).copied().unwrap_or(0);
            if next == b'=' || matches!(prev, b'=' | b'!' | b'<' | b'>' | b'+' | b'-' | b'*' | b'/') {
                return None;
            }
            let lhs = trimmed[..i].trim();
            if !lhs.is_empty() && lhs.chars().all(is_ident_char) {
                return Some((lhs, trimmed.to_string()));
            }
            return None;
        }
    }
    None
}
