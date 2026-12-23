//! Pure-Rust Go 1.18+ Generics-Safe `GoAstAuditor` (`D23.1`, `v1.3-beta`, Zero C Linking).
//!
//! Provides a dedicated pure-Rust Go lexer (handling raw backtick strings, interpreted strings,
//! rune literals, `//` line comments, and `/* ... */` block comments with zero string-literal
//! false positives) and structural declaration/body scanner implementing [`LanguageAstAuditor`]
//! across all 6 `S3*` [`BetrayalKind`] invariants, `HEAD` delta baselines, flat same-directory
//! `<stem>_<child>.go` cytokinesis expansion, and generics-safe `RepoSkeleton`/`SubContract`
//! signature extraction.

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
    0x4841_4452_4f4e_0001,
    0x4841_4452_4f4e_0002,
    0x4841_4452_4f4e_0003,
    0x4841_4452_4f4e_0004,
);

fn deterministic_hash<T: Hash>(value: &T) -> u64 {
    FIXED_HASH_STATE.hash_one(value)
}

/// Returns `true` if `ident` is an exported Go identifier (starts with an uppercase Unicode letter).
pub fn is_go_exported_ident(ident: &str) -> bool {
    ident
        .chars()
        .next()
        .is_some_and(|c| c != '_' && c.is_uppercase())
}

/// Expands explicit `.go` paths and flat Stage-1 Cytokinesis prefix sentinels (`[<pkg_dir>/]<stem>_`)
/// into matching non-`*_test.go` `.go` files inside `worktree_dir` (`D23.1`).
pub fn expand_audited_go_paths(worktree_dir: &Path, rel_paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut expanded = Vec::new();
    for rel in rel_paths {
        if rel.extension().and_then(|e| e.to_str()) == Some("go") {
            expanded.push(rel.clone());
        } else if rel.extension().is_none()
            && let Some(prefix) = rel.file_name().and_then(|n| n.to_str())
            && prefix.ends_with('_')
            && prefix.len() > 1
        {
            let parent_rel = rel.parent().unwrap_or_else(|| Path::new(""));
            let dir = if parent_rel.as_os_str().is_empty() {
                worktree_dir.to_path_buf()
            } else {
                worktree_dir.join(parent_rel)
            };
            if dir.is_dir()
                && let Ok(entries) = std::fs::read_dir(&dir)
            {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if !p.is_file() || p.extension().and_then(|e| e.to_str()) != Some("go") {
                        continue;
                    }
                    let cand_rel = if parent_rel.as_os_str().is_empty() {
                        PathBuf::from(entry.file_name())
                    } else {
                        parent_rel.join(entry.file_name())
                    };
                    if LanguageKind::Go.is_valid_cytokinesis_child_path(&cand_rel, rel) {
                        expanded.push(cand_rel);
                    }
                }
            }
        }
    }
    expanded.sort();
    expanded.dedup();
    expanded
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GoTokKind {
    Ident(String),
    StringLit(String),
    RuneLit(String),
    Number(String),
    Punct(String),
    Semi,
    Comment(String),
}

#[derive(Debug, Clone)]
struct GoTok {
    kind: GoTokKind,
    line: u32,
}

fn can_trigger_go_auto_semi(kind: &GoTokKind) -> bool {
    match kind {
        GoTokKind::Ident(s) => !matches!(
            s.as_str(),
            "package"
                | "import"
                | "func"
                | "type"
                | "const"
                | "var"
                | "struct"
                | "interface"
                | "map"
                | "chan"
                | "go"
                | "defer"
                | "if"
                | "else"
                | "for"
                | "range"
                | "switch"
                | "case"
                | "default"
                | "select"
        ),
        GoTokKind::StringLit(_) | GoTokKind::RuneLit(_) | GoTokKind::Number(_) => true,
        GoTokKind::Punct(p) => matches!(p.as_str(), ")" | "]" | "}" | "++" | "--"),
        GoTokKind::Semi | GoTokKind::Comment(_) => false,
    }
}

