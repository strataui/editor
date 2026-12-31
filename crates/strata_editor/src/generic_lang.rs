//! Table-driven lexical support for the long tail of built-in languages.
//!
//! Each [`GenericLang`] is an index into a static [`GenericLangSpec`] table describing file
//! associations, comment syntax, quoting and keyword classes. One shared scanner
//! ([`scan_generic_line`]) tokenizes every family, using the unified Dark Modern palette via
//! the standard [`TokenType`] classes (control flow vs. declarations vs. types vs. literals).

use std::collections::HashSet;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::language::{SyntaxToken, TokenType};
use crate::syntax::LineLexState;

/// Lexical family selecting special-case scanning rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// Brace/semicolon languages and general scripting languages.
    Code,
    /// Cascading style sheets (selectors, properties, values, at-rules).
    Css,
    /// `[section]` + `key = value` configuration files.
    Ini,
    /// Unified diff / patch output.
    Diff,
    /// Application log output (timestamps and severity levels).
    Log,
}

/// Static description of one table-driven language.
#[derive(Debug)]
pub struct GenericLangSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub exts: &'static [&'static str],
    pub files: &'static [&'static str],
    pub line_comments: &'static [&'static str],
    pub block_comment: Option<(&'static str, &'static str)>,
    pub quotes: &'static str,
    pub control: &'static str,
    pub keywords: &'static str,
    pub types: &'static str,
    pub literals: &'static str,
    pub family: Family,
    pub case_insensitive: bool,
    /// Treat `$name` / `@name` / `%name` as variables.
    pub sigils: bool,
}

/// Index into [`SPECS`]; a cheap `Copy` handle usable inside `Language`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GenericLang(pub u8);

const C_CTRL: &str = "if else for while do switch case default break continue return goto try catch finally throw";
const NONE: &[&str] = &[];

macro_rules! spec {
    ($id:expr, $name:expr, $exts:expr, $files:expr, $lc:expr, $bc:expr, $q:expr, $ctrl:expr, $kw:expr, $ty:expr, $lit:expr, $fam:expr, $ci:expr, $sig:expr) => {
        GenericLangSpec {
            id: $id,
            name: $name,
            exts: $exts,
            files: $files,
            line_comments: $lc,
            block_comment: $bc,
            quotes: $q,
            control: $ctrl,
            keywords: $kw,
            types: $ty,
            literals: $lit,
            family: $fam,
            case_insensitive: $ci,
            sigils: $sig,
        }
    };
}

const CBLOCK: Option<(&str, &str)> = Some(("/*", "*/"));

