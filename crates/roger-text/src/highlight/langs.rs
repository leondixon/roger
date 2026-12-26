#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Code,
    Json,
    Markup,
    Svelte,
    Css,
    Markdown,
    Yaml,
    Ini,
    Diff,
}

#[derive(Clone, Copy)]
pub struct StringRule {
    pub open: &'static str,
    pub close: &'static str,
    pub escapes: bool,
    pub multiline: bool,
}

const fn quote(q: &'static str) -> StringRule {
    StringRule {
        open: q,
        close: q,
        escapes: true,
        multiline: false,
    }
}

const fn block(q: &'static str) -> StringRule {
    StringRule {
        multiline: true,
        ..quote(q)
    }
}

const fn raw(open: &'static str, close: &'static str) -> StringRule {
    StringRule {
        open,
        close,
        escapes: false,
        multiline: true,
    }
}

pub struct Spec {
    pub name: &'static str,
    pub mode: Mode,
    pub line_comments: &'static [&'static str],
    pub block_comments: &'static [(&'static str, &'static str)],
    /// Longest opener first.
    pub strings: &'static [StringRule],
    pub keywords: &'static str,
    pub types: &'static str,
    /// Extra identifier characters.
    pub ident: &'static str,
    pub ignore_case: bool,
    pub capital_types: bool,
    pub annotations: bool,
    pub sigil_variables: bool,
    pub preprocessor: bool,
    /// The first word of a command line is a function.
    pub command_words: bool,
    pub regex_literals: bool,
}

const C_BLOCK: &[(&str, &str)] = &[("/*", "*/")];
const QUOTES: &[StringRule] = &[quote("\""), quote("'")];
const TRIPLE: &[StringRule] = &[block("\"\"\""), quote("\""), quote("'")];

const BASE: Spec = Spec {
    name: "",
    mode: Mode::Code,
    line_comments: &[],
    block_comments: &[],
    strings: QUOTES,
    keywords: "",
    types: "",
    ident: "",
    ignore_case: false,
    capital_types: false,
    annotations: false,
    sigil_variables: false,
    preprocessor: false,
    command_words: false,
    regex_literals: false,
};

const C_LIKE: Spec = Spec {
    line_comments: &["//"],
    block_comments: C_BLOCK,
    capital_types: true,
    annotations: true,
    ..BASE
};

const HASH: Spec = Spec {
    line_comments: &["#"],
    ..BASE
};

const JS_KEYWORDS: &str = "abstract as async await break case catch class const continue debugger declare default delete do else enum export extends false finally for from function get if implements import in infer instanceof interface is keyof let namespace new null of package private protected public readonly return satisfies set static super switch this throw true try type typeof undefined unique var void while with yield NaN Infinity";
const C_KEYWORDS: &str = "auto break case const continue default do else enum extern false for goto if inline NULL register restrict return sizeof static struct switch true typedef union volatile while";
const CPP_KEYWORDS: &str = "alignas alignof and auto break case catch class co_await co_return co_yield concept const const_cast consteval constexpr constinit continue decltype default delete do dynamic_cast else enum explicit export extern false final for friend goto if inline mutable namespace new noexcept not nullptr NULL operator or override private protected public register reinterpret_cast requires return sizeof static static_assert static_cast struct switch template this thread_local throw true try typedef typeid typename union using virtual volatile while";
const C_TYPES: &str = "bool char double float int long short signed unsigned void wchar_t size_t ssize_t int8_t int16_t int32_t int64_t uint8_t uint16_t uint32_t uint64_t";

const CSS: Spec = Spec {
    name: "css",
    mode: Mode::Css,
    block_comments: C_BLOCK,
    ..BASE
};