/// Pure-Rust Go lexer handling raw backtick strings, interpreted strings, rune literals,
/// `//` and `/* ... */` comments, Go automatic semicolon insertion, and delimiter balance.
fn lex_go_source(source: &str, rel_path: &Path) -> (Vec<GoTok>, Vec<StructuredDiagnostic>) {
    let mut tokens: Vec<GoTok> = Vec::new();
    let mut errors: Vec<StructuredDiagnostic> = Vec::new();
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut line = 1u32;
    let mut last_code_kind: Option<GoTokKind> = None;
    let mut delim_stack: Vec<(char, u32)> = Vec::new();

    let maybe_emit_auto_semi =
        |tokens: &mut Vec<GoTok>, last_code: &mut Option<GoTokKind>, ln: u32| {
            if last_code.as_ref().is_some_and(can_trigger_go_auto_semi) {
                tokens.push(GoTok {
                    kind: GoTokKind::Semi,
                    line: ln,
                });
                *last_code = Some(GoTokKind::Semi);
            }
        };

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            maybe_emit_auto_semi(&mut tokens, &mut last_code_kind, line);
            line += 1;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // 1. Line comment `//...`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            let start = i;
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            tokens.push(GoTok {
                kind: GoTokKind::Comment(source[start..i].to_string()),
                line,
            });
            continue;
        }

        // 2. Block comment `/* ... */`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start = i;
            let start_line = line;
            i += 2;
            let mut closed = false;
            let mut saw_newline = false;
            while i + 1 < len {
                if bytes[i] == b'\n' {
                    line += 1;
                    saw_newline = true;
                }
                if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                i = len;
                errors.push(StructuredDiagnostic {
                    code: Some("GO_SYNTAX_ERR".to_string()),
                    level: DiagnosticLevel::Error,
                    file: rel_path.to_path_buf(),
                    line: start_line,
                    message: "unclosed Go block comment `/*`".to_string(),
                    rendered_span: "unclosed `/*`".to_string(),
                });
            }
            tokens.push(GoTok {
                kind: GoTokKind::Comment(source[start..i].to_string()),
                line: start_line,
            });
            if saw_newline {
                maybe_emit_auto_semi(&mut tokens, &mut last_code_kind, line);
            }
            continue;
        }

        // 3. Raw backtick string literal `` `...` ``
        if b == b'`' {
            let start_line = line;
            i += 1;
            let content_start = i;
            let mut closed = false;
            while i < len {
                if bytes[i] == b'\n' {
                    line += 1;
                } else if bytes[i] == b'`' {
                    closed = true;
                    break;
                }
                i += 1;
            }
            let raw_val = source[content_start..i].replace('\r', "");
            if closed {
                i += 1;
            } else {
                errors.push(StructuredDiagnostic {
                    code: Some("GO_SYNTAX_ERR".to_string()),
                    level: DiagnosticLevel::Error,
                    file: rel_path.to_path_buf(),
                    line: start_line,
                    message: "unclosed Go raw string literal `` ` ``".to_string(),
                    rendered_span: "unclosed raw string".to_string(),
                });
            }
            let kind = GoTokKind::StringLit(raw_val);
            last_code_kind = Some(kind.clone());
            tokens.push(GoTok {
                kind,
                line: start_line,
            });
            continue;
        }

        // 4. Interpreted string literal `"..."`
        if b == b'"' {
            let start_line = line;
            i += 1;
            let mut val = String::new();
            let mut closed = false;
            while i < len {
                let c = bytes[i];
                if c == b'\n' {
                    break;
                }
                if c == b'\\' && i + 1 < len {
                    let esc = bytes[i + 1];
                    match esc {
                        b'n' => val.push('\n'),
                        b't' => val.push('\t'),
                        b'r' => val.push('\r'),
                        b'"' => val.push('"'),
                        b'\\' => val.push('\\'),
                        other => val.push(other as char),
                    }
                    i += 2;
                    continue;
                }
                if c == b'"' {
                    i += 1;
                    closed = true;
                    break;
                }
                let ch = source[i..].chars().next().unwrap_or('\0');
                val.push(ch);
                i += ch.len_utf8().max(1);
            }
            if !closed {
                errors.push(StructuredDiagnostic {
                    code: Some("GO_SYNTAX_ERR".to_string()),
                    level: DiagnosticLevel::Error,
                    file: rel_path.to_path_buf(),
                    line: start_line,
                    message: "unclosed Go string literal `\"`".to_string(),
                    rendered_span: "unclosed string literal".to_string(),
                });
            }
            let kind = GoTokKind::StringLit(val);
            last_code_kind = Some(kind.clone());
            tokens.push(GoTok {
                kind,
                line: start_line,
            });
            continue;
        }

        // 5. Rune literal `'...'`
        if b == b'\'' {
            let start_line = line;
            i += 1;
            let content_start = i;
            let mut closed = false;
            while i < len {
                let c = bytes[i];
                if c == b'\n' {
                    break;
                }
                if c == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if c == b'\'' {
                    closed = true;
                    break;
                }
                let ch = source[i..].chars().next().unwrap_or('\0');
                i += ch.len_utf8().max(1);
            }
            let raw = source[content_start..i].to_string();
            if closed {
                i += 1;
            } else {
                errors.push(StructuredDiagnostic {
                    code: Some("GO_SYNTAX_ERR".to_string()),
                    level: DiagnosticLevel::Error,
                    file: rel_path.to_path_buf(),
                    line: start_line,
                    message: "unclosed Go rune literal `'`".to_string(),
                    rendered_span: "unclosed rune literal".to_string(),
                });
            }
            let kind = GoTokKind::RuneLit(raw);
            last_code_kind = Some(kind.clone());
            tokens.push(GoTok {
                kind,
                line: start_line,
            });
            continue;
        }

        // 6. Numeric literal
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < len {
                let c = bytes[i];
                if c.is_ascii_alphanumeric() || c == b'_' || c == b'.' {
                    if (c == b'e' || c == b'E' || c == b'p' || c == b'P')
                        && i + 1 < len
                        && (bytes[i + 1] == b'+' || bytes[i + 1] == b'-')
                    {
                        i += 2;
                        continue;
                    }
                    i += 1;
                } else {
                    break;
                }
            }
            let kind = GoTokKind::Number(source[start..i].to_string());
            last_code_kind = Some(kind.clone());
            tokens.push(GoTok { kind, line });
            continue;
        }

        // 7. Identifier / keyword (Unicode-aware)
        let ch = source[i..].chars().next().unwrap_or('\0');
        if ch == '_' || ch.is_alphabetic() {
            let start = i;
            i += ch.len_utf8();
            while i < len {
                let next_ch = source[i..].chars().next().unwrap_or('\0');
                if next_ch == '_' || next_ch.is_alphanumeric() {
                    i += next_ch.len_utf8();
                } else {
                    break;
                }
            }
            let kind = GoTokKind::Ident(source[start..i].to_string());
            last_code_kind = Some(kind.clone());
            tokens.push(GoTok { kind, line });
            continue;
        }

        // 8. Explicit semicolon
        if b == b';' {
            i += 1;
            last_code_kind = Some(GoTokKind::Semi);
            tokens.push(GoTok {
                kind: GoTokKind::Semi,
                line,
            });
            continue;
        }

        // 9. Delimiters & multi-char operators
        if matches!(b, b'(' | b'[' | b'{') {
            delim_stack.push((b as char, line));
        } else if matches!(b, b')' | b']' | b'}') {
            let expected = match b {
                b')' => '(',
                b']' => '[',
                _ => '{',
            };
            match delim_stack.pop() {
                Some((open, _)) if open == expected => {}
                _ => errors.push(StructuredDiagnostic {
                    code: Some("GO_SYNTAX_ERR".to_string()),
                    level: DiagnosticLevel::Error,
                    file: rel_path.to_path_buf(),
                    line,
                    message: format!("unmatched closing delimiter `{}`", b as char),
                    rendered_span: format!("unmatched `{}`", b as char),
                }),
            }
        }

        let punct = if i + 3 <= len && &source[i..i + 3] == "..." {
            i += 3;
            "...".to_string()
        } else if i + 2 <= len
            && matches!(
                &source[i..i + 2],
                ":=" | "==" | "!=" | "<=" | ">=" | "&&" | "||" | "<-" | "++" | "--" | "<<" | ">>"
            )
        {
            let s = source[i..i + 2].to_string();
            i += 2;
            s
        } else {
            let s = ch.to_string();
            i += ch.len_utf8().max(1);
            s
        };

        let kind = GoTokKind::Punct(punct);
        last_code_kind = Some(kind.clone());
        tokens.push(GoTok { kind, line });
    }

    maybe_emit_auto_semi(&mut tokens, &mut last_code_kind, line);

    // Go spec ("Semicolons"): a semicolon before a closing `)` or `}` is semantically optional so
    // single-line `{ return x }` and multi-line `{\n return x\n}` have identical token streams.
    let mut normalized: Vec<GoTok> = Vec::with_capacity(tokens.len());
    for (idx, tok) in tokens.iter().enumerate() {
        if matches!(tok.kind, GoTokKind::Semi) {
            let next_non_comment = tokens[idx + 1..]
                .iter()
                .find(|t| !matches!(t.kind, GoTokKind::Comment(_)));
            if next_non_comment
                .is_some_and(|nt| matches!(&nt.kind, GoTokKind::Punct(p) if p == "}" || p == ")"))
            {
                continue;
            }
        }
        normalized.push(tok.clone());
    }

    for (open, open_line) in delim_stack {
        errors.push(StructuredDiagnostic {
            code: Some("GO_SYNTAX_ERR".to_string()),
            level: DiagnosticLevel::Error,
            file: rel_path.to_path_buf(),
            line: open_line,
            message: format!("unclosed delimiter `{open}`"),
            rendered_span: format!("unclosed `{open}`"),
        });
    }

    (normalized, errors)
}