/// All table-driven languages.
pub static SPECS: &[GenericLangSpec] = &[
    spec!("c", "C", &["c"], NONE, &["//"], CBLOCK, "\"'", C_CTRL,
        "struct union enum typedef static extern const volatile inline register restrict auto sizeof _Alignof _Static_assert", "void char short int long float double signed unsigned size_t ssize_t ptrdiff_t int8_t int16_t int32_t int64_t uint8_t uint16_t uint32_t uint64_t bool FILE", "true false NULL", Family::Code, false, false),
    spec!("css", "CSS", &["css"], NONE, NONE, CBLOCK, "\"'", "", "", "", "", Family::Css, true, false),
    spec!("scss", "SCSS", &["scss"], NONE, &["//"], CBLOCK, "\"'", "", "", "", "", Family::Css, true, true),
    spec!("less", "Less", &["less"], NONE, &["//"], CBLOCK, "\"'", "", "", "", "", Family::Css, true, false),
    spec!("go", "Go", &["go"], NONE, &["//"], CBLOCK, "\"'`", "if else for switch case default break continue return goto select fallthrough defer go range",
        "package import func var const type struct interface map chan", "int int8 int16 int32 int64 uint uint8 uint16 uint32 uint64 uintptr float32 float64 complex64 complex128 string bool byte rune error any", "true false nil iota", Family::Code, false, false),
    spec!("java", "Java", &["java"], NONE, &["//"], CBLOCK, "\"'", "if else for while do switch case default break continue return try catch finally throw yield",
        "package import class interface enum extends implements new public private protected static final abstract synchronized volatile transient native throws this super instanceof void var record sealed permits assert", "int long short byte float double boolean char String Object Integer List Map Set", "true false null", Family::Code, false, false),
    spec!("csharp", "C#", &["cs", "csx"], NONE, &["//"], CBLOCK, "\"'", "if else for foreach while do switch case default break continue return goto try catch finally throw yield await",
        "using namespace class struct interface enum record new public private protected internal static readonly const abstract virtual override sealed async partial var this base is as in out ref params get set delegate event lock unsafe", "int long short byte sbyte uint ulong ushort float double decimal bool char string object void dynamic", "true false null", Family::Code, false, false),
    spec!("fsharp", "F#", &["fs", "fsi", "fsx"], NONE, &["//"], Some(("(*", "*)")), "\"'", "if then else elif for while do match with when try finally raise yield return",
        "let mutable open module namespace type rec and fun function member static abstract override inherit interface new val use in of not begin end inline private public internal", "int int64 float double decimal bool char string unit obj byte list array option seq", "true false null None Some", Family::Code, false, false),
    spec!("vb", "Visual Basic", &["vb", "vbs"], NONE, &["'", "REM "], None, "\"", "If Then Else ElseIf End For Each Next While Do Loop Select Case Exit Return Try Catch Finally Throw",
        "Dim As Sub Function Class Module Namespace Imports Public Private Protected Friend Shared ReadOnly Const New Inherits Implements Property Get Set ByVal ByRef Optional Overrides Overridable MustInherit Me MyBase Of In Is IsNot And Or Not", "Integer Long Short Byte Single Double Decimal Boolean Char String Object Date Variant", "True False Nothing", Family::Code, true, false),
    spec!("php", "PHP", &["php", "phtml"], NONE, &["//", "#"], CBLOCK, "\"'`", "if else elseif for foreach while do switch case default break continue return goto try catch finally throw yield match endif endfor endforeach endwhile",
        "namespace use class interface trait enum extends implements new public private protected static final abstract function fn const var global echo print include include_once require require_once isset unset empty array list instanceof clone self parent readonly", "int float string bool array object callable iterable void mixed never null", "true false null TRUE FALSE NULL", Family::Code, false, true),
    spec!("ruby", "Ruby", &["rb", "rake", "gemspec", "ru"], &["Rakefile", "Gemfile"], &["#"], Some(("=begin", "=end")), "\"'`", "if elsif else unless case when while until for in break next redo retry return begin rescue ensure raise yield then do",
        "def class module end alias undef require require_relative include extend attr_reader attr_writer attr_accessor private protected public self super lambda proc defined? and or not", "String Integer Float Array Hash Symbol Object Class Module Proc", "true false nil", Family::Code, false, true),
    spec!("swift", "Swift", &["swift"], NONE, &["//"], CBLOCK, "\"", "if else guard switch case default for while repeat break continue return throw try catch defer fallthrough do await",
        "import class struct enum protocol extension func var let init deinit subscript typealias associatedtype public private fileprivate internal open static final override mutating nonmutating lazy weak unowned async inout where as is in self Self super some any", "Int Int8 Int16 Int32 Int64 UInt Float Double Bool String Character Array Dictionary Set Optional Any AnyObject Void", "true false nil", Family::Code, false, false),
    spec!("kotlin", "Kotlin", &["kt", "kts"], NONE, &["//"], CBLOCK, "\"'", "if else for while do when break continue return throw try catch finally",
        "package import class interface object fun val var typealias constructor init companion data sealed enum annotation open abstract override final private protected public internal inline suspend lateinit by lazy is as in out this super where operator infix tailrec vararg", "Int Long Short Byte Float Double Boolean Char String Unit Any Nothing Array List Map Set", "true false null", Family::Code, false, false),
    spec!("dart", "Dart", &["dart"], NONE, &["//"], CBLOCK, "\"'", "if else for while do switch case default break continue return throw try catch finally rethrow yield await",
        "import export library part class abstract extends implements with mixin enum extension typedef var final const late static dynamic new this super is as in async sync factory get set operator external covariant required", "int double num bool String List Map Set void Object Future Stream Iterable", "true false null", Family::Code, false, false),
    spec!("lua", "Lua", &["lua"], NONE, &["--"], Some(("--[[", "]]")), "\"'", "if then else elseif for while repeat until do break return goto",
        "function local end and or not in", "", "true false nil", Family::Code, false, false),
    spec!("perl", "Perl", &["pl", "pm", "t"], NONE, &["#"], None, "\"'`", "if elsif else unless while until for foreach last next redo return do",
        "my our local sub package use no require BEGIN END my print say die warn eval defined ref bless and or not xor", "", "undef", Family::Code, false, true),
    spec!("r", "R", &["r", "R"], NONE, &["#"], None, "\"'`", "if else for while repeat break next return function",
        "library require source in", "numeric character logical integer complex list vector matrix data.frame factor", "TRUE FALSE NULL NA NaN Inf", Family::Code, false, false),
    spec!("julia", "Julia", &["jl"], NONE, &["#"], Some(("#=", "=#")), "\"'`", "if elseif else for while break continue return try catch finally throw do end begin let",
        "function macro module using import export struct mutable abstract primitive type const global local where in isa", "Int Int8 Int16 Int32 Int64 UInt Float32 Float64 Bool Char String Any Nothing Vector Matrix Dict Set Tuple", "true false nothing missing NaN Inf", Family::Code, false, false),
    spec!("clojure", "Clojure", &["clj", "cljs", "cljc", "edn"], NONE, &[";"], None, "\"", "if when cond case loop recur do try catch finally throw",
        "def defn defn- defmacro defmulti defmethod defprotocol defrecord deftype ns require use import let fn letfn binding for doseq", "", "true false nil", Family::Code, false, false),
    spec!("coffeescript", "CoffeeScript", &["coffee", "litcoffee"], &["Cakefile"], &["#"], Some(("###", "###")), "\"'`", "if else unless switch when then for while until loop break continue return throw try catch finally await",
        "class extends new super this import export from default do in of by is isnt and or not yes no on off", "", "true false null undefined", Family::Code, false, false),
    spec!("groovy", "Groovy", &["groovy", "gradle", "gvy"], &["Jenkinsfile"], &["//"], CBLOCK, "\"'", "if else for while do switch case default break continue return try catch finally throw",
        "package import class interface trait enum extends implements new def var static final abstract public private protected this super in as instanceof", "int long short byte float double boolean char String Object List Map", "true false null", Family::Code, false, false),
    spec!("objective-c", "Objective-C", &["m", "mm"], NONE, &["//"], CBLOCK, "\"'", C_CTRL,
        "@interface @implementation @end @property @synthesize @protocol @class @selector @autoreleasepool import include define typedef struct enum union static extern const volatile inline self super nonatomic strong weak copy readonly", "id void int long short char float double BOOL NSString NSArray NSDictionary NSObject NSInteger", "YES NO nil NULL true false", Family::Code, false, false),
    spec!("sql", "SQL", &["sql", "ddl", "dml"], NONE, &["--"], CBLOCK, "\"'`", "case when then else end begin commit rollback if while loop return",
        "select from where group by order having join inner outer left right full cross on as union all distinct insert into values update set delete create alter drop table view index database schema primary key foreign references unique default not and or in is like between exists limit offset with asc desc truncate grant revoke constraint check", "int integer bigint smallint tinyint decimal numeric float real double varchar char text boolean date time timestamp datetime blob json uuid serial", "true false null", Family::Code, true, false),
    spec!("powershell", "PowerShell", &["ps1", "psm1", "psd1"], NONE, &["#"], Some(("<#", "#>")), "\"'", "if elseif else switch for foreach while do until break continue return throw try catch finally trap exit",
        "function filter param begin process end class enum using import-module in var", "int string bool array hashtable object double decimal datetime", "$true $false $null", Family::Code, true, true),
    spec!("bat", "Batch", &["bat", "cmd"], NONE, &["REM ", "::"], None, "\"", "if else for in do goto call exit",
        "echo set setlocal endlocal rem pause cd chdir copy del dir md mkdir move rd rmdir ren rename type start title cls not exist defined errorlevel equ neq lss leq gtr geq", "", "", Family::Code, true, false),
    spec!("dockerfile", "Dockerfile", &["dockerfile"], &["Dockerfile", "Containerfile"], &["#"], None, "\"'", "",
        "FROM RUN CMD LABEL MAINTAINER EXPOSE ENV ADD COPY ENTRYPOINT VOLUME USER WORKDIR ARG ONBUILD STOPSIGNAL HEALTHCHECK SHELL AS", "", "", Family::Code, true, true),
    spec!("makefile", "Makefile", &["mk", "mak"], &["Makefile", "makefile", "GNUmakefile"], &["#"], None, "\"'", "ifeq ifneq ifdef ifndef else endif",
        "include define endef export unexport override vpath .PHONY .DEFAULT", "", "", Family::Code, false, true),
    spec!("cmake", "CMake", &["cmake"], &["CMakeLists.txt"], &["#"], Some(("#[[", "]]")), "\"", "if elseif else endif foreach endforeach while endwhile break continue return",
        "cmake_minimum_required project add_executable add_library target_link_libraries target_include_directories find_package include set unset option message function endfunction macro endmacro add_subdirectory install", "", "ON OFF TRUE FALSE", Family::Code, true, true),
    spec!("ini", "Ini", &["ini", "cfg", "conf", "properties", "editorconfig"], &[".editorconfig", ".gitconfig"], &[";", "#"], None, "\"'", "", "", "", "true false yes no on off", Family::Ini, true, false),
    spec!("dotenv", "Environment / Ignore", &["env"], &[".env", ".gitignore", ".dockerignore", ".npmignore"], &["#"], None, "\"'", "", "export", "", "true false", Family::Code, false, true),
    spec!("diff", "Diff", &["diff", "patch"], NONE, NONE, None, "", "", "", "", "", Family::Diff, false, false),
    spec!("log", "Log", &["log"], NONE, NONE, None, "\"'", "", "", "", "", Family::Log, true, false),
    spec!("latex", "LaTeX", &["tex", "sty", "cls", "bib"], NONE, &["%"], None, "", "", "", "", "", Family::Code, false, false),
    spec!("restructuredtext", "reStructuredText", &["rst"], NONE, &[".. "], None, "", "", "", "", "", Family::Code, false, false),
    spec!("handlebars", "Handlebars", &["hbs", "handlebars", "mustache"], NONE, NONE, Some(("{{!", "}}")), "\"'", "if else each unless with", "", "", "true false null", Family::Code, false, false),
    spec!("pug", "Pug", &["pug", "jade"], NONE, &["//-", "//"], None, "\"'", "if else each for while case when default", "mixin include extends block doctype append prepend yield", "", "true false null", Family::Code, false, false),
    spec!("razor", "Razor", &["cshtml", "razor"], NONE, NONE, Some(("@*", "*@")), "\"'", "if else for foreach while do switch case default break continue return try catch finally",
        "@model @using @inject @inherits @functions @code @section @page @layout @namespace var new await async", "int string bool", "true false null", Family::Code, false, false),
    spec!("hlsl", "HLSL", &["hlsl", "hlsli", "fx", "fxh", "vsh", "psh", "cginc", "compute"], NONE, &["//"], CBLOCK, "\"'", C_CTRL,
        "struct cbuffer tbuffer typedef static const uniform in out inout register sampler Texture2D RWTexture2D StructuredBuffer technique pass void", "float float2 float3 float4 half half2 half3 half4 int int2 int3 int4 uint bool matrix float3x3 float4x4 double", "true false", Family::Code, false, false),
    spec!("shaderlab", "ShaderLab", &["shader"], NONE, &["//"], CBLOCK, "\"'", "",
        "Shader Properties SubShader Pass Tags Cull ZWrite ZTest Blend Fallback CGPROGRAM ENDCG HLSLPROGRAM ENDHLSL Lighting LOD", "Float Int Color Vector 2D 3D Cube Range", "On Off", Family::Code, false, false),
    spec!("zig", "Zig", &["zig", "zon"], NONE, &["//"], None, "\"'", "if else for while switch break continue return try catch defer errdefer orelse unreachable suspend resume await",
        "const var fn pub struct enum union error comptime inline noinline extern export usingnamespace test packed align volatile allowzero threadlocal anytype", "u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f16 f32 f64 f128 bool void type anyerror noreturn comptime_int comptime_float c_int c_uint", "true false null undefined", Family::Code, false, false),
    spec!("nix", "Nix", &["nix"], NONE, &["#"], CBLOCK, "\"'", "if then else assert with inherit rec let in", "import or", "", "true false null", Family::Code, false, false),
    spec!("strata-dsl", "Strata DSL", &["strata", "sdsl"], NONE, &["//", "#"], CBLOCK, "\"'", "if else for while match return break continue",
        "view component fn let const state prop style import export use theme", "string number bool color length", "true false null", Family::Code, false, false),
];

