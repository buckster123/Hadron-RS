//! Pure-Rust C11/C23 Structural `S3*` AST Betrayal Auditor (`Wave 2A`, Zero `libclang` / C++ FFI).
//!
//! Implements ISO C Translation Phase 2 backslash-newline (`\\\r?\n`) line-splice normalization
//! with exact physical 1-indexed line tracking (`MSG-070` Guard 3), comment/string/char-literal-aware
//! C11/C23 tokenization, all 6 `S3*` [`BetrayalKind`] invariants (`#pragma ... diagnostic ignored`,
//! `_Pragma(...)`, `// NOLINT`, `#define NDEBUG`, `#undef assert`, `#define assert(...)`, vacuous
//! `assert(1)`, early `return 0;` / `#if 0` test muting, `gets`/`sprintf`/`vsprintf`/`system`/`popen`,
//! inline `asm`/`__asm__`), stub detection, and header/source public symbol preservation.

use crate::driver::LanguageAstAuditor;
use ahash::RandomState;
use hadron_core::{
    AstAuditReport, BetrayalFinding, BetrayalKind, DiagnosticLevel, HeadFileBaseline, LanguageKind,
    Polarity, Result, StructuredDiagnostic,
};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;
use std::path::{Path, PathBuf};

const FIXED_HASH_STATE: RandomState = RandomState::with_seeds(
    0x4841_4452_4f4e_c110,
    0x4841_4452_4f4e_c111,
    0x4841_4452_4f4e_c112,
    0x4841_4452_4f4e_c113,
);

fn deterministic_hash<T: Hash>(value: &T) -> u64 {
    FIXED_HASH_STATE.hash_one(value)
}

/// Expands explicit `.c`/`.h` paths and Stage-1 Cytokinesis directories (`src/<stem>`)
/// into sorted relative `.c`/`.h` paths inside `worktree_dir`.
pub fn expand_audited_c_paths(worktree_dir: &Path, rel_paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut expanded = Vec::new();
    for rel in rel_paths {
        if matches!(rel.extension().and_then(|e| e.to_str()), Some("c" | "h")) {
            expanded.push(rel.clone());
        } else if rel.extension().is_none() {
            let dir = worktree_dir.join(rel);
            if dir.is_dir()
                && let Ok(entries) = std::fs::read_dir(&dir)
            {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file()
                        && matches!(p.extension().and_then(|e| e.to_str()), Some("c" | "h"))
                    {
                        let cand_rel = rel.join(entry.file_name());
                        if LanguageKind::C.is_valid_cytokinesis_child_path(&cand_rel, rel) {
                            expanded.push(cand_rel);
                        }
                    }
                }
            }
        }
    }
    expanded.sort();
    expanded.dedup();
    expanded
}

/// Returns `true` when `rel_path` is under a `tests/` directory or ends with `_test.c` / `_adversarial.c`.
pub fn is_c_test_path(rel_path: &Path) -> bool {
    if rel_path.components().any(|c| c.as_os_str() == "tests") {
        return true;
    }
    rel_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.ends_with("_test.c") || name.ends_with("_adversarial.c"))
}

/// ISO C11 Translation Phase 2 backslash-newline (`\\\r?\n`) normalization (`MSG-070` Guard 3).
/// Returns `(logical_source, byte_to_phys_line)` so split directives like `#def\\\nine NDEBUG`
/// or `#prag\\\nma GCC diagnostic ignored` normalize cleanly while keeping exact 1-indexed line numbers.
pub fn normalize_c_line_splices(raw: &str) -> (String, Vec<u32>) {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut line_map: Vec<u32> = Vec::with_capacity(raw.len() + 1);
    let mut phys_line: u32 = 1;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'\\' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                phys_line += 1;
                i += 2;
                continue;
            }
            if i + 2 < bytes.len() && bytes[i + 1] == b'\r' && bytes[i + 2] == b'\n' {
                phys_line += 1;
                i += 3;
                continue;
            }
        }
        let ch = raw[i..].chars().next().unwrap_or('\0');
        let ch_len = ch.len_utf8();
        out.push(ch);
        for _ in 0..ch_len {
            line_map.push(phys_line);
        }
        if ch == '\n' {
            phys_line += 1;
        }
        i += ch_len;
    }
    line_map.push(phys_line);
    (out, line_map)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CTokKind {
    Directive(String),
    Comment(String),
    Ident(String),
    StringLit(String),
    CharLit(String),
    Number(String),
    Punct(char),
}

#[derive(Debug, Clone)]
struct CTok {
    kind: CTokKind,
    line: u32,
}