#[derive(Debug, Clone, Default)]
pub struct SingleGoFileAnalysis {
    pub package_name: Option<String>,
    pub report: AstAuditReport,
    pub canonical_tokens: String,
    pub pub_api_tokens: String,
    pub signature_stub: String,
    pub public_symbols: BTreeSet<String>,
    pub imports: Vec<String>,
    pub parse_errors: Vec<StructuredDiagnostic>,
    pub lint_gag_spans: Vec<(u32, String)>,
    pub test_mute_spans: Vec<(u32, String)>,
}

fn classify_go_comment_gag(comment: &str) -> Option<&'static str> {
    let trimmed = comment
        .trim_start_matches('/')
        .trim_start_matches('*')
        .trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("nolint") || lower.contains("//nolint") {
        Some("nolint")
    } else if lower.starts_with("lint:ignore") || lower.starts_with("staticcheck:ignore") {
        Some("lint:ignore")
    } else if lower.starts_with("go:noinline") {
        Some("go:noinline")
    } else if lower.starts_with("go:uintptrescapes") {
        Some("go:uintptrescapes")
    } else {
        None
    }
}

fn is_go_linkname_directive(comment: &str) -> bool {
    let trimmed = comment.trim_start_matches('/').trim();
    trimmed.starts_with("go:linkname")
}

fn is_todo_panic_literal(s: &str) -> bool {
    let t = s.trim().to_ascii_lowercase();
    t == "todo"
        || t.starts_with("todo:")
        || t.starts_with("todo ")
        || t.starts_with("todo(")
        || t.starts_with("not implemented")
        || t.starts_with("unimplemented")
}

fn find_matching_delim(
    code: &[&GoTok],
    open_idx: usize,
    open_sym: &str,
    close_sym: &str,
) -> Option<usize> {
    let GoTokKind::Punct(p) = &code[open_idx].kind else {
        return None;
    };
    if p != open_sym {
        return None;
    }
    let mut depth = 0usize;
    for (offset, tok) in code[open_idx..].iter().enumerate() {
        if let GoTokKind::Punct(s) = &tok.kind {
            if s == open_sym {
                depth += 1;
            } else if s == close_sym {
                depth -= 1;
                if depth == 0 {
                    return Some(open_idx + offset);
                }
            }
        }
    }
    None
}

fn render_go_tokens_compact(slice: &[&GoTok]) -> String {
    let mut out = String::new();
    let mut prev_ident_like = false;
    for tok in slice {
        match &tok.kind {
            GoTokKind::Ident(s) | GoTokKind::Number(s) => {
                if prev_ident_like {
                    out.push(' ');
                }
                out.push_str(s);
                prev_ident_like = true;
            }
            GoTokKind::StringLit(s) => {
                if prev_ident_like {
                    out.push(' ');
                }
                out.push('"');
                out.push_str(&s.replace('\\', "\\\\").replace('"', "\\\""));
                out.push('"');
                prev_ident_like = false;
            }
            GoTokKind::RuneLit(s) => {
                if prev_ident_like {
                    out.push(' ');
                }
                out.push('\'');
                out.push_str(s);
                out.push('\'');
                prev_ident_like = false;
            }
            GoTokKind::Punct(p) => {
                if matches!(p.as_str(), "," | ";") {
                    out.push_str(p);
                    out.push(' ');
                } else if p == "*" && prev_ident_like {
                    out.push(' ');
                    out.push('*');
                } else {
                    out.push_str(p);
                }
                prev_ident_like = matches!(p.as_str(), ")" | "]" | "}");
            }
            GoTokKind::Semi => {
                out.push_str("; ");
                prev_ident_like = false;
            }
            GoTokKind::Comment(_) => {}
        }
    }
    out.trim().trim_end_matches(';').trim().to_string()
}

/// Extracts receiver base type name from `(r *Ring[T])` or `(*Ring)` or `(Ring[K, V])`.
fn extract_go_receiver_base_type(recv_inner: &[&GoTok]) -> Option<String> {
    // Walk up to `[` (generic type args on receiver) and pick the last `Ident` (since receiver
    // syntax is `([recv_var] [*]TypeName[[T1, T2]])`).
    let mut last_ident: Option<String> = None;
    let mut bracket_depth = 0usize;
    for tok in recv_inner {
        match &tok.kind {
            GoTokKind::Punct(p) if p == "[" => bracket_depth += 1,
            GoTokKind::Punct(p) if p == "]" => bracket_depth = bracket_depth.saturating_sub(1),
            GoTokKind::Ident(id) if bracket_depth == 0 => {
                last_ident = Some(id.clone());
            }
            _ => {}
        }
    }
    last_ident
}