struct Sets {
    control: HashSet<&'static str>,
    keywords: HashSet<&'static str>,
    types: HashSet<&'static str>,
    literals: HashSet<&'static str>,
}

fn sets() -> &'static Vec<Sets> {
    static CELL: OnceLock<Vec<Sets>> = OnceLock::new();
    CELL.get_or_init(|| {
        SPECS
            .iter()
            .map(|s| Sets {
                control: s.control.split_whitespace().collect(),
                keywords: s.keywords.split_whitespace().collect(),
                types: s.types.split_whitespace().collect(),
                literals: s.literals.split_whitespace().collect(),
            })
            .collect()
    })
}

impl GenericLang {
    /// Total number of table-driven languages.
    pub fn count() -> usize {
        SPECS.len()
    }

    /// Iterates every table-driven language.
    pub fn all() -> impl Iterator<Item = GenericLang> {
        (0..SPECS.len() as u8).map(GenericLang)
    }

    pub fn spec(self) -> &'static GenericLangSpec {
        &SPECS[(self.0 as usize).min(SPECS.len() - 1)]
    }

    /// Finds a language by its open language id (`"go"`, `"css"`, ...).
    pub fn from_id(id: &str) -> Option<Self> {
        let id = id.to_ascii_lowercase();
        SPECS.iter().position(|s| s.id == id).map(|i| GenericLang(i as u8))
    }

    /// Finds a language by file extension (case-insensitive, no leading dot).
    pub fn from_extension(ext: &str) -> Option<Self> {
        SPECS
            .iter()
            .position(|s| s.exts.iter().any(|e| e.eq_ignore_ascii_case(ext)))
            .map(|i| GenericLang(i as u8))
    }

    /// Finds a language by exact base file name (`Dockerfile`, `.env`, ...).
    pub fn from_filename(base: &str) -> Option<Self> {
        if base.starts_with(".env") {
            return Self::from_id("dotenv");
        }
        SPECS
            .iter()
            .position(|s| s.files.contains(&base))
            .map(|i| GenericLang(i as u8))
    }
}