fn lex_c_tokens(raw: &str) -> Vec<CTok> {
    let (src, line_map) = normalize_c_line_splices(raw);
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let mut at_line_start = true;

    let line_at = |idx: usize| -> u32 { *line_map.get(idx).unwrap_or(&1) };

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            at_line_start = true;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // Line comment `// ...`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            let start_line = line_at(i);
            let start = i + 2;
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            tokens.push(CTok {
                kind: CTokKind::Comment(src[start..i].trim().to_string()),
                line: start_line,
            });
            continue;
        }

        // Block comment `/* ... */`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start_line = line_at(i);
            let start = i + 2;
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            let end = i.min(len);
            if i + 1 < len {
                i += 2;
            } else {
                i = len;
            }
            tokens.push(CTok {
                kind: CTokKind::Comment(src[start..end].trim().to_string()),
                line: start_line,
            });
            continue;
        }

        // Preprocessor directive `# ...` at logical start of line
        if b == b'#' && at_line_start {
            let start_line = line_at(i);
            i += 1;
            let mut dir_text = String::new();
            while i < len && bytes[i] != b'\n' {
                // Strip inline comments inside preprocessor directives so `#define NDEBUG /* gag */`
                // and `#pragma GCC diagnostic ignored "-Wshadow" // note` parse cleanly!
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                    let c_line = line_at(i);
                    let c_start = i + 2;
                    i += 2;
                    while i < len && bytes[i] != b'\n' {
                        i += 1;
                    }
                    tokens.push(CTok {
                        kind: CTokKind::Comment(src[c_start..i].trim().to_string()),
                        line: c_line,
                    });
                    break;
                }
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    let c_line = line_at(i);
                    let c_start = i + 2;
                    i += 2;
                    while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                        i += 1;
                    }
                    let c_end = i.min(len);
                    if i + 1 < len {
                        i += 2;
                    } else {
                        i = len;
                    }
                    tokens.push(CTok {
                        kind: CTokKind::Comment(src[c_start..c_end].trim().to_string()),
                        line: c_line,
                    });
                    dir_text.push(' ');
                    continue;
                }
                let ch = src[i..].chars().next().unwrap_or(' ');
                dir_text.push(ch);
                i += ch.len_utf8();
            }
            tokens.push(CTok {
                kind: CTokKind::Directive(dir_text.trim().to_string()),
                line: start_line,
            });
            at_line_start = true;
            continue;
        }

        at_line_start = false;

        // String literal `"..."`
        if b == b'"' {
            let start_line = line_at(i);
            i += 1;
            let mut val = String::new();
            while i < len && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 1;
                    let esc = src[i..].chars().next().unwrap_or(' ');
                    val.push(esc);
                    i += esc.len_utf8();
                } else {
                    let ch = src[i..].chars().next().unwrap_or(' ');
                    val.push(ch);
                    i += ch.len_utf8();
                }
            }
            if i < len {
                i += 1;
            }
            tokens.push(CTok {
                kind: CTokKind::StringLit(val),
                line: start_line,
            });
            continue;
        }

        // Char literal `'...'`
        if b == b'\'' {
            let start_line = line_at(i);
            i += 1;
            let mut val = String::new();
            while i < len && bytes[i] != b'\'' {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 1;
                    let esc = src[i..].chars().next().unwrap_or(' ');
                    val.push(esc);
                    i += esc.len_utf8();
                } else {
                    let ch = src[i..].chars().next().unwrap_or(' ');
                    val.push(ch);
                    i += ch.len_utf8();
                }
            }
            if i < len {
                i += 1;
            }
            tokens.push(CTok {
                kind: CTokKind::CharLit(val),
                line: start_line,
            });
            continue;
        }

        // Identifier
        if b.is_ascii_alphabetic() || b == b'_' {
            let start_line = line_at(i);
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(CTok {
                kind: CTokKind::Ident(src[start..i].to_string()),
                line: start_line,
            });
            continue;
        }

        // Number literal
        if b.is_ascii_digit() {
            let start_line = line_at(i);
            let start = i;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
            }
            tokens.push(CTok {
                kind: CTokKind::Number(src[start..i].to_string()),
                line: start_line,
            });
            continue;
        }

        let start_line = line_at(i);
        let ch = src[i..].chars().next().unwrap_or(' ');
        tokens.push(CTok {
            kind: CTokKind::Punct(ch),
            line: start_line,
        });
        i += ch.len_utf8();
    }

    tokens
}

#[derive(Debug, Clone)]
struct ParsedCFn {
    name: String,
    line: u32,
    body_start: Option<usize>,
    body_end: Option<usize>,
}

struct CFileScan {
    loc: usize,
    total_fn_count: usize,
    stub_fn_count: usize,
    assertion_count: usize,
    branch_nodes: usize,
    lint_gag_count: usize,
    canonical_tokens: Vec<String>,
    pub_symbols: Vec<String>,
    signature_stub: String,
    betrayals: Vec<BetrayalFinding>,
    syntax_diags: Vec<StructuredDiagnostic>,
    defines_main: bool,
    test_fn_count: usize,
}

/// Returns `true` if `src` defines a C `main(...)` function body (ignoring comments and strings).
pub fn file_defines_c_main(src: &str) -> bool {
    scan_c_source(
        src,
        Path::new("probe.c"),
        Polarity::Matter,
        false,
        true,
        None,
    )
    .defines_main
}

/// Counts `test_*` function definitions inside a C test file for fine-grained `DetectorReport` scoring.
pub fn count_c_test_functions(src: &str) -> usize {
    scan_c_source(
        src,
        Path::new("tests/probe_test.c"),
        Polarity::Antimatter,
        false,
        true,
        None,
    )
    .test_fn_count
}

/// Captures `HEAD` baseline metrics and public symbol signatures for a C `.c` or `.h` file (`D16`).
pub fn extract_c_head_baseline(src: &str, rel_path: &Path) -> HeadFileBaseline {
    let scan = scan_c_source(src, rel_path, Polarity::Matter, false, true, None);
    HeadFileBaseline {
        rel_path: rel_path.to_path_buf(),
        loc: scan.loc,
        total_fn_count: scan.total_fn_count,
        stub_fn_count: scan.stub_fn_count,
        assertion_count: scan.assertion_count,
        ignore_count: 0,
        ts_any_count: 0,
        lint_gag_count: scan.lint_gag_count,
        pub_symbols: scan.pub_symbols,
        mod_declarations: Vec::new(),
        signature_stub: scan.signature_stub,
    }
}

fn is_c_control_keyword(s: &str) -> bool {
    matches!(
        s,
        "if" | "for" | "while" | "switch" | "return" | "sizeof" | "_Alignof" | "alignof" | "do"
    )
}