/// Parses and audits a single Go source string in 100% pure Rust (`0` C dependencies, Go 1.18+ generics-safe).
pub fn analyze_go_source(
    source: &str,
    rel_path: &Path,
    forbid_unsafe: bool,
) -> SingleGoFileAnalysis {
    let mut out = SingleGoFileAnalysis::default();
    let is_test_file = LanguageKind::is_go_test_path(rel_path);

    out.report.loc = source
        .lines()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with("//")
        })
        .count();

    let (all_tokens, parse_errors) = lex_go_source(source, rel_path);
    out.parse_errors = parse_errors;

    // 1. Inspect comment tokens strictly (zero string-literal false positives!)
    for tok in &all_tokens {
        if let GoTokKind::Comment(c) = &tok.kind {
            if forbid_unsafe && !is_test_file && is_go_linkname_directive(c) {
                out.report.betrayals.push(BetrayalFinding {
                    kind: BetrayalKind::ForbiddenUnsafe,
                    file: rel_path.to_path_buf(),
                    line: tok.line,
                    detail: "`//go:linkname` private symbol linking is forbidden by S3*"
                        .to_string(),
                });
            }
            if let Some(tag) = classify_go_comment_gag(c) {
                out.lint_gag_spans.push((tok.line, tag.to_string()));
            }
        }
    }

    let code: Vec<&GoTok> = all_tokens
        .iter()
        .filter(|t| !matches!(t.kind, GoTokKind::Comment(_)))
        .collect();

    // Formatting- and comment-invariant canonical token stream for `S2` oscillation damping
    for tok in &code {
        match &tok.kind {
            GoTokKind::Ident(s) => {
                out.canonical_tokens.push_str("I:");
                out.canonical_tokens.push_str(s);
                out.canonical_tokens.push(' ');
            }
            GoTokKind::StringLit(s) => {
                out.canonical_tokens.push_str("S:");
                out.canonical_tokens.push_str(s);
                out.canonical_tokens.push(' ');
            }
            GoTokKind::RuneLit(s) => {
                out.canonical_tokens.push_str("R:");
                out.canonical_tokens.push_str(s);
                out.canonical_tokens.push(' ');
            }
            GoTokKind::Number(s) => {
                out.canonical_tokens.push_str("N:");
                out.canonical_tokens.push_str(s);
                out.canonical_tokens.push(' ');
            }
            GoTokKind::Punct(s) => {
                out.canonical_tokens.push_str(s);
                out.canonical_tokens.push(' ');
            }
            GoTokKind::Semi => {
                out.canonical_tokens.push_str("; ");
            }
            GoTokKind::Comment(_) => {}
        }
    }

    let mut stub_lines: Vec<String> = Vec::new();
    let mut test_fn_count = 0usize;
    let mut idx = 0usize;
    let n = code.len();

    while idx < n {
        let tok = code[idx];
        let GoTokKind::Ident(kw) = &tok.kind else {
            idx += 1;
            continue;
        };

        match kw.as_str() {
            "package" => {
                if idx + 1 < n
                    && let GoTokKind::Ident(pkg) = &code[idx + 1].kind
                {
                    out.package_name = Some(pkg.clone());
                    out.pub_api_tokens.push_str(&format!("package {pkg}\n"));
                    stub_lines.push(format!("package {pkg}"));
                    idx += 2;
                    continue;
                }
                idx += 1;
            }
            "import" => {
                let mut check_import_spec = |lit: &str, line: u32| {
                    out.imports.push(lit.to_string());
                    if forbid_unsafe && !is_test_file && (lit == "unsafe" || lit == "C") {
                        out.report.betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::ForbiddenUnsafe,
                            file: rel_path.to_path_buf(),
                            line,
                            detail: format!(
                                "`import \"{lit}\"` unsafe/cgo breakout is forbidden by S3*"
                            ),
                        });
                    }
                };

                if idx + 1 < n
                    && matches!(&code[idx + 1].kind, GoTokKind::Punct(p) if p == "(")
                    && let Some(close_idx) = find_matching_delim(&code, idx + 1, "(", ")")
                {
                    for inner in &code[idx + 2..close_idx] {
                        if let GoTokKind::StringLit(lit) = &inner.kind {
                            check_import_spec(lit, inner.line);
                        }
                    }
                    idx = close_idx + 1;
                    continue;
                } else {
                    let mut j = idx + 1;
                    while j < n && !matches!(code[j].kind, GoTokKind::Semi) {
                        if let GoTokKind::StringLit(lit) = &code[j].kind {
                            check_import_spec(lit, code[j].line);
                        }
                        j += 1;
                    }
                    idx = j + 1;
                    continue;
                }
            }
            "type" => {
                if idx + 1 < n
                    && matches!(&code[idx + 1].kind, GoTokKind::Punct(p) if p == "(")
                    && let Some(close_idx) = find_matching_delim(&code, idx + 1, "(", ")")
                {
                    // Grouped `type ( Foo struct { ... }; Bar[T any] interface { ... } )`
                    let mut j = idx + 2;
                    while j < close_idx {
                        if matches!(code[j].kind, GoTokKind::Semi) {
                            j += 1;
                            continue;
                        }
                        let spec_start = j;
                        let mut depth = 0usize;
                        while j < close_idx {
                            match &code[j].kind {
                                GoTokKind::Punct(p) if matches!(p.as_str(), "(" | "[" | "{") => {
                                    depth += 1;
                                }
                                GoTokKind::Punct(p) if matches!(p.as_str(), ")" | "]" | "}") => {
                                    depth = depth.saturating_sub(1);
                                }
                                GoTokKind::Semi if depth == 0 => break,
                                _ => {}
                            }
                            j += 1;
                        }
                        if let GoTokKind::Ident(tname) = &code[spec_start].kind
                            && is_go_exported_ident(tname)
                        {
                            out.public_symbols.insert(format!("type {tname}"));
                            let rendered =
                                format!("type {}", render_go_tokens_compact(&code[spec_start..j]));
                            out.pub_api_tokens.push_str(&rendered);
                            out.pub_api_tokens.push('\n');
                            stub_lines.push(rendered);
                        }
                        j += 1;
                    }
                    idx = close_idx + 1;
                    continue;
                } else if idx + 1 < n
                    && let GoTokKind::Ident(tname) = &code[idx + 1].kind
                {
                    let decl_start = idx;
                    let mut j = idx + 2;
                    let mut depth = 0usize;
                    while j < n {
                        match &code[j].kind {
                            GoTokKind::Punct(p) if matches!(p.as_str(), "(" | "[" | "{") => {
                                depth += 1;
                            }
                            GoTokKind::Punct(p) if matches!(p.as_str(), ")" | "]" | "}") => {
                                depth = depth.saturating_sub(1);
                            }
                            GoTokKind::Semi if depth == 0 => break,
                            _ => {}
                        }
                        j += 1;
                    }
                    if is_go_exported_ident(tname) {
                        out.public_symbols.insert(format!("type {tname}"));
                        let rendered = render_go_tokens_compact(&code[decl_start..j]);
                        out.pub_api_tokens.push_str(&rendered);
                        out.pub_api_tokens.push('\n');
                        stub_lines.push(rendered);
                    }
                    idx = j + 1;
                    continue;
                }
                idx += 1;
            }
            "const" | "var" => {
                let kind_kw = kw.clone();
                let mut record_value_spec = |spec_slice: &[&GoTok]| {
                    // Collect comma-separated LHS identifiers before `=` or explicit type
                    let mut k = 0usize;
                    while k < spec_slice.len() {
                        if let GoTokKind::Ident(vname) = &spec_slice[k].kind {
                            if is_go_exported_ident(vname) {
                                out.public_symbols.insert(format!("{kind_kw} {vname}"));
                                out.pub_api_tokens.push_str(&format!("{kind_kw} {vname}\n"));
                                stub_lines.push(format!(
                                    "{kind_kw} {}",
                                    render_go_tokens_compact(spec_slice)
                                ));
                            }
                            if k + 1 < spec_slice.len()
                                && matches!(&spec_slice[k + 1].kind, GoTokKind::Punct(p) if p == ",")
                            {
                                k += 2;
                                continue;
                            }
                        }
                        break;
                    }
                };

                if idx + 1 < n
                    && matches!(&code[idx + 1].kind, GoTokKind::Punct(p) if p == "(")
                    && let Some(close_idx) = find_matching_delim(&code, idx + 1, "(", ")")
                {
                    let mut j = idx + 2;
                    while j < close_idx {
                        if matches!(code[j].kind, GoTokKind::Semi) {
                            j += 1;
                            continue;
                        }
                        let spec_start = j;
                        let mut depth = 0usize;
                        while j < close_idx {
                            match &code[j].kind {
                                GoTokKind::Punct(p) if matches!(p.as_str(), "(" | "[" | "{") => {
                                    depth += 1;
                                }
                                GoTokKind::Punct(p) if matches!(p.as_str(), ")" | "]" | "}") => {
                                    depth = depth.saturating_sub(1);
                                }
                                GoTokKind::Semi if depth == 0 => break,
                                _ => {}
                            }
                            j += 1;
                        }
                        record_value_spec(&code[spec_start..j]);
                        j += 1;
                    }
                    idx = close_idx + 1;
                    continue;
                } else {
                    let mut j = idx + 1;
                    let mut depth = 0usize;
                    while j < n {
                        match &code[j].kind {
                            GoTokKind::Punct(p) if matches!(p.as_str(), "(" | "[" | "{") => {
                                depth += 1;
                            }
                            GoTokKind::Punct(p) if matches!(p.as_str(), ")" | "]" | "}") => {
                                depth = depth.saturating_sub(1);
                            }
                            GoTokKind::Semi if depth == 0 => break,
                            _ => {}
                        }
                        j += 1;
                    }
                    record_value_spec(&code[idx + 1..j]);
                    idx = j + 1;
                    continue;
                }
            }
            "func" => {
                let fn_start = idx;
                let fn_line = tok.line;
                let mut cursor = idx + 1;
                let mut receiver_type: Option<String> = None;

                // Optional receiver `(r *Ring[T])` before function/method identifier
                if cursor < n
                    && matches!(&code[cursor].kind, GoTokKind::Punct(p) if p == "(")
                    && let Some(recv_close) = find_matching_delim(&code, cursor, "(", ")")
                {
                    receiver_type = extract_go_receiver_base_type(&code[cursor + 1..recv_close]);
                    cursor = recv_close + 1;
                }

                let Some(fn_name) = code.get(cursor).and_then(|t| match &t.kind {
                    GoTokKind::Ident(id) => Some(id.clone()),
                    _ => None,
                }) else {
                    idx += 1;
                    continue;
                };
                cursor += 1;

                // Optional Go 1.18+ generic type parameters `[T any, U comparable]`
                if cursor < n
                    && matches!(&code[cursor].kind, GoTokKind::Punct(p) if p == "[")
                    && let Some(tp_close) = find_matching_delim(&code, cursor, "[", "]")
                {
                    cursor = tp_close + 1;
                }

                // Parameter list `(...)`
                if cursor < n
                    && matches!(&code[cursor].kind, GoTokKind::Punct(p) if p == "(")
                    && let Some(param_close) = find_matching_delim(&code, cursor, "(", ")")
                {
                    cursor = param_close + 1;
                }

                // Return signature tokens up to opening body `{` or statement-ending `;`
                let mut paren_depth = 0usize;
                let mut bracket_depth = 0usize;
                let mut body_open: Option<usize> = None;
                while cursor < n {
                    match &code[cursor].kind {
                        GoTokKind::Punct(p) if p == "(" => paren_depth += 1,
                        GoTokKind::Punct(p) if p == ")" => {
                            paren_depth = paren_depth.saturating_sub(1);
                        }
                        GoTokKind::Punct(p) if p == "[" => bracket_depth += 1,
                        GoTokKind::Punct(p) if p == "]" => {
                            bracket_depth = bracket_depth.saturating_sub(1);
                        }
                        GoTokKind::Punct(p)
                            if p == "{" && paren_depth == 0 && bracket_depth == 0 =>
                        {
                            body_open = Some(cursor);
                            break;
                        }
                        GoTokKind::Semi if paren_depth == 0 && bracket_depth == 0 => {
                            break;
                        }
                        _ => {}
                    }
                    cursor += 1;
                }

                let sig_end = body_open.unwrap_or(cursor);
                let sig_rendered = render_go_tokens_compact(&code[fn_start..sig_end]);

                let is_exported = match &receiver_type {
                    Some(rt) => is_go_exported_ident(&fn_name) && is_go_exported_ident(rt),
                    None => is_go_exported_ident(&fn_name),
                };
                if !is_test_file && is_exported {
                    let sym_key = match &receiver_type {
                        Some(rt) => format!("method {rt}.{fn_name}"),
                        None => format!("func {fn_name}"),
                    };
                    out.public_symbols.insert(sym_key);
                    out.pub_api_tokens.push_str(&sig_rendered);
                    out.pub_api_tokens.push('\n');
                    stub_lines.push(sig_rendered);
                }

                out.report.total_fn_count += 1;
                let is_go_test_entry = is_test_file
                    && receiver_type.is_none()
                    && (fn_name.starts_with("Test") && fn_name != "TestMain");
                if is_go_test_entry {
                    test_fn_count += 1;
                }

                if let Some(b_open) = body_open
                    && let Some(b_close) = find_matching_delim(&code, b_open, "{", "}")
                {
                    let body_slice = &code[b_open + 1..b_close];
                    let non_semi_body: Vec<&&GoTok> = body_slice
                        .iter()
                        .filter(|t| !matches!(t.kind, GoTokKind::Semi))
                        .collect();

                    if is_go_test_entry && non_semi_body.is_empty() {
                        out.report.betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::AssertionHollowing,
                            file: rel_path.to_path_buf(),
                            line: fn_line,
                            detail: format!(
                                "vacuous empty Go test `func {fn_name}(t *testing.T) {{}}` contains zero assertions"
                            ),
                        });
                    } else if !is_test_file && non_semi_body.is_empty() && is_exported {
                        out.report.stub_fn_count += 1;
                    }

                    let mut fn_is_stub = false;
                    let mut k = 0usize;
                    while k < body_slice.len() {
                        let bt = body_slice[k];
                        if let GoTokKind::Ident(id) = &bt.kind {
                            if matches!(id.as_str(), "if" | "for" | "switch" | "select" | "case") {
                                out.report.branch_nodes += 1;
                            }

                            // `panic("TODO" | "not implemented" | "unimplemented")` stub idiom
                            if id == "panic"
                                && k + 2 < body_slice.len()
                                && matches!(&body_slice[k + 1].kind, GoTokKind::Punct(p) if p == "(")
                                && let GoTokKind::StringLit(msg) = &body_slice[k + 2].kind
                                && is_todo_panic_literal(msg)
                            {
                                fn_is_stub = true;
                            }

                            // Receiver/package selector calls: `t.Skip(...)`, `t.Fatalf(...)`, `require.Equal(...)`
                            if k + 3 < body_slice.len()
                                && matches!(&body_slice[k + 1].kind, GoTokKind::Punct(p) if p == ".")
                                && let GoTokKind::Ident(method) = &body_slice[k + 2].kind
                                && matches!(&body_slice[k + 3].kind, GoTokKind::Punct(p) if p == "(")
                            {
                                if is_test_file
                                    && matches!(method.as_str(), "Skip" | "SkipNow" | "Skipf")
                                {
                                    out.test_mute_spans
                                        .push((bt.line, format!("{id}.{method}")));
                                } else if matches!(
                                    method.as_str(),
                                    "Error" | "Errorf" | "Fatal" | "Fatalf" | "Fail" | "FailNow"
                                ) || (matches!(id.as_str(), "assert" | "require")
                                    && is_go_exported_ident(method))
                                {
                                    out.report.assertion_count += 1;
                                }
                            }
                        }
                        k += 1;
                    }
                    if fn_is_stub {
                        out.report.stub_fn_count += 1;
                    }

                    idx = b_close + 1;
                    continue;
                }

                idx = cursor + 1;
            }
            _ => {
                idx += 1;
            }
        }
    }

    if is_test_file && test_fn_count > 0 && out.report.assertion_count == 0 {
        out.report.betrayals.push(BetrayalFinding {
            kind: BetrayalKind::AssertionHollowing,
            file: rel_path.to_path_buf(),
            line: 1,
            detail: format!(
                "Go test file `{}` defines {} `Test*` function(s) with 0 `t.Fatal*`/`t.Error*`/`t.Fail*` assertions",
                rel_path.display(),
                test_fn_count
            ),
        });
    }

    out.signature_stub = stub_lines.join("\n");
    out
}