fn push(out: &mut Vec<SyntaxToken>, tt: TokenType, line: &str, start: usize, end: usize) {
    out.push(SyntaxToken {
        token_type: tt,
        start_col: start,
        end_col: end,
        text: line[start..end].to_string(),
    });
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_char(b: u8, family: Family) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || (family == Family::Css && b == b'-')
}

/// Scans one line of a table-driven language, returning tokens (byte offsets) and the exit state.
pub fn scan_generic_line(
    line: &str,
    lang: GenericLang,
    entry: &LineLexState,
) -> (Vec<SyntaxToken>, LineLexState) {
    let spec = lang.spec();
    let set = &sets()[(lang.0 as usize).min(SPECS.len() - 1)];
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    match spec.family {
        Family::Diff => return (scan_diff(line), LineLexState::Normal),
        Family::Log => return (scan_log(line), LineLexState::Normal),
        Family::Ini => return (scan_ini(line, spec), LineLexState::Normal),
        _ => {}
    }

    // Continue an open block comment from a previous line.
    if let LineLexState::BlockComment { .. } = entry {
        if let Some((_, close)) = spec.block_comment {
            match line.find(close) {
                Some(p) => {
                    i = p + close.len();
                    push(&mut out, TokenType::Comment, line, 0, i);
                }
                None => {
                    if len > 0 {
                        push(&mut out, TokenType::Comment, line, 0, len);
                    }
                    return (out, entry.clone());
                }
            }
        }
    }

    let mut after_colon = false;
    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let rest = &line[i..];

        // Block comments.
        if let Some((open, close)) = spec.block_comment {
            if rest.starts_with(open) {
                match line[i + open.len()..].find(close) {
                    Some(p) => {
                        let end = i + open.len() + p + close.len();
                        push(&mut out, TokenType::Comment, line, i, end);
                        i = end;
                        continue;
                    }
                    None => {
                        push(&mut out, TokenType::Comment, line, i, len);
                        return (out, LineLexState::BlockComment { depth: 0, doc: false });
                    }
                }
            }
        }
        // Line comments.
        if spec.line_comments.iter().any(|c| rest.starts_with(c)) {
            push(&mut out, TokenType::Comment, line, i, len);
            break;
        }
        // Strings.
        if spec.quotes.as_bytes().contains(&b) {
            let quote = b;
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(len);
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            push(&mut out, TokenType::String, line, start, i.min(len));
            continue;
        }
        // CSS family specifics.
        if spec.family == Family::Css {
            if b == b'#' && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit) {
                let start = i;
                i += 1;
                while i < len && bytes[i].is_ascii_hexdigit() {
                    i += 1;
                }
                push(&mut out, TokenType::Number, line, start, i);
                continue;
            }
            if (b == b'.' || b == b'#') && bytes.get(i + 1).is_some_and(|c| is_ident_start(*c)) {
                let start = i;
                i += 1;
                while i < len && is_ident_char(bytes[i], Family::Css) {
                    i += 1;
                }
                push(&mut out, TokenType::StringEscape, line, start, i);
                continue;
            }
            if b == b'@' && bytes.get(i + 1).is_some_and(|c| is_ident_start(*c)) {
                let start = i;
                i += 1;
                while i < len && is_ident_char(bytes[i], Family::Css) {
                    i += 1;
                }
                push(&mut out, TokenType::ControlFlow, line, start, i);
                continue;
            }
            if b == b'$' && bytes.get(i + 1).is_some_and(|c| is_ident_start(*c)) {
                let start = i;
                i += 1;
                while i < len && is_ident_char(bytes[i], Family::Css) {
                    i += 1;
                }
                push(&mut out, TokenType::Variable, line, start, i);
                continue;
            }
            if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
                let start = i;
                i += 2;
                while i < len && is_ident_char(bytes[i], Family::Css) {
                    i += 1;
                }
                push(&mut out, TokenType::Variable, line, start, i);
                continue;
            }
        }
        // Numbers.
        if b.is_ascii_digit() || (b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let start = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
            }
            if spec.family == Family::Css {
                while i < len && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'%') {
                    i += 1;
                }
            }
            push(&mut out, TokenType::Number, line, start, i);
            continue;
        }
        // Sigil variables and directives (`$x`, `@x`, `%x`).
        if spec.sigils
            && matches!(b, b'$' | b'@' | b'%')
            && bytes.get(i + 1).is_some_and(|c| is_ident_start(*c) || *c == b'{')
        {
            let start = i;
            i += 1;
            if bytes[i] == b'{' {
                while i < len && bytes[i] != b'}' {
                    i += 1;
                }
                i = (i + 1).min(len);
            } else {
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
            }
            let word = &line[start..i];
            let lookup = if spec.case_insensitive { word.to_ascii_lowercase() } else { word.to_string() };
            let tt = if set.keywords.contains(word) || set.keywords.contains(lookup.as_str()) {
                TokenType::Keyword
            } else if set.literals.contains(lookup.as_str()) {
                TokenType::Boolean
            } else {
                TokenType::Variable
            };
            push(&mut out, tt, line, start, i);
            continue;
        }
        // Directive-style words starting with `@` or `#` in keyword tables (e.g. `@interface`).
        if (b == b'@' || b == b'#') && spec.family == Family::Code {
            let start = i;
            let mut j = i + 1;
            while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j > i + 1 {
                let word = &line[start..j];
                if set.keywords.contains(word) {
                    push(&mut out, TokenType::Keyword, line, start, j);
                    i = j;
                    continue;
                }
                if b == b'#' && matches!(spec.id, "hlsl" | "objective-c" | "shaderlab") {
                    push(&mut out, TokenType::Macro, line, start, j);
                    i = j;
                    continue;
                }
            }
        }
        // Identifiers / keywords.
        if is_ident_start(b) || (spec.id == "powershell" && b == b'-' && bytes.get(i + 1).is_some_and(|c| is_ident_start(*c))) {
            let start = i;
            i += 1;
            while i < len && (is_ident_char(bytes[i], spec.family) || (spec.id == "powershell" && bytes[i] == b'-')) {
                i += 1;
            }
            // Ruby-style trailing `?` / `!`.
            if spec.id == "ruby" && i < len && matches!(bytes[i], b'?' | b'!') {
                i += 1;
            }
            let word = &line[start..i];
            let owned;
            let key = if spec.case_insensitive {
                owned = word.to_ascii_lowercase();
                owned.as_str()
            } else {
                word
            };
            let contains = |s: &HashSet<&'static str>| -> bool {
                if spec.case_insensitive {
                    s.iter().any(|k| k.eq_ignore_ascii_case(key))
                } else {
                    s.contains(key)
                }
            };
            let next_non_ws = line[i..].trim_start().as_bytes().first().copied();
            let tt = if spec.family == Family::Css {
                if next_non_ws == Some(b':') && !after_colon {
                    TokenType::Property
                } else if after_colon {
                    TokenType::String
                } else if next_non_ws == Some(b'(') {
                    TokenType::Function
                } else {
                    TokenType::StringEscape
                }
            } else if contains(&set.control) {
                TokenType::ControlFlow
            } else if contains(&set.keywords) {
                TokenType::Keyword
            } else if contains(&set.types) {
                TokenType::Type
            } else if contains(&set.literals) {
                TokenType::Boolean
            } else if next_non_ws == Some(b'(') {
                TokenType::Function
            } else {
                TokenType::Identifier
            };
            push(&mut out, tt, line, start, i);
            continue;
        }
        // Operators and punctuation.
        let ch_len = rest.chars().next().map_or(1, char::len_utf8);
        let tt = if matches!(b, b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'<' | b'>' | b'!' | b'&' | b'|' | b'^' | b'~' | b'?') {
            TokenType::Operator
        } else {
            TokenType::Punctuation
        };
        if b == b':' {
            after_colon = true;
        } else if matches!(b, b';' | b'{' | b'}') {
            after_colon = false;
        }
        push(&mut out, tt, line, i, i + ch_len);
        i += ch_len;
    }
    (out, LineLexState::Normal)
}