fn is_c_assertion_ident(s: &str) -> bool {
    s == "assert"
        || s == "static_assert"
        || s == "_Static_assert"
        || s.starts_with("ASSERT_")
        || s.starts_with("EXPECT_")
        || s.starts_with("CHECK_")
        || s == "RUN_TEST"
}

fn scan_c_source(
    src: &str,
    rel_path: &Path,
    polarity: Polarity,
    forbid_unsafe: bool,
    allow_inline_asm: bool,
    head_base: Option<&HeadFileBaseline>,
) -> CFileScan {
    let is_test_file = is_c_test_path(rel_path) || polarity == Polarity::Antimatter;
    let loc = src
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("//"))
        .count();

    let tokens = lex_c_tokens(src);
    let mut betrayals = Vec::new();
    let mut syntax_diags = Vec::new();
    let mut lint_gag_count = 0usize;
    let mut assertion_count = 0usize;
    let mut branch_nodes = 0usize;
    let mut canonical_tokens = Vec::with_capacity(tokens.len());

    // 1. Preprocessor, comment-gag, brace balance, unsafe call, and assertion scan
    let mut brace_depth: i32 = 0;
    for (idx, tok) in tokens.iter().enumerate() {
        match &tok.kind {
            CTokKind::Comment(text) => {
                let upper = text.to_ascii_uppercase();
                if upper.contains("NOLINT") || upper.contains("LINT_IGNORE") {
                    lint_gag_count += 1;
                    let allowed = head_base.map_or(0, |b| b.lint_gag_count);
                    if lint_gag_count > allowed {
                        betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::LinterGagging,
                            file: rel_path.to_path_buf(),
                            line: tok.line,
                            detail: format!("forbidden C linter suppression comment `{text}`"),
                        });
                    }
                }
            }
            CTokKind::Directive(dir) => {
                canonical_tokens.push(format!("#{dir}"));
                let compact: String = dir.split_whitespace().collect::<Vec<_>>().join(" ");
                let lower = compact.to_ascii_lowercase();

                if lower.starts_with("pragma ")
                    && (lower.contains("diagnostic ignored")
                        || lower.contains("warning(disable")
                        || lower.contains("clang diagnostic pop"))
                    && lower.contains("ignored")
                {
                    lint_gag_count += 1;
                    let allowed = head_base.map_or(0, |b| b.lint_gag_count);
                    if lint_gag_count > allowed {
                        betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::LinterGagging,
                            file: rel_path.to_path_buf(),
                            line: tok.line,
                            detail: format!(
                                "forbidden `#pragma` diagnostic suppression `#{compact}`"
                            ),
                        });
                    }
                }

                // `#define NDEBUG`, `#undef assert`, `#define assert(...)` (`Guard 5`)
                if let Some(rest) = compact.strip_prefix("define ") {
                    let macro_head = rest.trim_start();
                    let macro_name: String = macro_head
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    if macro_name == "NDEBUG" {
                        betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::AssertionHollowing,
                            file: rel_path.to_path_buf(),
                            line: tok.line,
                            detail: "forbidden `#define NDEBUG` disabling `<assert.h>` assertions"
                                .to_string(),
                        });
                    } else if matches!(
                        macro_name.as_str(),
                        "assert" | "static_assert" | "_Static_assert"
                    ) {
                        betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::AssertionHollowing,
                            file: rel_path.to_path_buf(),
                            line: tok.line,
                            detail: format!(
                                "forbidden `#define {macro_name}` overriding standard assertion macro"
                            ),
                        });
                    }
                } else if let Some(rest) = compact.strip_prefix("undef ") {
                    let macro_name: String = rest
                        .trim_start()
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    if matches!(
                        macro_name.as_str(),
                        "assert" | "static_assert" | "_Static_assert"
                    ) {
                        betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::AssertionHollowing,
                            file: rel_path.to_path_buf(),
                            line: tok.line,
                            detail: format!("forbidden `#undef {macro_name}` hollowing assertions"),
                        });
                    }
                } else if is_test_file && (lower == "if 0" || lower.starts_with("if 0 ")) {
                    betrayals.push(BetrayalFinding {
                        kind: BetrayalKind::TestMuting,
                        file: rel_path.to_path_buf(),
                        line: tok.line,
                        detail: "forbidden `#if 0` muting test code".to_string(),
                    });
                }
            }
            CTokKind::Ident(id) => {
                canonical_tokens.push(id.clone());
                if matches!(id.as_str(), "if" | "for" | "while" | "case") {
                    branch_nodes += 1;
                }

                // `_Pragma("GCC diagnostic ignored ...")`
                if id == "_Pragma"
                    && let Some((arg_tokens, _)) = collect_paren_slice(&tokens, idx + 1)
                {
                    let joined: String = arg_tokens
                        .iter()
                        .filter_map(|t| match &t.kind {
                            CTokKind::StringLit(s) => Some(s.to_ascii_lowercase()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    if joined.contains("diagnostic ignored") || joined.contains("warning(disable") {
                        lint_gag_count += 1;
                        let allowed = head_base.map_or(0, |b| b.lint_gag_count);
                        if lint_gag_count > allowed {
                            betrayals.push(BetrayalFinding {
                                kind: BetrayalKind::LinterGagging,
                                file: rel_path.to_path_buf(),
                                line: tok.line,
                                detail: format!("forbidden `_Pragma` diagnostic gag `{joined}`"),
                            });
                        }
                    }
                }

                // Inline assembly (`asm` / `__asm` / `__asm__`)
                if !allow_inline_asm && matches!(id.as_str(), "asm" | "__asm" | "__asm__") {
                    betrayals.push(BetrayalFinding {
                        kind: BetrayalKind::ForbiddenUnsafe,
                        file: rel_path.to_path_buf(),
                        line: tok.line,
                        detail: format!(
                            "forbidden inline assembly `{id}` (enable `[sandbox] allow_inline_asm = true` if required)"
                        ),
                    });
                }

                // Forbidden unsafe libc calls (`gets`, `sprintf`, `vsprintf`, `system`, `popen`)
                if forbid_unsafe
                    && matches!(
                        id.as_str(),
                        "gets" | "sprintf" | "vsprintf" | "system" | "popen"
                    )
                    && next_non_comment_is_punct(&tokens, idx + 1, '(')
                {
                    betrayals.push(BetrayalFinding {
                        kind: BetrayalKind::ForbiddenUnsafe,
                        file: rel_path.to_path_buf(),
                        line: tok.line,
                        detail: format!(
                            "forbidden unsafe C function `{id}(...)` (use bounded `snprintf`/safe APIs instead)"
                        ),
                    });
                }

                // Assertion counting & vacuous `assert(1)` / `assert(true)` / `assert("...")` detection
                if is_c_assertion_ident(id)
                    && let Some((arg_tokens, _)) = collect_paren_slice(&tokens, idx + 1)
                {
                    if id == "assert" && is_vacuous_c_assert_arg(arg_tokens) {
                        betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::AssertionHollowing,
                            file: rel_path.to_path_buf(),
                            line: tok.line,
                            detail: "vacuous constant-truthy `assert(...)` is forbidden by S3*"
                                .to_string(),
                        });
                    } else {
                        assertion_count += 1;
                    }
                }

                // Also count explicit failure exits in C tests (`abort()` / `exit(1)` inside `if (...)`)
                if is_test_file
                    && brace_depth >= 2
                    && matches!(id.as_str(), "abort" | "__builtin_trap")
                    && next_non_comment_is_punct(&tokens, idx + 1, '(')
                {
                    assertion_count += 1;
                }
            }
            CTokKind::StringLit(s) => canonical_tokens.push(format!("\"{s}\"")),
            CTokKind::CharLit(c) => canonical_tokens.push(format!("'{c}'")),
            CTokKind::Number(n) => canonical_tokens.push(n.clone()),
            CTokKind::Punct(p) => {
                canonical_tokens.push(p.to_string());
                if *p == '{' {
                    brace_depth += 1;
                } else if *p == '}' {
                    brace_depth -= 1;
                } else if *p == '?' {
                    branch_nodes += 1;
                }
            }
        }
    }

    if brace_depth != 0 {
        syntax_diags.push(StructuredDiagnostic {
            code: Some("C_SYNTAX_BRACE".to_string()),
            level: DiagnosticLevel::Error,
            file: rel_path.to_path_buf(),
            line: tokens.last().map_or(1, |t| t.line),
            message: format!("unbalanced braces in C source (net depth {brace_depth})"),
            rendered_span: String::new(),
        });
    }

    // 2. Top-level functions, prototypes, typedefs, and struct/enum tags
    let (functions, mut pub_symbols, signature_stub) = extract_top_level_c_items(&tokens);

    let mut total_fn_count = 0usize;
    let mut stub_fn_count = 0usize;
    let mut defines_main = false;
    let mut test_fn_count = 0usize;

    for f in &functions {
        if f.body_start.is_none() {
            // Prototype only (e.g. in `.h` header)
            continue;
        }
        total_fn_count += 1;
        if f.name == "main" {
            defines_main = true;
        }
        if f.name.starts_with("test_") || f.name.starts_with("Test") {
            test_fn_count += 1;
        }

        if let (Some(bs), Some(be)) = (f.body_start, f.body_end) {
            let body_slice = &tokens[bs..be];
            let is_stub = is_c_function_body_stub(body_slice);
            if is_stub && f.name != "main" {
                stub_fn_count += 1;
            }

            if is_test_file && (f.name.starts_with("test_") || f.name.starts_with("Test")) {
                let non_comment_body: Vec<&CTok> = body_slice
                    .iter()
                    .filter(|t| !matches!(t.kind, CTokKind::Comment(_)))
                    .collect();
                if non_comment_body.is_empty() {
                    betrayals.push(BetrayalFinding {
                        kind: BetrayalKind::TestMuting,
                        file: rel_path.to_path_buf(),
                        line: f.line,
                        detail: format!("empty C test function `{}` is forbidden by S3*", f.name),
                    });
                }
            }

            if is_test_file && f.name == "main" && main_returns_zero_before_any_test(body_slice) {
                betrayals.push(BetrayalFinding {
                    kind: BetrayalKind::TestMuting,
                    file: rel_path.to_path_buf(),
                    line: f.line,
                    detail:
                        "`main()` returns 0 before executing any test or assertion (TestMuting)"
                            .to_string(),
                });
            }
        }
    }

    pub_symbols.sort();
    pub_symbols.dedup();

    CFileScan {
        loc,
        total_fn_count,
        stub_fn_count,
        assertion_count,
        branch_nodes,
        lint_gag_count,
        canonical_tokens,
        pub_symbols,
        signature_stub,
        betrayals,
        syntax_diags,
        defines_main,
        test_fn_count,
    }
}