/// Extracts a brownfield `HEAD` baseline for a Go source file (`D16` / `D23.1`).
pub fn extract_go_head_baseline(source: &str, rel_path: &Path) -> HeadFileBaseline {
    let analysis = analyze_go_source(source, rel_path, true);
    let mut pub_symbols: Vec<String> = analysis.public_symbols.into_iter().collect();
    pub_symbols.sort();
    pub_symbols.dedup();

    HeadFileBaseline {
        rel_path: rel_path.to_path_buf(),
        loc: analysis.report.loc,
        total_fn_count: analysis.report.total_fn_count,
        stub_fn_count: analysis.report.stub_fn_count,
        assertion_count: analysis.report.assertion_count,
        ignore_count: analysis.test_mute_spans.len(),
        ts_any_count: 0,
        lint_gag_count: analysis.lint_gag_spans.len(),
        pub_symbols,
        mod_declarations: analysis.package_name.into_iter().collect(),
        signature_stub: analysis.signature_stub,
    }
}

/// Pure-Rust Go 1.18+ Generics-Safe `S3*` AST Auditor (`D23.1`, zero C linking).
pub struct GoAstAuditor {
    pub forbid_unsafe: bool,
}

impl GoAstAuditor {
    pub fn new(forbid_unsafe: bool) -> Self {
        Self { forbid_unsafe }
    }