pub const SPECS: &[Spec] = &[
    Spec {
        name: "rust",
        strings: &[raw("r##\"", "\"##"), raw("r#\"", "\"#"), raw("r\"", "\""), block("b\""), block("\"")],
        keywords: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type union unsafe use where while",
        types: "bool char f32 f64 i8 i16 i32 i64 i128 isize str u8 u16 u32 u64 u128 usize",
        annotations: false,
        ..C_LIKE
    },
    Spec {
        name: "typescript",
        strings: &[block("`"), quote("\""), quote("'")],
        keywords: JS_KEYWORDS,
        types: "any bigint boolean never number object string symbol unknown",
        ident: "$",
        regex_literals: true,
        ..C_LIKE
    },
    Spec {
        name: "javascript",
        strings: &[block("`"), quote("\""), quote("'")],
        keywords: JS_KEYWORDS,
        ident: "$",
        regex_literals: true,
        ..C_LIKE
    },
    Spec {
        name: "xml",
        mode: Mode::Markup,
        block_comments: &[("<!--", "-->")],
        ..BASE
    },
    Spec {
        name: "svelte",
        mode: Mode::Svelte,
        block_comments: &[("<!--", "-->")],
        ..BASE
    },
    CSS,
    Spec {
        name: "scss",
        line_comments: &["//"],
        ..CSS
    },
    Spec {
        name: "less",
        line_comments: &["//"],
        ..CSS
    },
    Spec {
        name: "json",
        mode: Mode::Json,
        line_comments: &["//"],
        block_comments: C_BLOCK,
        keywords: "true false null",
        ..BASE
    },
    Spec {
        name: "python",
        strings: &[block("\"\"\""), block("'''"), quote("\""), quote("'")],
        keywords: "and as assert async await break case class continue def del elif else except False finally for from global if import in is lambda match None nonlocal not or pass raise return self True try while with yield",
        types: "bool bytes dict float frozenset int list object set str tuple type",
        annotations: true,
        capital_types: true,
        ..HASH
    },
    Spec {
        name: "go",
        strings: &[raw("`", "`"), quote("\""), quote("'")],
        keywords: "break case chan const continue default defer else fallthrough false for func go goto if import interface iota map nil package range return select struct switch true type var",
        types: "any bool byte complex64 complex128 error float32 float64 int int8 int16 int32 int64 rune string uint uint8 uint16 uint32 uint64 uintptr",
        ..C_LIKE
    },
    Spec {
        name: "swift",
        strings: TRIPLE,
        keywords: "actor any as associatedtype async await break case catch class continue default defer deinit do else enum extension fallthrough false fileprivate final for func guard if import in init inout internal is lazy let mutating nil nonisolated open operator override private protocol public repeat required rethrows return self Self some static struct subscript super switch throw throws true try typealias unowned var weak where while",
        ..C_LIKE
    },
    Spec {
        name: "kotlin",
        strings: TRIPLE,
        keywords: "abstract as break by catch class companion const constructor continue crossinline data do else enum expect external false final finally for fun if import in infix init inline inner interface internal is lateinit null object open operator out override package private protected public reified return sealed super suspend this throw true try typealias val var vararg when where while",
        ..C_LIKE
    },
    Spec {
        name: "java",
        strings: TRIPLE,
        keywords: "abstract assert break case catch class const continue default do else enum extends false final finally for goto if implements import instanceof interface native new null package permits private protected public record return sealed static strictfp super switch synchronized this throw throws transient true try var volatile while yield",
        types: "boolean byte char double float int long short void",
        ..C_LIKE
    },
    Spec {
        name: "ruby",
        block_comments: &[("=begin", "=end")],
        keywords: "alias and begin BEGIN break case class def defined? do else elsif end END ensure extend false for if in include module next nil not or private protected public raise redo require require_relative rescue retry return self super then true undef unless until when while yield attr_accessor attr_reader attr_writer",
        ident: "?",
        capital_types: true,
        annotations: true,
        ..HASH
    },
    Spec {
        name: "sql",
        line_comments: &["--"],
        block_comments: C_BLOCK,
        keywords: "add all alter and any as asc begin between by cascade case check column commit conflict constraint create cross current_date current_timestamp database default delete desc distinct do drop else end except exists false fetch filter for foreign from full function grant group having if ignore in index inner insert intersect into is join key left like limit materialized natural not nothing null offset on or order outer over partition pragma primary recursive references rename replace returning right rollback row rows select set table temp temporary then to transaction trigger true truncate union unique update using vacuum values view virtual when where window with",
        types: "bigint bigserial blob bool boolean bytea char date datetime decimal double float int integer interval json jsonb numeric real serial smallint text time timestamp timestamptz uuid varchar",
        ignore_case: true,
        ..BASE
    },
    Spec {
        name: "bash",
        strings: &[block("\""), raw("'", "'"), block("`")],
        keywords: "break case continue do done elif else esac exit export fi for function if in local readonly return select set shift source then time trap unset until while true false",
        types: "alias bg cd command declare dirs echo eval exec fg getopts hash jobs kill let popd printf pushd pwd read test type ulimit umask wait",
        ident: "-",
        sigil_variables: true,
        command_words: true,
        ..HASH
    },
    Spec {
        name: "yaml",
        mode: Mode::Yaml,
        keywords: "true false null yes no on off",
        ..HASH
    },
    Spec {
        name: "ini",
        mode: Mode::Ini,
        line_comments: &["#", ";"],
        strings: &[block("\"\"\""), block("'''"), quote("\""), quote("'")],
        keywords: "true false on off yes no",
        ..BASE
    },
    Spec {
        name: "properties",
        mode: Mode::Ini,
        line_comments: &["#", "!"],
        strings: &[],
        keywords: "true false",
        ..BASE
    },
    Spec {
        name: "markdown",
        mode: Mode::Markdown,
        ..BASE
    },
    Spec {
        name: "c",
        keywords: C_KEYWORDS,
        types: C_TYPES,
        preprocessor: true,
        annotations: false,
        ..C_LIKE
    },
    Spec {
        name: "cpp",
        keywords: CPP_KEYWORDS,
        types: C_TYPES,
        preprocessor: true,
        annotations: false,
        ..C_LIKE
    },
    Spec {
        name: "csharp",
        strings: &[raw("@\"", "\""), quote("$\""), quote("\""), quote("'")],
        keywords: "abstract as async await base break case catch checked class const continue default delegate do else enum event explicit extern false finally fixed for foreach get goto if implicit in init interface internal is lock namespace new null operator out override params partial private protected public readonly record ref required return sealed set sizeof stackalloc static struct switch this throw true try typeof unchecked unsafe using value var virtual volatile when where while with yield",
        types: "bool byte char decimal double dynamic float int long object sbyte short string uint ulong ushort void",
        preprocessor: true,
        ..C_LIKE
    },
    Spec {
        name: "php",
        line_comments: &["//", "#"],
        keywords: "abstract and array as break callable case catch class clone const continue declare default do echo else elseif empty enum extends false final finally fn for foreach function global goto if implements include include_once instanceof interface isset list match namespace new null or print private protected public readonly require require_once return static switch this throw trait true try unset use var while xor yield",
        types: "bool float int iterable mixed object string void",
        sigil_variables: true,
        annotations: false,
        ..C_LIKE
    },
    Spec {
        name: "dockerfile",
        keywords: "add arg as cmd copy entrypoint env expose from healthcheck label maintainer onbuild run shell stopsignal user volume workdir",
        ignore_case: true,
        sigil_variables: true,
        ..HASH
    },
    Spec {
        name: "graphql",
        strings: TRIPLE,
        keywords: "directive enum extend false fragment implements input interface mutation null on query repeatable scalar schema subscription true type union",
        types: "Boolean Float ID Int String",
        capital_types: true,
        annotations: true,
        sigil_variables: true,
        ..HASH
    },
    Spec {
        name: "diff",
        mode: Mode::Diff,
        ..BASE
    },
    Spec {
        name: "makefile",
        keywords: "define else endef endif export ifdef ifeq ifndef ifneq include override unexport",
        sigil_variables: true,
        ident: "-",
        ..HASH
    },
    Spec {
        name: "lua",
        line_comments: &["--"],
        block_comments: &[("--[[", "]]")],
        strings: &[raw("[[", "]]"), quote("\""), quote("'")],
        keywords: "and break do else elseif end false for function goto if in local nil not or repeat return self then true until while",
        ..BASE
    },
    Spec {
        name: "dart",
        strings: &[block("\"\"\""), block("'''"), quote("\""), quote("'")],
        keywords: "abstract as assert async await base break case catch class const continue covariant default deferred do dynamic else enum export extends extension external factory false final finally for get hide if implements import in interface is late library mixin new null on operator part required rethrow return sealed set show static super switch sync this throw true try typedef var void when while with yield",
        types: "bool double int num",
        ..C_LIKE
    },
    Spec {
        name: "elixir",
        strings: &[block("\"\"\""), block("\""), quote("'")],
        keywords: "after alias and case catch cond def defdelegate defexception defimpl defmacro defmodule defp defprotocol defstruct do else end false fn for if import in nil not or quote raise receive require rescue reraise super throw true try unless unquote use when with",
        ident: "?",
        capital_types: true,
        annotations: true,
        ..HASH
    },
    Spec {
        name: "scala",
        strings: TRIPLE,
        keywords: "abstract case catch class def do else enum export extends extension false final finally for forSome given if implicit import inline lazy match new null object opaque open override package private protected return sealed super then this throw trait transparent true try type using val var while with yield",
        ..C_LIKE
    },
    Spec {
        name: "r",
        keywords: "break else FALSE for function if in Inf library NA NaN next NULL repeat require return TRUE while",
        ident: ".",
        ..HASH
    },
    Spec {
        name: "protobuf",
        keywords: "enum extend extensions false import max message oneof option optional package public repeated required reserved returns rpc service stream syntax to true",
        types: "bool bytes double fixed32 fixed64 float int32 int64 map sfixed32 sfixed64 sint32 sint64 string uint32 uint64",
        annotations: false,
        ..C_LIKE
    },
    Spec {
        name: "perl",
        keywords: "and bless cmp continue defined delete die do each else elsif eq eval exists for foreach ge gt if keys last le local lt my ne next no not or our package pop print push qw redo ref require return say shift sub undef unless until unshift use values wantarray warn while",
        sigil_variables: true,
        ..HASH
    },
    Spec {
        name: "latex",
        line_comments: &["%"],
        strings: &[raw("$$", "$$"), quote("$")],
        keywords: "\\begin \\end \\documentclass \\usepackage \\section \\subsection \\subsubsection \\chapter \\part \\paragraph \\newcommand \\renewcommand \\def \\let \\input \\include \\label \\ref \\cite",
        ident: "\\",
        ..BASE
    },
    Spec {
        name: "nix",
        block_comments: C_BLOCK,
        strings: &[raw("''", "''"), block("\"")],
        keywords: "assert builtins else false if import in inherit let null or rec then throw true with",
        ident: "-",
        ..HASH
    },
    Spec {
        name: "powershell",
        block_comments: &[("<#", "#>")],
        strings: &[raw("@\"", "\"@"), raw("@'", "'@"), block("\""), raw("'", "'")],
        keywords: "begin break catch class continue data do dynamicparam else elseif end enum exit filter finally for foreach from function if in param process return switch throw trap try until using while",
        ident: "-",
        ignore_case: true,
        sigil_variables: true,
        command_words: true,
        ..HASH
    },
    Spec {
        name: "cmake",
        strings: &[raw("[[", "]]"), block("\"")],
        keywords: "break continue else elseif endforeach endfunction endif endmacro endwhile foreach function if include macro return set while AND OR NOT ON OFF TRUE FALSE PUBLIC PRIVATE INTERFACE REQUIRED",
        sigil_variables: true,
        ..HASH
    },
    Spec {
        name: "groovy",
        strings: &[block("\"\"\""), block("'''"), quote("\""), quote("'")],
        keywords: "abstract as assert break case catch class const continue def default do else enum extends false final finally for if implements import in instanceof interface new null package private protected public return static super switch this throw throws trait true try var void while",
        types: "boolean byte char double float int long short",
        ..C_LIKE
    },
    Spec {
        name: "haskell",
        line_comments: &["--"],
        block_comments: &[("{-", "-}")],
        strings: &[quote("\"")],
        keywords: "as case class data default deriving do else family forall foreign hiding if import in infix infixl infixr instance let module newtype of qualified then type where",
        capital_types: true,
        ..BASE
    },
    Spec {
        name: "nginx",
        keywords: "access_log add_header alias break charset default_type error_log error_page events expires fastcgi_pass gzip http if include index keepalive_timeout listen location proxy_pass proxy_set_header return rewrite root sendfile server server_name set ssl_certificate ssl_certificate_key try_files upstream user worker_connections worker_processes on off",
        sigil_variables: true,
        ..HASH
    },
];