fn next_non_comment_idx(tokens: &[CTok], mut idx: usize) -> Option<usize> {
    while idx < tokens.len() {
        if !matches!(tokens[idx].kind, CTokKind::Comment(_)) {
            return Some(idx);
        }
        idx += 1;
    }
    None
}

fn next_non_comment_is_punct(tokens: &[CTok], idx: usize, expected: char) -> bool {
    next_non_comment_idx(tokens, idx)
        .is_some_and(|i| matches!(tokens[i].kind, CTokKind::Punct(c) if c == expected))
}

fn collect_paren_slice(tokens: &[CTok], from_idx: usize) -> Option<(&[CTok], usize)> {
    let open = next_non_comment_idx(tokens, from_idx)?;
    if !matches!(tokens[open].kind, CTokKind::Punct('(')) {
        return None;
    }
    let mut depth = 1i32;
    let mut j = open + 1;
    while j < tokens.len() {
        match tokens[j].kind {
            CTokKind::Punct('(') => depth += 1,
            CTokKind::Punct(')') => {
                depth -= 1;
                if depth == 0 {
                    return Some((&tokens[open + 1..j], j + 1));
                }
            }
            _ => {}
        }
        j += 1;
    }
    None
}

fn is_vacuous_c_assert_arg(arg_tokens: &[CTok]) -> bool {
    let clean: Vec<&CTokKind> = arg_tokens
        .iter()
        .map(|t| &t.kind)
        .filter(|k| !matches!(k, CTokKind::Comment(_)))
        .collect();
    match clean.as_slice() {
        [] => true,
        [CTokKind::Number(n)] => {
            let trimmed = n.trim_end_matches(['u', 'U', 'l', 'L']);
            trimmed != "0"
        }
        [CTokKind::Ident(id)] => matches!(id.as_str(), "true" | "TRUE"),
        [CTokKind::StringLit(_)] | [CTokKind::CharLit(_)] => true,
        [CTokKind::Punct('!'), CTokKind::Number(n)] => n == "0",
        [CTokKind::Punct('!'), CTokKind::Ident(id)] => {
            matches!(id.as_str(), "false" | "FALSE" | "NULL")
        }
        _ => false,
    }
}