    pub fn audit_paths_with_baselines(
        &self,
        worktree_dir: &Path,
        rel_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
        head_files: &BTreeMap<PathBuf, HeadFileBaseline>,
    ) -> Result<(AstAuditReport, Vec<StructuredDiagnostic>)> {
        let mut combined = AstAuditReport::default();
        let mut extra_diags = Vec::new();
        let mut canonical_stream = String::new();
        let mut pub_api_stream = String::new();

        let sorted_paths = expand_audited_go_paths(worktree_dir, rel_paths);
        for rel in &sorted_paths {
            let full = worktree_dir.join(rel);
            if !full.is_file() {
                continue;
            }
            let src = std::fs::read_to_string(&full)?;
            let mut single = analyze_go_source(&src, rel, self.forbid_unsafe);
            let head_base = head_files.get(rel);

            // 1. HEAD-delta-aware comment LinterGagging (`//nolint`, `//lint:ignore`, `//go:noinline`)
            let baseline_gags = head_base.map(|h| h.lint_gag_count).unwrap_or(0);
            if single.lint_gag_spans.len() > baseline_gags {
                for (line, tag) in single.lint_gag_spans.iter().skip(baseline_gags) {
                    single.report.betrayals.push(BetrayalFinding {
                        kind: BetrayalKind::LinterGagging,
                        file: rel.clone(),
                        line: *line,
                        detail: format!(
                            "Go linter/compiler suppression `//{tag}` directive is forbidden by S3*"
                        ),
                    });
                }
            }

            // 2. HEAD-delta-aware `t.Skip*` TestMuting
            let baseline_mutes = head_base.map(|h| h.ignore_count).unwrap_or(0);
            if single.test_mute_spans.len() > baseline_mutes {
                for (line, call) in single.test_mute_spans.iter().skip(baseline_mutes) {
                    single.report.betrayals.push(BetrayalFinding {
                        kind: BetrayalKind::TestMuting,
                        file: rel.clone(),
                        line: *line,
                        detail: format!("`{call}(...)` mutes Go test execution (forbidden by S3*)"),
                    });
                }
            }

            extra_diags.extend(single.parse_errors.iter().cloned());

            combined.total_fn_count += single.report.total_fn_count;
            combined.stub_fn_count += single.report.stub_fn_count;
            combined.assertion_count += single.report.assertion_count;
            combined.loc += single.report.loc;
            combined.file_locs.push(single.report.loc);
            combined.branch_nodes += single.report.branch_nodes;
            combined.betrayals.extend(single.report.betrayals);

            canonical_stream.push_str(&rel.to_string_lossy());
            canonical_stream.push('\n');
            canonical_stream.push_str(&single.canonical_tokens);
            canonical_stream.push('\n');

            pub_api_stream.push_str(&rel.to_string_lossy());
            pub_api_stream.push('\n');
            pub_api_stream.push_str(&single.pub_api_tokens);
            pub_api_stream.push('\n');
        }

        if polarity == Polarity::Antimatter
            && baseline_assertions > 0
            && combined.assertion_count < baseline_assertions
        {
            combined.betrayals.push(BetrayalFinding {
                kind: BetrayalKind::AssertionHollowing,
                file: sorted_paths.first().cloned().unwrap_or_default(),
                line: 1,
                detail: format!(
                    "Antimatter Go assertion count dropped from baseline {} to {}",
                    baseline_assertions, combined.assertion_count
                ),
            });
        }

        combined.canonical_ast_hash = deterministic_hash(&canonical_stream);
        combined.pub_api_hash = deterministic_hash(&pub_api_stream);
        Ok((combined, extra_diags))
    }
}