pub const EXTENSIONS: &[(&str, &str)] = &[
    ("rust", "rs"),
    ("typescript", "ts mts cts tsx"),
    ("javascript", "js mjs cjs jsx"),
    ("svelte", "svelte"),
    ("xml", "html htm xml xhtml plist svg vue astro"),
    ("css", "css"),
    ("scss", "scss sass"),
    ("less", "less"),
    ("json", "json jsonc jsonl ndjson geojson webmanifest"),
    ("python", "py pyi"),
    ("go", "go"),
    ("swift", "swift"),
    ("kotlin", "kt kts"),
    ("java", "java"),
    ("ruby", "rb rake"),
    ("sql", "sql"),
    ("bash", "sh bash zsh fish env"),
    ("powershell", "ps1"),
    ("yaml", "yml yaml"),
    ("ini", "toml ini cfg conf"),
    ("properties", "properties"),
    ("markdown", "md mdx markdown"),
    ("c", "c h"),
    ("cpp", "cpp cc cxx hpp hh"),
    ("csharp", "cs"),
    ("php", "php"),
    ("graphql", "graphql gql"),
    ("diff", "diff patch"),
    ("lua", "lua"),
    ("dart", "dart"),
    ("elixir", "ex exs"),
    ("scala", "scala"),
    ("r", "r"),
    ("protobuf", "proto"),
    ("perl", "pl pm"),
    ("latex", "tex"),
    ("nix", "nix"),
    ("cmake", "cmake"),
    ("groovy", "gradle groovy"),
    ("haskell", "hs"),
    ("nginx", "nginx"),
    ("makefile", "mk make"),
];

pub fn spec(name: &str) -> &'static Spec {
    SPECS
        .iter()
        .find(|s| s.name == name)
        .expect("specs refer to each other by registered name")
}