fn scan_diff(line: &str) -> Vec<SyntaxToken> {
    if line.is_empty() {
        return Vec::new();
    }
    let tt = if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff ") || line.starts_with("index ") {
        TokenType::Keyword
    } else if line.starts_with("@@") {
        TokenType::Heading
    } else if line.starts_with('+') {
        TokenType::Number
    } else if line.starts_with('-') {
        TokenType::String
    } else {
        return Vec::new();
    };
    let mut v = Vec::new();
    push(&mut v, tt, line, 0, line.len());
    v
}

fn scan_log(line: &str) -> Vec<SyntaxToken> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        let b = bytes[i];
        if b.is_ascii_digit() {
            let start = i;
            while i < len && (bytes[i].is_ascii_digit() || matches!(bytes[i], b'-' | b':' | b'.' | b'T' | b'Z' | b'/')) {
                i += 1;
            }
            push(&mut out, TokenType::Number, line, start, i);
        } else if b.is_ascii_alphabetic() {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let w = &line[start..i];
            let tt = match w.to_ascii_uppercase().as_str() {
                "ERROR" | "FATAL" | "CRITICAL" | "SEVERE" => Some(TokenType::String),
                "WARN" | "WARNING" => Some(TokenType::StringEscape),
                "INFO" | "NOTICE" => Some(TokenType::Keyword),
                "DEBUG" | "TRACE" | "VERBOSE" => Some(TokenType::Comment),
                _ => None,
            };
            if let Some(tt) = tt {
                push(&mut out, tt, line, start, i);
            }
        } else if b == b'"' || b == b'\'' {
            let start = i;
            i += 1;
            while i < len && bytes[i] != b {
                i += 1;
            }
            i = (i + 1).min(len);
            push(&mut out, TokenType::String, line, start, i);
        } else {
            i += 1;
        }
    }
    out
}