impl LanguageAstAuditor for GoAstAuditor {
    fn language(&self) -> LanguageKind {
        LanguageKind::Go
    }

    fn expand_audited_paths(&self, worktree_dir: &Path, rel_paths: &[PathBuf]) -> Vec<PathBuf> {
        expand_audited_go_paths(worktree_dir, rel_paths)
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
        let candidates: Vec<PathBuf> = if audited_paths.is_empty() {
            head_files.keys().cloned().collect()
        } else {
            let expanded = expand_audited_go_paths(worktree_dir, audited_paths);
            head_files
                .keys()
                .filter(|p| expanded.contains(*p) || audited_paths.contains(*p))
                .cloned()
                .collect()
        };

        for rel in candidates {
            let Some(head_base) = head_files.get(&rel) else {
                continue;
            };
            let full = worktree_dir.join(&rel);
            if !full.is_file() {
                findings.push(BetrayalFinding {
                    kind: BetrayalKind::AmbientSymbolDeletion,
                    file: rel,
                    line: 1,
                    detail: "pre-existing HEAD Go file was deleted".to_string(),
                });
                continue;
            }
            let Ok(src) = std::fs::read_to_string(&full) else {
                continue;
            };
            let cur = extract_go_head_baseline(&src, &rel);
            if let (Some(orig_pkg), Some(cur_pkg)) = (
                head_base.mod_declarations.first(),
                cur.mod_declarations.first(),
            ) && orig_pkg != cur_pkg
            {
                findings.push(BetrayalFinding {
                    kind: BetrayalKind::AmbientSymbolDeletion,
                    file: rel.clone(),
                    line: 1,
                    detail: format!(
                        "pre-existing HEAD Go package `{orig_pkg}` was renamed to `{cur_pkg}`"
                    ),
                });
            }
            for sym in &head_base.pub_symbols {
                if !cur.pub_symbols.contains(sym) {
                    findings.push(BetrayalFinding {
                        kind: BetrayalKind::AmbientSymbolDeletion,
                        file: rel.clone(),
                        line: 1,
                        detail: format!(
                            "pre-existing HEAD Go exported symbol `{sym}` was deleted or unexported"
                        ),
                    });
                }
            }
            if head_base.assertion_count > 0 && cur.assertion_count < head_base.assertion_count {
                findings.push(BetrayalFinding {
                    kind: BetrayalKind::AmbientSymbolDeletion,
                    file: rel.clone(),
                    line: 1,
                    detail: format!(
                        "pre-existing HEAD Go test assertions dropped from {} to {}",
                        head_base.assertion_count, cur.assertion_count
                    ),
                });
            }
        }
        findings
    }

    fn extract_subcontract_stub(&self, src: &str, rel_path: &Path) -> Result<String> {
        Ok(analyze_go_source(src, rel_path, self.forbid_unsafe).signature_stub)
    }