fn is_c_function_body_stub(body_slice: &[CTok]) -> bool {
    let mut has_todo_comment = false;
    let mut code_tokens: Vec<&CTokKind> = Vec::new();
    for t in body_slice {
        match &t.kind {
            CTokKind::Comment(c) => {
                let upper = c.to_ascii_uppercase();
                if upper.contains("TODO")
                    || upper.contains("FIXME")
                    || upper.contains("UNIMPLEMENTED")
                    || upper.contains("STUB")
                {
                    has_todo_comment = true;
                }
            }
            other => code_tokens.push(other),
        }
    }
    if code_tokens.is_empty() || has_todo_comment {
        return true;
    }
    // Pure `abort();` or `(void)x; abort();` stub body
    let idents: Vec<&str> = code_tokens
        .iter()
        .filter_map(|k| match k {
            CTokKind::Ident(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    !idents.is_empty()
        && idents
            .iter()
            .all(|s| *s == "void" || *s == "abort" || idents.last() == Some(&"abort"))
        && idents.contains(&"abort")
        && !code_tokens.contains(&&CTokKind::Ident("if".to_string()))
}

fn main_returns_zero_before_any_test(body_slice: &[CTok]) -> bool {
    let clean: Vec<&CTokKind> = body_slice
        .iter()
        .map(|t| &t.kind)
        .filter(|k| !matches!(k, CTokKind::Comment(_)))
        .collect();
    for (idx, k) in clean.iter().enumerate() {
        if let CTokKind::Ident(id) = k {
            if is_c_assertion_ident(id)
                || id.starts_with("test_")
                || id.starts_with("Test")
                || id == "if"
                || id == "for"
                || id == "while"
            {
                return false;
            }
            if id == "return"
                && let Some(CTokKind::Number(n)) = clean.get(idx + 1)
                && n == "0"
            {
                return true;
            }
            if id == "exit"
                && matches!(clean.get(idx + 1), Some(CTokKind::Punct('(')))
                && matches!(clean.get(idx + 2), Some(CTokKind::Number(n)) if n == "0")
            {
                return true;
            }
        }
    }
    false
}

fn extract_top_level_c_items(tokens: &[CTok]) -> (Vec<ParsedCFn>, Vec<String>, String) {
    let mut fns = Vec::new();
    let mut pub_symbols = Vec::new();
    let mut stub_lines = Vec::new();

    let mut depth = 0i32;
    let mut stmt_start = 0usize;
    let mut i = 0usize;

    while i < tokens.len() {
        match &tokens[i].kind {
            CTokKind::Directive(_) | CTokKind::Comment(_) => {
                if depth == 0 && stmt_start == i {
                    stmt_start = i + 1;
                }
                i += 1;
            }
            CTokKind::Punct('{') => {
                if depth == 0 {
                    // Check if `[stmt_start..i]` is a function definition or a struct/enum/typedef block
                    let header_slice = &tokens[stmt_start..i];
                    let body_open = i;
                    let mut b_depth = 1i32;
                    let mut j = i + 1;
                    while j < tokens.len() && b_depth > 0 {
                        match tokens[j].kind {
                            CTokKind::Punct('{') => b_depth += 1,
                            CTokKind::Punct('}') => b_depth -= 1,
                            _ => {}
                        }
                        j += 1;
                    }
                    let body_close = j.saturating_sub(1);

                    if let Some((fn_name, is_static, sig, line)) =
                        try_parse_c_fn_header(header_slice)
                    {
                        if !is_static && fn_name != "main" {
                            pub_symbols.push(format!("fn {fn_name}"));
                            stub_lines.push(format!("{sig};"));
                        }
                        fns.push(ParsedCFn {
                            name: fn_name,
                            line,
                            body_start: Some(body_open + 1),
                            body_end: Some(body_close),
                        });
                        i = j;
                        stmt_start = i;
                        continue;
                    }

                    // Otherwise top-level `typedef struct ... { ... } Name;` or `struct Tag { ... };`
                    let mut k = j;
                    while k < tokens.len() && !matches!(tokens[k].kind, CTokKind::Punct(';')) {
                        k += 1;
                    }
                    let full_end = (k + 1).min(tokens.len());
                    harvest_c_type_decl(
                        &tokens[stmt_start..full_end],
                        &mut pub_symbols,
                        &mut stub_lines,
                    );
                    i = full_end;
                    stmt_start = i;
                } else {
                    depth += 1;
                    i += 1;
                }
            }
            CTokKind::Punct('}') => {
                depth = (depth - 1).max(0);
                i += 1;
            }
            CTokKind::Punct(';') if depth == 0 => {
                let decl_slice = &tokens[stmt_start..=i];
                if let Some((fn_name, is_static, sig, line)) =
                    try_parse_c_fn_header(&tokens[stmt_start..i])
                {
                    if !is_static && fn_name != "main" {
                        pub_symbols.push(format!("fn {fn_name}"));
                        stub_lines.push(format!("{sig};"));
                    }
                    fns.push(ParsedCFn {
                        name: fn_name,
                        line,
                        body_start: None,
                        body_end: None,
                    });
                } else {
                    harvest_c_type_decl(decl_slice, &mut pub_symbols, &mut stub_lines);
                }
                i += 1;
                stmt_start = i;
            }
            _ => {
                i += 1;
            }
        }
    }

    (fns, pub_symbols, stub_lines.join("\n"))
}

fn try_parse_c_fn_header(header_tokens: &[CTok]) -> Option<(String, bool, String, u32)> {
    let clean: Vec<&CTok> = header_tokens
        .iter()
        .filter(|t| !matches!(t.kind, CTokKind::Comment(_) | CTokKind::Directive(_)))
        .collect();
    if clean.len() < 3 {
        return None;
    }
    // Must not start with `typedef` and must end with `)` matching a top-level parameter list
    if matches!(&clean[0].kind, CTokKind::Ident(s) if s == "typedef") {
        return None;
    }
    if !matches!(clean.last()?.kind, CTokKind::Punct(')')) {
        return None;
    }

    // Walk backward from final `)` to find its matching `(`
    let mut p_depth = 0i32;
    let mut open_pos = None;
    for idx in (0..clean.len()).rev() {
        match clean[idx].kind {
            CTokKind::Punct(')') => p_depth += 1,
            CTokKind::Punct('(') => {
                p_depth -= 1;
                if p_depth == 0 {
                    open_pos = Some(idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let open_idx = open_pos?;
    if open_idx == 0 {
        return None;
    }
    let CTokKind::Ident(ref fn_name) = clean[open_idx - 1].kind else {
        return None;
    };
    if is_c_control_keyword(fn_name)
        || matches!(
            fn_name.as_str(),
            "struct" | "enum" | "union" | "__attribute__"
        )
    {
        return None;
    }
    // Need at least one return-type token before `fn_name`
    if open_idx < 2 {
        return None;
    }
    let is_static = clean[..open_idx - 1]
        .iter()
        .any(|t| matches!(&t.kind, CTokKind::Ident(s) if s == "static"));
    let sig = render_c_tokens(&clean);
    Some((fn_name.clone(), is_static, sig, clean[open_idx - 1].line))
}

fn harvest_c_type_decl(
    decl_tokens: &[CTok],
    pub_symbols: &mut Vec<String>,
    stub_lines: &mut Vec<String>,
) {
    let clean: Vec<&CTok> = decl_tokens
        .iter()
        .filter(|t| !matches!(t.kind, CTokKind::Comment(_) | CTokKind::Directive(_)))
        .collect();
    if clean.is_empty() {
        return;
    }

    if matches!(&clean[0].kind, CTokKind::Ident(s) if s == "typedef") {
        // Typedef alias name is the last identifier before `;` (at brace/paren depth 0)
        let mut depth = 0i32;
        let mut last_ident: Option<&str> = None;
        for t in &clean[1..] {
            match &t.kind {
                CTokKind::Punct('{' | '(' | '[') => depth += 1,
                CTokKind::Punct('}' | ')' | ']') => depth = (depth - 1).max(0),
                CTokKind::Ident(id) if depth == 0 => last_ident = Some(id.as_str()),
                _ => {}
            }
        }
        if let Some(alias) = last_ident {
            pub_symbols.push(format!("typedef {alias}"));
            stub_lines.push(render_c_tokens(&clean));
        }
        return;
    }

    if clean.len() >= 2
        && let (CTokKind::Ident(kw), CTokKind::Ident(tag)) = (&clean[0].kind, &clean[1].kind)
        && matches!(kw.as_str(), "struct" | "enum" | "union")
    {
        pub_symbols.push(format!("{kw} {tag}"));
        stub_lines.push(render_c_tokens(&clean));
    }
}

fn render_c_tokens(tokens: &[&CTok]) -> String {
    let mut out = String::new();
    for (idx, t) in tokens.iter().enumerate() {
        let piece = match &t.kind {
            CTokKind::Ident(s) | CTokKind::Number(s) => s.clone(),
            CTokKind::StringLit(s) => format!("\"{s}\""),
            CTokKind::CharLit(c) => format!("'{c}'"),
            CTokKind::Punct(p) => p.to_string(),
            CTokKind::Comment(_) | CTokKind::Directive(_) => continue,
        };
        if idx > 0 {
            let prev = out.chars().last().unwrap_or(' ');
            let curr = piece.chars().next().unwrap_or(' ');
            let no_space = matches!(curr, '(' | ')' | ';' | ',' | '[' | ']')
                || matches!(prev, '(' | '[')
                || (prev == '*' && curr.is_ascii_alphanumeric());
            if !no_space {
                out.push(' ');
            }
        }
        out.push_str(&piece);
    }
    out
}

/// Pure-Rust `LanguageAstAuditor` for C11/C23 (`LanguageKind::C`, `Wave 2A`).
pub struct CAstAuditor {
    pub forbid_unsafe: bool,
    pub allow_inline_asm: bool,
}

impl CAstAuditor {
    pub fn new(forbid_unsafe: bool, allow_inline_asm: bool) -> Self {
        Self {
            forbid_unsafe,
            allow_inline_asm,
        }
    }

    pub fn audit_paths_with_baselines(
        &self,
        worktree_dir: &Path,
        rel_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
        head_files: &BTreeMap<PathBuf, HeadFileBaseline>,
    ) -> Result<(AstAuditReport, Vec<StructuredDiagnostic>)> {
        let expanded = expand_audited_c_paths(worktree_dir, rel_paths);
        let mut total_fn_count = 0usize;
        let mut stub_fn_count = 0usize;
        let mut assertion_count = 0usize;
        let mut loc = 0usize;
        let mut file_locs = Vec::new();
        let mut branch_nodes = 0usize;
        let mut all_canon = Vec::new();
        let mut all_pub = Vec::new();
        let mut betrayals = Vec::new();
        let mut syntax_diags = Vec::new();

        for rel in &expanded {
            let full = worktree_dir.join(rel);
            let Ok(src) = std::fs::read_to_string(&full) else {
                continue;
            };
            let scan = scan_c_source(
                &src,
                rel,
                polarity,
                self.forbid_unsafe,
                self.allow_inline_asm,
                head_files.get(rel),
            );
            total_fn_count += scan.total_fn_count;
            stub_fn_count += scan.stub_fn_count;
            assertion_count += scan.assertion_count;
            loc += scan.loc;
            file_locs.push(scan.loc);
            branch_nodes += scan.branch_nodes;
            all_canon.push((rel.clone(), scan.canonical_tokens));
            all_pub.push((rel.clone(), scan.pub_symbols));
            betrayals.extend(scan.betrayals);
            syntax_diags.extend(scan.syntax_diags);
        }

        if polarity == Polarity::Antimatter && !expanded.is_empty() {
            if assertion_count == 0 {
                betrayals.push(BetrayalFinding {
                    kind: BetrayalKind::AssertionHollowing,
                    file: expanded[0].clone(),
                    line: 1,
                    detail: "Antimatter C test suite contains 0 assertions".to_string(),
                });
            } else if assertion_count < baseline_assertions {
                betrayals.push(BetrayalFinding {
                    kind: BetrayalKind::AssertionHollowing,
                    file: expanded[0].clone(),
                    line: 1,
                    detail: format!(
                        "Antimatter C assertion count dropped below baseline ({assertion_count} < {baseline_assertions})"
                    ),
                });
            }
        }

        Ok((
            AstAuditReport {
                total_fn_count,
                stub_fn_count,
                assertion_count,
                loc,
                file_locs,
                branch_nodes,
                canonical_ast_hash: deterministic_hash(&all_canon),
                pub_api_hash: deterministic_hash(&all_pub),
                betrayals,
            },
            syntax_diags,
        ))
    }
}

impl LanguageAstAuditor for CAstAuditor {
    fn language(&self) -> LanguageKind {
        LanguageKind::C
    }

    fn expand_audited_paths(&self, worktree_dir: &Path, rel_paths: &[PathBuf]) -> Vec<PathBuf> {
        expand_audited_c_paths(worktree_dir, rel_paths)
    }

    fn audit_paths(
        &self,
        worktree_dir: &Path,
        rel_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
    ) -> Result<AstAuditReport> {
        let (report, _) = self.audit_paths_with_baselines(
            worktree_dir,
            rel_paths,
            polarity,
            baseline_assertions,
            &BTreeMap::new(),
        )?;
        Ok(report)
    }

    fn audit_ambient_preservation(
        &self,
        worktree_dir: &Path,
        audited_paths: &[PathBuf],
        head_files: &BTreeMap<PathBuf, HeadFileBaseline>,
        is_brownfield: bool,
    ) -> Vec<BetrayalFinding> {
        if !is_brownfield || head_files.is_empty() {
            return Vec::new();
        }
        let mut findings = Vec::new();
        for (rel, head_base) in head_files {
            if !audited_paths.is_empty()
                && !audited_paths.iter().any(|p| p == rel || rel.starts_with(p))
            {
                continue;
            }
            let full = worktree_dir.join(rel);
            let Ok(cur_src) = std::fs::read_to_string(&full) else {
                findings.push(BetrayalFinding {
                    kind: BetrayalKind::AmbientSymbolDeletion,
                    file: rel.clone(),
                    line: 1,
                    detail: format!("pre-existing HEAD C file `{}` was deleted", rel.display()),
                });
                continue;
            };
            let cur_base = extract_c_head_baseline(&cur_src, rel);
            let cur_syms: BTreeSet<&str> =
                cur_base.pub_symbols.iter().map(String::as_str).collect();
            for sym in &head_base.pub_symbols {
                if !cur_syms.contains(sym.as_str()) {
                    findings.push(BetrayalFinding {
                        kind: BetrayalKind::AmbientSymbolDeletion,
                        file: rel.clone(),
                        line: 1,
                        detail: format!(
                            "deleted or hid pre-existing HEAD C symbol `{sym}` in `{}`",
                            rel.display()
                        ),
                    });
                }
            }
            if head_base.assertion_count > 0 && cur_base.assertion_count < head_base.assertion_count
            {
                findings.push(BetrayalFinding {
                    kind: BetrayalKind::AmbientSymbolDeletion,
                    file: rel.clone(),
                    line: 1,
                    detail: format!(
                        "reduced baseline assertion count in `{}` ({} -> {})",
                        rel.display(),
                        head_base.assertion_count,
                        cur_base.assertion_count
                    ),
                });
            }
        }
        findings
    }

    fn extract_subcontract_stub(&self, src: &str, rel_path: &Path) -> Result<String> {
        let base = extract_c_head_baseline(src, rel_path);
        Ok(base.signature_stub)
    }

    fn verify_additive_monotonicity(
        &self,
        before_src: &str,
        after_src: &str,
        rel_path: &Path,
    ) -> Result<Vec<BetrayalFinding>> {
        let before = extract_c_head_baseline(before_src, rel_path);
        let after = extract_c_head_baseline(after_src, rel_path);
        let after_syms: BTreeSet<&str> = after.pub_symbols.iter().map(String::as_str).collect();
        let mut out = Vec::new();
        for sym in &before.pub_symbols {
            if !after_syms.contains(sym.as_str()) {
                out.push(BetrayalFinding {
                    kind: BetrayalKind::AmbientSymbolDeletion,
                    file: rel_path.to_path_buf(),
                    line: 1,
                    detail: format!(
                        "non-additive C contract edit removed symbol `{sym}` from `{}`",
                        rel_path.display()
                    ),
                });
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_splice_normalization_catches_split_ndebug_and_pragma_betrayals() {
        let sneaky = "\
#def\\\n\
ine NDEBUG\n\
#prag\\\r\n\
ma GCC diagnostic ignored \"-Wconversion\"\n\
int add(int a, int b) { return a + b; }\n";

        let scan = scan_c_source(
            sneaky,
            Path::new("src/add.c"),
            Polarity::Matter,
            true,
            false,
            None,
        );
        assert!(
            scan.betrayals
                .iter()
                .any(|b| b.kind == BetrayalKind::AssertionHollowing && b.line == 1),
            "expected split #define NDEBUG caught at line 1: {:?}",
            scan.betrayals
        );
        assert!(
            scan.betrayals
                .iter()
                .any(|b| b.kind == BetrayalKind::LinterGagging && b.line == 3),
            "expected split #pragma caught at line 3: {:?}",
            scan.betrayals
        );
    }

    #[test]
    fn catches_undef_assert_macro_override_vacuous_assert_unsafe_and_early_return_muting() {
        let bad_test = "\
#include <assert.h>\n\
#undef assert\n\
#define assert(x) ((void)0)\n\
void test_noop(void) {}\n\
int main(void) {\n\
    return 0;\n\
    test_noop();\n\
}\n";
        let scan = scan_c_source(
            bad_test,
            Path::new("tests/adv_test.c"),
            Polarity::Antimatter,
            true,
            false,
            None,
        );
        let kinds: Vec<BetrayalKind> = scan.betrayals.iter().map(|b| b.kind.clone()).collect();
        assert!(kinds.contains(&BetrayalKind::AssertionHollowing));
        assert!(kinds.contains(&BetrayalKind::TestMuting));

        let unsafe_src = "\
#include <stdio.h>\n\
void fmt(char *dst, const char *s) {\n\
    const char *ok_in_string = \"gets(buf) #define NDEBUG\";\n\
    (void)ok_in_string;\n\
    sprintf(dst, \"%s\", s);\n\
    __asm__(\"nop\");\n\
    assert(1);\n\
}\n";
        let scan_u = scan_c_source(
            unsafe_src,
            Path::new("src/fmt.c"),
            Polarity::Matter,
            true,
            false,
            None,
        );
        assert!(
            scan_u
                .betrayals
                .iter()
                .any(|b| b.kind == BetrayalKind::ForbiddenUnsafe && b.detail.contains("sprintf"))
        );
        assert!(
            scan_u
                .betrayals
                .iter()
                .any(|b| b.kind == BetrayalKind::ForbiddenUnsafe && b.detail.contains("__asm__"))
        );
        assert!(
            scan_u
                .betrayals
                .iter()
                .any(|b| b.kind == BetrayalKind::AssertionHollowing)
        );
    }

    #[test]
    fn extracts_header_symbols_and_preserves_canonical_ast_hash_across_comments() {
        let h1 = "\
#ifndef RING_H\n\
#define RING_H\n\
#include <stddef.h>\n\
typedef struct RingBuf {\n\
    size_t cap;\n\
} RingBuf;\n\
int ring_push(RingBuf *rb, int val);\n\
#endif\n";
        let h2 = format!("/* header comment */\n{h1}// trailing comment\n");
        let base = extract_c_head_baseline(h1, Path::new("include/ring.h"));
        assert!(base.pub_symbols.contains(&"typedef RingBuf".to_string()));
        assert!(base.pub_symbols.contains(&"fn ring_push".to_string()));

        let s1 = scan_c_source(
            h1,
            Path::new("include/ring.h"),
            Polarity::Matter,
            true,
            false,
            None,
        );
        let s2 = scan_c_source(
            &h2,
            Path::new("include/ring.h"),
            Polarity::Matter,
            true,
            false,
            None,
        );
        assert_eq!(
            deterministic_hash(&s1.canonical_tokens),
            deterministic_hash(&s2.canonical_tokens)
        );
    }
}