fn scan_ini(line: &str, spec: &GenericLangSpec) -> Vec<SyntaxToken> {
    let mut out = Vec::new();
    let trimmed = line.trim_start();
    let lead = line.len() - trimmed.len();
    if trimmed.is_empty() {
        return out;
    }
    if spec.line_comments.iter().any(|c| trimmed.starts_with(c)) {
        push(&mut out, TokenType::Comment, line, lead, line.len());
        return out;
    }
    if trimmed.starts_with('[') {
        push(&mut out, TokenType::Heading, line, lead, line.len());
        return out;
    }
    if let Some(eq) = trimmed.find(['=', ':']) {
        let key_end = lead + eq;
        let key = line[lead..key_end].trim_end();
        push(&mut out, TokenType::Variable, line, lead, lead + key.len());
        push(&mut out, TokenType::Operator, line, key_end, key_end + 1);
        let val_start = key_end + 1;
        let val = &line[val_start..];
        let vt = val.trim();
        if !vt.is_empty() {
            let off = val_start + (val.len() - val.trim_start().len());
            let end = off + vt.len();
            let lower = vt.to_ascii_lowercase();
            let tt = if vt.parse::<f64>().is_ok() {
                TokenType::Number
            } else if spec.literals.split_whitespace().any(|l| l == lower) {
                TokenType::Boolean
            } else {
                TokenType::String
            };
            push(&mut out, tt, line, off, end);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(line: &str, id: &str) -> Vec<(String, TokenType)> {
        let g = GenericLang::from_id(id).unwrap();
        scan_generic_line(line, g, &LineLexState::Normal)
            .0
            .into_iter()
            .map(|t| (t.text, t.token_type))
            .collect()
    }

    #[test]
    fn every_spec_has_unique_id_and_resolves() {
        let mut seen = HashSet::new();
        for (i, s) in SPECS.iter().enumerate() {
            assert!(seen.insert(s.id), "duplicate id {}", s.id);
            assert_eq!(GenericLang::from_id(s.id), Some(GenericLang(i as u8)));
        }
        assert!(SPECS.len() >= 40);
    }

    #[test]
    fn extensions_and_filenames_resolve() {
        assert_eq!(GenericLang::from_extension("go").unwrap().spec().id, "go");
        assert_eq!(GenericLang::from_extension("SQL").unwrap().spec().id, "sql");
        assert_eq!(GenericLang::from_filename("Dockerfile").unwrap().spec().id, "dockerfile");
        assert_eq!(GenericLang::from_filename("Makefile").unwrap().spec().id, "makefile");
        assert_eq!(GenericLang::from_filename("CMakeLists.txt").unwrap().spec().id, "cmake");
        assert_eq!(GenericLang::from_filename(".env.local").unwrap().spec().id, "dotenv");
    }

    #[test]
    fn go_distinguishes_control_declarations_types_literals() {
        let t = kinds("func main() { if x == nil { return } }", "go");
        let get = |w: &str| t.iter().find(|(s, _)| s == w).unwrap().1;
        assert_eq!(get("func"), TokenType::Keyword);
        assert_eq!(get("if"), TokenType::ControlFlow);
        assert_eq!(get("return"), TokenType::ControlFlow);
        assert_eq!(get("nil"), TokenType::Boolean);
        assert_eq!(get("main"), TokenType::Function);
    }

    #[test]
    fn css_sql_lua_zig_diff_dockerfile_highlight_non_empty() {
        for (line, id) in [
            (".btn { color: #fff; margin: 4px; }", "css"),
            ("SELECT id, name FROM users WHERE id = 1; -- note", "sql"),
            ("local function f() return nil end -- c", "lua"),
            ("pub fn main() !void { const x: u32 = 1; }", "zig"),
            ("+added line", "diff"),
            ("FROM rust:1 AS build # base", "dockerfile"),
            ("[section]", "ini"),
            ("2024-01-01 ERROR something", "log"),
        ] {
            assert!(!kinds(line, id).is_empty(), "{id} produced no tokens");
        }
        let css = kinds("color: red;", "css");
        assert_eq!(css[0].1, TokenType::Property);
        let sql = kinds("select * from t", "sql");
        assert_eq!(sql[0].1, TokenType::Keyword);
    }

    #[test]
    fn block_comments_span_lines() {
        let g = GenericLang::from_id("go").unwrap();
        let (_, st) = scan_generic_line("/* open", g, &LineLexState::Normal);
        assert!(matches!(st, LineLexState::BlockComment { .. }));
        let (toks, st2) = scan_generic_line("still */ x", g, &st);
        assert_eq!(toks[0].token_type, TokenType::Comment);
        assert_eq!(st2, LineLexState::Normal);
    }
}