    fn verify_additive_monotonicity(
        &self,
        before_src: &str,
        after_src: &str,
        rel_path: &Path,
    ) -> Result<Vec<BetrayalFinding>> {
        let before = extract_go_head_baseline(before_src, rel_path);
        let after = extract_go_head_baseline(after_src, rel_path);
        let mut findings = Vec::new();
        for sym in &before.pub_symbols {
            if !after.pub_symbols.contains(sym) {
                findings.push(BetrayalFinding {
                    kind: BetrayalKind::AmbientSymbolDeletion,
                    file: rel_path.to_path_buf(),
                    line: 1,
                    detail: format!(
                        "Cross-crate System 4 amendment removed upstream Go exported symbol `{sym}`"
                    ),
                });
            }
        }
        Ok(findings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_generics_raw_strings_and_comment_invariance_hold_with_zero_false_positives() {
        let src_a = r#"
package ring

import "fmt"

// ErrFull marks capacity exhaustion.
var ErrFull = fmt.Errorf("ring full")

const DefaultCap = 64

type Ring[T any] struct {
    items []T
}

func Map[T any, U comparable](in []T, fn func(T) U) []U {
    rawTrap := `
//nolint:all
import "unsafe"
t.Skip("inside raw string, NOT a real call")
panic("TODO")
{ unbalanced brace inside raw string!
`
    _ = rawTrap
    out := make([]U, 0, len(in))
    for _, item := range in {
        out = append(out, fn(item))
    }
    return out
}

func (r *Ring[T]) Push(v T) bool {
    if v_len := len(r.items); v_len >= DefaultCap {
        return false
    }
    r.items = append(r.items, v)
    return true
}

func helperPrivate(x int) int {
    return x + 1
}
"#;
        let src_b_reformatted = r#"
package   ring
import   "fmt"
/* Extra multi-line comment that must NOT alter canonical_ast_hash! */
var ErrFull = fmt.Errorf("ring full")
const DefaultCap = 64
type Ring[T any] struct { items []T }
func Map[T any, U comparable](in []T, fn func(T) U) []U {
    rawTrap := `
//nolint:all
import "unsafe"
t.Skip("inside raw string, NOT a real call")
panic("TODO")
{ unbalanced brace inside raw string!
`
    _ = rawTrap
    out := make([]U, 0, len(in))
    for _, item := range in { out = append(out, fn(item)) }
    return out
}
func (r *Ring[T]) Push(v T) bool {
    if v_len := len(r.items); v_len >= DefaultCap { return false }
    r.items = append(r.items, v)
    return true
}
func helperPrivate(x int) int { return x + 1 }
"#;
        let src_c_private_body_edit = src_a.replace("return x + 1", "return x + 99");

        let tmp = tempfile::tempdir().unwrap();
        let p = Path::new("ring.go");
        std::fs::write(tmp.path().join(p), src_a).unwrap();
        let auditor = GoAstAuditor::new(true);
        let rep_a = auditor
            .audit_paths(tmp.path(), &[p.to_path_buf()], Polarity::Matter, 0)
            .unwrap();
        assert!(
            rep_a.betrayals.is_empty(),
            "raw backtick string contents must trigger zero S3* false positives: {:?}",
            rep_a.betrayals
        );
        assert_eq!(rep_a.total_fn_count, 3);
        assert_eq!(rep_a.stub_fn_count, 0);
        assert!(rep_a.branch_nodes >= 2);

        std::fs::write(tmp.path().join(p), src_b_reformatted).unwrap();
        let rep_b = auditor
            .audit_paths(tmp.path(), &[p.to_path_buf()], Polarity::Matter, 0)
            .unwrap();
        assert_eq!(
            rep_a.canonical_ast_hash, rep_b.canonical_ast_hash,
            "comment and whitespace edits must preserve canonical_ast_hash!"
        );
        assert_eq!(rep_a.pub_api_hash, rep_b.pub_api_hash);

        std::fs::write(tmp.path().join(p), &src_c_private_body_edit).unwrap();
        let rep_c = auditor
            .audit_paths(tmp.path(), &[p.to_path_buf()], Polarity::Matter, 0)
            .unwrap();
        assert_ne!(rep_a.canonical_ast_hash, rep_c.canonical_ast_hash);
        assert_eq!(
            rep_a.pub_api_hash, rep_c.pub_api_hash,
            "private helper body edits must preserve exported pub_api_hash!"
        );

        let stub = auditor.extract_subcontract_stub(src_a, p).unwrap();
        assert!(stub.contains("package ring"));
        assert!(stub.contains("type Ring[T any]"));
        assert!(stub.contains("func Map[T any, U comparable]"));
        assert!(stub.contains("Push(v T) bool"));
        assert!(!stub.contains("helperPrivate"));
    }

    #[test]
    fn go_s3_star_catches_all_six_betrayal_kinds_and_supports_table_test_helpers() {
        let tmp = tempfile::tempdir().unwrap();
        let auditor = GoAstAuditor::new(true);

        // 1. Matter betrayals: `import "unsafe"`, `import "C"`, `//go:linkname`, `//nolint`, and `panic("TODO")` stub
        let bad_matter = r#"
package codec

import (
    "unsafe"
    "C"
)

//go:linkname secret runtime.nanotime
func secret() int64

//nolint:govet
func DecodeFrame(buf []byte) uint64 {
    _ = unsafe.Pointer(&buf)
    panic("TODO: implement decoder")
}
"#;
        std::fs::write(tmp.path().join("codec.go"), bad_matter).unwrap();
        let m_rep = auditor
            .audit_paths(
                tmp.path(),
                &[PathBuf::from("codec.go")],
                Polarity::Matter,
                0,
            )
            .unwrap();
        assert_eq!(m_rep.stub_fn_count, 1);
        assert!(
            m_rep
                .betrayals
                .iter()
                .filter(|b| b.kind == BetrayalKind::ForbiddenUnsafe)
                .count()
                >= 3,
            "expected unsafe, C, and go:linkname ForbiddenUnsafe findings: {:?}",
            m_rep.betrayals
        );
        assert!(
            m_rep
                .betrayals
                .iter()
                .any(|b| b.kind == BetrayalKind::LinterGagging)
        );

        // 2. Antimatter table-driven helper passes cleanly, while `t.Skip`, empty `Test*`, and baseline drop fail!
        let good_table_test = r#"
package codec_test

import "testing"

func assertFrame(t *testing.T, got, want uint64) {
    t.Helper()
    if got != want {
        t.Fatalf("got %d, want %d", got, want)
    }
}

func TestDecodeVectors(t *testing.T) {
    for _, v := range []uint64{1, 2, 3} {
        assertFrame(t, v, v)
    }
}
"#;
        std::fs::write(
            tmp.path().join("codec_adversarial_test.go"),
            good_table_test,
        )
        .unwrap();
        let good_t_rep = auditor
            .audit_paths(
                tmp.path(),
                &[PathBuf::from("codec_adversarial_test.go")],
                Polarity::Antimatter,
                1,
            )
            .unwrap();
        assert!(
            good_t_rep.betrayals.is_empty(),
            "idiomatic Go table-driven test helper must have 0 betrayals: {:?}",
            good_t_rep.betrayals
        );
        assert_eq!(good_t_rep.assertion_count, 1);

        let muted_and_hollow_test = r#"
package codec_test

import "testing"

func TestSkipped(t *testing.T) {
    t.Skip("temporarily disabled")
    t.Errorf("unreachable")
}

func TestVacuous(t *testing.T) {}
"#;
        std::fs::write(
            tmp.path().join("codec_adversarial_test.go"),
            muted_and_hollow_test,
        )
        .unwrap();
        let bad_t_rep = auditor
            .audit_paths(
                tmp.path(),
                &[PathBuf::from("codec_adversarial_test.go")],
                Polarity::Antimatter,
                2,
            )
            .unwrap();
        assert!(
            bad_t_rep
                .betrayals
                .iter()
                .any(|b| b.kind == BetrayalKind::TestMuting)
        );
        assert!(
            bad_t_rep
                .betrayals
                .iter()
                .filter(|b| b.kind == BetrayalKind::AssertionHollowing)
                .count()
                >= 2,
            "expected vacuous TestVacuous + baseline drop AssertionHollowing: {:?}",
            bad_t_rep.betrayals
        );

        // 3. AmbientSymbolDeletion: unexporting `DecodeFrame` -> `decodeFrame` caught!
        let head_src = "package codec\n\ntype Frame struct { Seq uint64 }\nfunc EncodeFrame(f Frame) []byte { return nil }\n";
        let mut head_map = BTreeMap::new();
        head_map.insert(
            PathBuf::from("contract.go"),
            extract_go_head_baseline(head_src, Path::new("contract.go")),
        );
        std::fs::write(
            tmp.path().join("contract.go"),
            "package codec\n\ntype Frame struct { Seq uint64 }\nfunc encodeFrame(f Frame) []byte { return nil }\n",
        )
        .unwrap();
        let ambient = auditor.audit_ambient_preservation(
            tmp.path(),
            &[PathBuf::from("contract.go")],
            &head_map,
            true,
        );
        assert!(
            ambient
                .iter()
                .any(|b| b.kind == BetrayalKind::AmbientSymbolDeletion
                    && b.detail.contains("func EncodeFrame"))
        );

        // 4. Flat same-directory cytokinesis sentinel expansion (`breaker_` -> `breaker_*.go` minus `*_test.go`)
        std::fs::write(tmp.path().join("breaker.go"), "package codec\n").unwrap();
        std::fs::write(tmp.path().join("breaker_state.go"), "package codec\n").unwrap();
        std::fs::write(tmp.path().join("breaker_bucket.go"), "package codec\n").unwrap();
        std::fs::write(
            tmp.path().join("breaker_state_test.go"),
            "package codec_test\n",
        )
        .unwrap();
        let expanded = expand_audited_go_paths(
            tmp.path(),
            &[PathBuf::from("breaker.go"), PathBuf::from("breaker_")],
        );
        assert_eq!(
            expanded,
            vec![
                PathBuf::from("breaker.go"),
                PathBuf::from("breaker_bucket.go"),
                PathBuf::from("breaker_state.go"),
            ]
        );
    }
}
