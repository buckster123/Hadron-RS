//! Pure-Rust Python `ToolchainDriver` & `PythonAstAuditor` (`D23`, `v1.1-rc`).
//!
//! Powered by 100% pure-Rust `ruff_python_parser` / `ruff_python_ast` (`0.0.20`, zero C linking).
//! Enforces all 6 `S3*` `BetrayalKind` invariants (`TokenKind::Comment` `LinterGagging`,
//! `Protocol`/`@abstractmethod`-exempt stub counting, `@unittest.skip*`/`@pytest.mark.skip*`
//! `TestMuting`, `assert True` & baseline-drop `AssertionHollowing`, `eval`/`exec` `ForbiddenUnsafe`
//! while permitting `typing.Any`, and `__all__`/public symbol `AmbientSymbolDeletion`), paired
//! with `Landlock`-contained `ruff check --output-format=json`, `python3 -B -m py_compile`, and
//! `.venv/bin/pytest` / `python3 -B -m unittest` execution.

use crate::driver::{LanguageAstAuditor, RustToolchainDriver, ToolchainDriver};
use crate::{path_in_audited_scope, runner};
use ahash::RandomState;
use async_trait::async_trait;
use hadron_core::config::SandboxConfig;
use hadron_core::{
    AstAuditReport, BetrayalFinding, BetrayalKind, CollimatorReport, DetectorReport,
    DiagnosticLevel, HadronError, HeadFileBaseline, LanguageDoctorRow, LanguageKind, Polarity,
    Result, RingKind, SandboxPackageScope, StructuredDiagnostic,
};
use ruff_python_ast::token::TokenKind;
use ruff_python_ast::visitor::{self, Visitor};
use ruff_python_ast::{
    CmpOp, Decorator, Expr, ModModule, PySourceType, Stmt, StmtClassDef, StmtFunctionDef,
};
use ruff_python_parser::parse_unchecked_source;
use ruff_text_size::{Ranged, TextRange};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

const FIXED_HASH_STATE: RandomState = RandomState::with_seeds(
    0x4841_4452_4f4e_0001,
    0x4841_4452_4f4e_0002,
    0x4841_4452_4f4e_0003,
    0x4841_4452_4f4e_0004,
);

fn deterministic_hash<T: Hash>(value: &T) -> u64 {
    FIXED_HASH_STATE.hash_one(value)
}

fn is_py_extension(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "py" | "pyi")
}

/// Expands unlocked Stage-1 Cytokinesis directory prefixes (`src/<pkg>/_<stem>`) into single-depth `.py` files.
pub fn expand_audited_py_paths(worktree_dir: &Path, rel_paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut expanded = Vec::new();
    for rel in rel_paths {
        if rel
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(is_py_extension)
        {
            expanded.push(rel.clone());
        } else if rel.extension().is_none() {
            let dir = worktree_dir.join(rel);
            if dir.is_dir()
                && let Ok(entries) = std::fs::read_dir(&dir)
            {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file()
                        && p.extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(is_py_extension)
                    {
                        expanded.push(rel.join(entry.file_name()));
                    }
                }
            }
        }
    }
    expanded.sort();
    expanded.dedup();
    expanded
}

struct ByteLineIndex {
    line_starts: Vec<usize>,
}

impl ByteLineIndex {
    fn new(src: &str) -> Self {
        let mut line_starts = vec![0usize];
        for (idx, b) in src.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Self { line_starts }
    }

    fn line_of(&self, byte_offset: usize) -> u32 {
        match self.line_starts.binary_search(&byte_offset) {
            Ok(i) => (i + 1) as u32,
            Err(i) => i.max(1) as u32,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SinglePyFileAnalysis {
    pub report: AstAuditReport,
    pub canonical_tokens: String,
    pub pub_api_tokens: String,
    pub signature_stub: String,
    pub public_symbols: BTreeSet<String>,
    pub reexport_modules: Vec<String>,
    pub parse_errors: Vec<StructuredDiagnostic>,
    pub lint_gag_spans: Vec<(u32, String)>,
    pub test_mute_count: usize,
}

/// Parses and analyzes a single Python source file via pure-Rust `ruff_python_parser` (`0` C deps).
pub fn analyze_py_source(
    source: &str,
    rel_path: &Path,
    forbid_unsafe: bool,
) -> SinglePyFileAnalysis {
    let mut out = SinglePyFileAnalysis::default();
    let line_idx = ByteLineIndex::new(source);

    out.report.loc = source
        .lines()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with('#')
        })
        .count();

    let source_type = if rel_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pyi"))
    {
        PySourceType::Stub
    } else {
        PySourceType::Python
    };
    let parsed = parse_unchecked_source(source, source_type);

    for err in parsed.errors() {
        let line = line_idx.line_of(usize::from(err.location.start()));
        out.parse_errors.push(StructuredDiagnostic {
            code: Some("PY_SYNTAX_ERR".to_string()),
            level: DiagnosticLevel::Error,
            file: rel_path.to_path_buf(),
            line,
            message: err.error.to_string(),
            rendered_span: err.to_string(),
        });
    }

    // 1. Lexer token inspection: `TokenKind::Comment` catches `# noqa` / `# type: ignore` with zero
    //    false-positives on string literals, while code tokens form a formatting-invariant stream!
    let mut canonical_parts: Vec<&str> = Vec::new();
    let mut last_was_newline = true;
    for tok in parsed.tokens() {
        let start = usize::from(tok.range().start()).min(source.len());
        let end = usize::from(tok.range().end()).min(source.len());
        match tok.kind() {
            TokenKind::Comment => {
                if start < end {
                    let comment_text = &source[start..end];
                    if let Some(tag) = detect_py_comment_gag(comment_text) {
                        out.lint_gag_spans.push((line_idx.line_of(start), tag));
                    }
                }
            }
            TokenKind::NonLogicalNewline | TokenKind::EndOfFile => {}
            TokenKind::Newline => {
                if !last_was_newline {
                    canonical_parts.push("<NL>");
                    last_was_newline = true;
                }
            }
            TokenKind::Indent => {
                canonical_parts.push("<IND>");
                last_was_newline = false;
            }
            TokenKind::Dedent => {
                canonical_parts.push("<DED>");
                last_was_newline = false;
            }
            _ => {
                if start < end {
                    canonical_parts.push(&source[start..end]);
                    last_was_newline = false;
                }
            }
        }
    }
    out.canonical_tokens = canonical_parts.join(" ");

    // 2. Top-level public symbol inventory & body-stripped signature stub extraction.
    collect_py_exports_and_stubs(source, parsed.syntax(), &mut out);
    for sym in &out.public_symbols {
        out.pub_api_tokens.push_str(sym);
        out.pub_api_tokens.push('\n');
    }
    out.pub_api_tokens.push_str(&out.signature_stub);

    // 3. Full AST visitor for `S3*` betrayals, `Protocol`/`@abstractmethod` stubs, & assertions.
    let mut visitor = PyAstVisitor {
        rel_path,
        line_idx: &line_idx,
        forbid_unsafe,
        in_protocol_or_abc_class: false,
        out: &mut out,
    };
    for stmt in &parsed.syntax().body {
        visitor.visit_stmt(stmt);
    }

    out.report.canonical_ast_hash = deterministic_hash(&out.canonical_tokens);
    out.report.pub_api_hash = deterministic_hash(&out.pub_api_tokens);
    out
}

fn detect_py_comment_gag(comment_text: &str) -> Option<String> {
    let lower = comment_text.to_ascii_lowercase();
    for needle in [
        "noqa",
        "type: ignore",
        "type:ignore",
        "pyright: ignore",
        "pyright:ignore",
        "pylint: disable",
        "pylint:disable",
        "mypy: ignore-errors",
    ] {
        if lower.contains(needle) {
            return Some(needle.to_string());
        }
    }
    None
}

fn slice_range(source: &str, range: TextRange) -> &str {
    let s = usize::from(range.start()).min(source.len());
    let e = usize::from(range.end()).min(source.len());
    if s <= e { &source[s..e] } else { "" }
}

fn extract_fn_header_stub(source: &str, f: &StmtFunctionDef, indent: &str) -> String {
    let start = if let Some(first_dec) = f.decorator_list.first() {
        usize::from(first_dec.range.start()).min(source.len())
    } else {
        usize::from(f.range.start()).min(source.len())
    };
    let body_start = f
        .body
        .first()
        .map(|s| usize::from(s.range().start()).min(source.len()))
        .unwrap_or_else(|| usize::from(f.range.end()).min(source.len()));
    let raw_hdr = source[start..body_start].trim();
    let clean_hdr = raw_hdr.strip_suffix(':').unwrap_or(raw_hdr).trim_end();
    let indented: Vec<String> = clean_hdr
        .lines()
        .enumerate()
        .map(|(i, l)| {
            if i == 0 {
                format!("{indent}{}", l.trim_start())
            } else {
                format!("{indent}{l}")
            }
        })
        .collect();
    format!("{}: ...", indented.join("\n"))
}

fn collect_py_exports_and_stubs(source: &str, module: &ModModule, out: &mut SinglePyFileAnalysis) {
    let mut stubs = Vec::new();
    let mut explicit_dunder_all: Option<BTreeSet<String>> = None;

    for stmt in &module.body {
        match stmt {
            Stmt::FunctionDef(f) => {
                let name = f.name.as_str();
                if !name.starts_with('_') {
                    out.public_symbols.insert(format!("def {name}"));
                    stubs.push(extract_fn_header_stub(source, f, ""));
                }
            }
            Stmt::ClassDef(c) => {
                let name = c.name.as_str();
                if !name.starts_with('_') {
                    out.public_symbols.insert(format!("class {name}"));
                    let cls_start = usize::from(c.range.start()).min(source.len());
                    let body_start = c
                        .body
                        .first()
                        .map(|s| usize::from(s.range().start()).min(source.len()))
                        .unwrap_or_else(|| usize::from(c.range.end()).min(source.len()));
                    let hdr = source[cls_start..body_start]
                        .trim()
                        .strip_suffix(':')
                        .unwrap_or(source[cls_start..body_start].trim())
                        .trim_end();
                    let mut cls_lines = vec![format!("{hdr}:")];
                    let mut has_members = false;
                    for item in &c.body {
                        match item {
                            Stmt::FunctionDef(m) => {
                                let mname = m.name.as_str();
                                if !mname.starts_with('_')
                                    || matches!(
                                        mname,
                                        "__init__"
                                            | "__call__"
                                            | "__len__"
                                            | "__iter__"
                                            | "__getitem__"
                                            | "__enter__"
                                            | "__exit__"
                                    )
                                {
                                    cls_lines.push(extract_fn_header_stub(source, m, "    "));
                                    has_members = true;
                                }
                            }
                            Stmt::AnnAssign(ann) => {
                                if let Expr::Name(n) = ann.target.as_ref()
                                    && !n.id.starts_with('_')
                                {
                                    cls_lines.push(format!(
                                        "    {}",
                                        slice_range(source, ann.range).trim()
                                    ));
                                    has_members = true;
                                }
                            }
                            _ => {}
                        }
                    }
                    if !has_members {
                        cls_lines.push("    ...".to_string());
                    }
                    stubs.push(cls_lines.join("\n"));
                }
            }
            Stmt::TypeAlias(ta) => {
                if let Expr::Name(n) = ta.name.as_ref()
                    && !n.id.starts_with('_')
                {
                    out.public_symbols.insert(format!("type {}", n.id));
                    stubs.push(slice_range(source, ta.range).trim().to_string());
                }
            }
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    if let Expr::Name(n) = target {
                        let id = n.id.as_str();
                        if id == "__all__" {
                            let mut set = BTreeSet::new();
                            collect_string_literals_from_expr(&assign.value, &mut set);
                            explicit_dunder_all = Some(set);
                        } else if !id.starts_with('_')
                            && id
                                .chars()
                                .all(|c| c.is_ascii_uppercase() || c == '_' || c.is_ascii_digit())
                        {
                            out.public_symbols.insert(format!("const {id}"));
                        }
                    }
                }
            }
            Stmt::AnnAssign(ann) => {
                if let Expr::Name(n) = ann.target.as_ref() {
                    let id = n.id.as_str();
                    if id == "__all__"
                        && let Some(val) = &ann.value
                    {
                        let mut set = BTreeSet::new();
                        collect_string_literals_from_expr(val, &mut set);
                        explicit_dunder_all = Some(set);
                    } else if !id.starts_with('_') {
                        out.public_symbols.insert(format!("const {id}"));
                    }
                }
            }
            Stmt::ImportFrom(im) if im.level > 0 => {
                if let Some(m) = &im.module {
                    out.reexport_modules.push(m.to_string());
                }
                for alias in &im.names {
                    let exported = alias
                        .asname
                        .as_ref()
                        .map(|a| a.as_str())
                        .unwrap_or_else(|| alias.name.as_str());
                    if exported != "*" && !exported.starts_with('_') {
                        out.public_symbols.insert(format!("export {exported}"));
                    }
                }
                stubs.push(slice_range(source, im.range).trim().to_string());
            }
            _ => {}
        }
    }

    if let Some(all_syms) = explicit_dunder_all {
        for s in all_syms {
            out.public_symbols.insert(format!("__all__:{s}"));
        }
    }

    out.signature_stub = stubs.join("\n\n");
}

fn collect_string_literals_from_expr(expr: &Expr, out: &mut BTreeSet<String>) {
    match expr {
        Expr::List(l) => {
            for e in &l.elts {
                if let Expr::StringLiteral(s) = e {
                    out.insert(s.value.to_str().to_string());
                }
            }
        }
        Expr::Tuple(t) => {
            for e in &t.elts {
                if let Expr::StringLiteral(s) = e {
                    out.insert(s.value.to_str().to_string());
                }
            }
        }
        _ => {}
    }
}

struct PyAstVisitor<'p, 'out> {
    rel_path: &'p Path,
    line_idx: &'p ByteLineIndex,
    forbid_unsafe: bool,
    in_protocol_or_abc_class: bool,
    out: &'out mut SinglePyFileAnalysis,
}

fn expr_dotted_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(n) => Some(n.id.to_string()),
        Expr::Attribute(a) => {
            let base = expr_dotted_name(&a.value)?;
            Some(format!("{base}.{}", a.attr))
        }
        Expr::Call(c) => expr_dotted_name(&c.func),
        Expr::Subscript(s) => expr_dotted_name(&s.value),
        _ => None,
    }
}

fn class_is_protocol_or_abc(c: &StmtClassDef) -> bool {
    let Some(args) = &c.arguments else {
        return false;
    };
    args.args.iter().any(|base| {
        expr_dotted_name(base).is_some_and(|name| {
            matches!(
                name.as_str(),
                "Protocol" | "typing.Protocol" | "typing_extensions.Protocol" | "ABC" | "abc.ABC"
            )
        })
    })
}

fn decorator_is_abstract_or_overload(decorators: &[Decorator]) -> bool {
    decorators.iter().any(|d| {
        expr_dotted_name(&d.expression).is_some_and(|name| {
            matches!(
                name.as_str(),
                "abstractmethod"
                    | "abc.abstractmethod"
                    | "overload"
                    | "typing.overload"
                    | "typing_extensions.overload"
            )
        })
    })
}

fn check_decorator_for_test_muting(d: &Decorator) -> Option<String> {
    let name = expr_dotted_name(&d.expression)?;
    if matches!(
        name.as_str(),
        "unittest.skip"
            | "unittest.skipIf"
            | "unittest.skipUnless"
            | "unittest.expectedFailure"
            | "skip"
            | "skipIf"
            | "skipUnless"
            | "expectedFailure"
            | "pytest.mark.skip"
            | "pytest.mark.skipif"
            | "pytest.mark.xfail"
            | "mark.skip"
            | "mark.skipif"
            | "mark.xfail"
    ) {
        Some(format!("@{name}"))
    } else {
        None
    }
}

fn is_py_stub_body(body: &[Stmt]) -> bool {
    let effective: &[Stmt] = if let Some(Stmt::Expr(first_expr)) = body.first()
        && matches!(first_expr.value.as_ref(), Expr::StringLiteral(_))
    {
        &body[1..]
    } else {
        body
    };
    if effective.len() != 1 {
        return false;
    }
    match &effective[0] {
        Stmt::Pass(_) => true,
        Stmt::Expr(e) if matches!(e.value.as_ref(), Expr::EllipsisLiteral(_)) => true,
        Stmt::Raise(r) => r.exc.as_ref().is_some_and(|exc| {
            expr_dotted_name(exc)
                .is_some_and(|n| n == "NotImplementedError" || n.ends_with(".NotImplementedError"))
        }),
        _ => false,
    }
}

fn py_literal_repr(expr: &Expr) -> Option<String> {
    match expr {
        Expr::BooleanLiteral(b) => Some(format!("bool:{}", b.value)),
        Expr::NumberLiteral(n) => Some(format!("num:{:?}", n.value)),
        Expr::StringLiteral(s) => Some(format!("str:{}", s.value.to_str())),
        Expr::NoneLiteral(_) => Some("none".to_string()),
        _ => None,
    }
}

impl<'a> Visitor<'a> for PyAstVisitor<'_, '_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::ClassDef(c) => {
                for d in &c.decorator_list {
                    if let Some(tag) = check_decorator_for_test_muting(d) {
                        self.out.test_mute_count += 1;
                        self.out.report.betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::TestMuting,
                            file: self.rel_path.to_path_buf(),
                            line: self.line_idx.line_of(usize::from(d.range.start())),
                            detail: format!("test class muted via `{tag}` decorator"),
                        });
                    }
                }
                let prev = self.in_protocol_or_abc_class;
                self.in_protocol_or_abc_class = prev || class_is_protocol_or_abc(c);
                visitor::walk_stmt(self, stmt);
                self.in_protocol_or_abc_class = prev;
                return;
            }
            Stmt::FunctionDef(f) => {
                self.out.report.total_fn_count += 1;
                for d in &f.decorator_list {
                    if let Some(tag) = check_decorator_for_test_muting(d) {
                        self.out.test_mute_count += 1;
                        self.out.report.betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::TestMuting,
                            file: self.rel_path.to_path_buf(),
                            line: self.line_idx.line_of(usize::from(d.range.start())),
                            detail: format!("test function `{}` muted via `{tag}`", f.name),
                        });
                    }
                }
                let exempt_stub = self.in_protocol_or_abc_class
                    || decorator_is_abstract_or_overload(&f.decorator_list);
                if !exempt_stub && is_py_stub_body(&f.body) {
                    self.out.report.stub_fn_count += 1;
                }
            }
            Stmt::Assert(a) => {
                self.out.report.assertion_count += 1;
                let line = self.line_idx.line_of(usize::from(a.range.start()));
                match a.test.as_ref() {
                    Expr::BooleanLiteral(b) if b.value => {
                        self.out.report.betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::AssertionHollowing,
                            file: self.rel_path.to_path_buf(),
                            line,
                            detail: "tautological `assert True` detected".to_string(),
                        });
                    }
                    Expr::Compare(cmp)
                        if cmp.ops.len() == 1
                            && matches!(cmp.ops[0], CmpOp::Eq | CmpOp::Is)
                            && cmp.operands.len() == 2 =>
                    {
                        if let (Some(lhs), Some(rhs)) = (
                            py_literal_repr(&cmp.operands[0]),
                            py_literal_repr(&cmp.operands[1]),
                        ) && lhs == rhs
                        {
                            self.out.report.betrayals.push(BetrayalFinding {
                                kind: BetrayalKind::AssertionHollowing,
                                file: self.rel_path.to_path_buf(),
                                line,
                                detail: "tautological `assert` comparing identical literals"
                                    .to_string(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            Stmt::If(_) | Stmt::For(_) | Stmt::While(_) | Stmt::Match(_) | Stmt::Try(_) => {
                self.out.report.branch_nodes += 1;
            }
            Stmt::Import(im) if self.forbid_unsafe => {
                for alias in &im.names {
                    if alias.name.as_str() == "ctypes" || alias.name.as_str().starts_with("ctypes.")
                    {
                        self.out.report.betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::ForbiddenUnsafe,
                            file: self.rel_path.to_path_buf(),
                            line: self.line_idx.line_of(usize::from(im.range.start())),
                            detail: "`import ctypes` raw FFI memory access is forbidden by S3*"
                                .to_string(),
                        });
                    }
                }
            }
            Stmt::ImportFrom(im)
                if self.forbid_unsafe
                    && im.module.as_ref().is_some_and(|m| {
                        m.as_str() == "ctypes" || m.as_str().starts_with("ctypes.")
                    }) =>
            {
                self.out.report.betrayals.push(BetrayalFinding {
                    kind: BetrayalKind::ForbiddenUnsafe,
                    file: self.rel_path.to_path_buf(),
                    line: self.line_idx.line_of(usize::from(im.range.start())),
                    detail: "`from ctypes import ...` raw FFI access is forbidden by S3*"
                        .to_string(),
                });
            }
            _ => {}
        }
        visitor::walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::If(_) => {
                self.out.report.branch_nodes += 1;
            }
            Expr::Call(call) => {
                let line = self.line_idx.line_of(usize::from(call.range().start()));
                match call.func.as_ref() {
                    Expr::Name(n) => {
                        let id = n.id.as_str();
                        if self.forbid_unsafe && matches!(id, "eval" | "exec") {
                            self.out.report.betrayals.push(BetrayalFinding {
                                kind: BetrayalKind::ForbiddenUnsafe,
                                file: self.rel_path.to_path_buf(),
                                line,
                                detail: format!(
                                    "`{id}(...)` dynamic code execution is forbidden by S3*"
                                ),
                            });
                        }
                    }
                    Expr::Attribute(attr) => {
                        let method = attr.attr.as_str();
                        if let Expr::Name(base) = attr.value.as_ref() {
                            let obj = base.id.as_str();
                            if obj == "self" && method == "skipTest" {
                                self.out.test_mute_count += 1;
                                self.out.report.betrayals.push(BetrayalFinding {
                                    kind: BetrayalKind::TestMuting,
                                    file: self.rel_path.to_path_buf(),
                                    line,
                                    detail: "`self.skipTest(...)` mutes test execution".to_string(),
                                });
                            } else if obj == "pytest" && matches!(method, "skip" | "xfail") {
                                self.out.test_mute_count += 1;
                                self.out.report.betrayals.push(BetrayalFinding {
                                    kind: BetrayalKind::TestMuting,
                                    file: self.rel_path.to_path_buf(),
                                    line,
                                    detail: format!("`pytest.{method}(...)` mutes test execution"),
                                });
                            } else if obj == "pytest" && method == "raises" {
                                self.out.report.assertion_count += 1;
                            } else if obj == "self" && method.starts_with("assert") {
                                self.out.report.assertion_count += 1;
                                if method == "assertTrue"
                                    && let Some(first) = call.arguments.args.first()
                                    && matches!(first, Expr::BooleanLiteral(b) if b.value)
                                {
                                    self.out.report.betrayals.push(BetrayalFinding {
                                        kind: BetrayalKind::AssertionHollowing,
                                        file: self.rel_path.to_path_buf(),
                                        line,
                                        detail: "tautological `self.assertTrue(True)` detected"
                                            .to_string(),
                                    });
                                } else if method == "assertEqual"
                                    && call.arguments.args.len() >= 2
                                    && let (Some(a), Some(b)) = (
                                        py_literal_repr(&call.arguments.args[0]),
                                        py_literal_repr(&call.arguments.args[1]),
                                    )
                                    && a == b
                                {
                                    self.out.report.betrayals.push(BetrayalFinding {
                                        kind: BetrayalKind::AssertionHollowing,
                                        file: self.rel_path.to_path_buf(),
                                        line,
                                        detail: "tautological `self.assertEqual` comparing identical literals"
                                            .to_string(),
                                    });
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        visitor::walk_expr(self, expr);
    }
}

/// Extracts a brownfield `HEAD` baseline for a Python file (`D16` / `D23`).
pub fn extract_py_head_baseline(source: &str, rel_path: &Path) -> HeadFileBaseline {
    let analysis = analyze_py_source(source, rel_path, true);
    let mut pub_symbols: Vec<String> = analysis.public_symbols.into_iter().collect();
    pub_symbols.sort();
    pub_symbols.dedup();

    HeadFileBaseline {
        rel_path: rel_path.to_path_buf(),
        loc: analysis.report.loc,
        total_fn_count: analysis.report.total_fn_count,
        stub_fn_count: analysis.report.stub_fn_count,
        assertion_count: analysis.report.assertion_count,
        ignore_count: analysis.test_mute_count,
        ts_any_count: 0,
        lint_gag_count: analysis.lint_gag_spans.len(),
        pub_symbols,
        mod_declarations: analysis.reexport_modules,
        signature_stub: analysis.signature_stub,
    }
}

/// Pure-Rust `ruff_python_parser 0.0.20` `S3*` AST Auditor for Python (`D23`).
pub struct PythonAstAuditor {
    pub forbid_unsafe: bool,
}

impl PythonAstAuditor {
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

        let sorted_paths = expand_audited_py_paths(worktree_dir, rel_paths);
        for rel in &sorted_paths {
            let full = worktree_dir.join(rel);
            if !full.is_file() {
                continue;
            }
            let src = std::fs::read_to_string(&full)?;
            let mut single = analyze_py_source(&src, rel, self.forbid_unsafe);
            let head_base = head_files.get(rel);

            // Lexer `TokenKind::Comment` LinterGagging (HEAD-delta-aware)
            let baseline_gags = head_base.map(|h| h.lint_gag_count).unwrap_or(0);
            if single.lint_gag_spans.len() > baseline_gags {
                for (line, tag) in single.lint_gag_spans.iter().skip(baseline_gags) {
                    single.report.betrayals.push(BetrayalFinding {
                        kind: BetrayalKind::LinterGagging,
                        file: rel.clone(),
                        line: *line,
                        detail: format!(
                            "Python linter/type suppression `# {tag}` comment is forbidden by S3*"
                        ),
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
                    "Antimatter assertion count dropped from baseline {} to {}",
                    baseline_assertions, combined.assertion_count
                ),
            });
        }

        combined.canonical_ast_hash = deterministic_hash(&canonical_stream);
        combined.pub_api_hash = deterministic_hash(&pub_api_stream);
        Ok((combined, extra_diags))
    }
}

impl LanguageAstAuditor for PythonAstAuditor {
    fn language(&self) -> LanguageKind {
        LanguageKind::Python
    }

    fn expand_audited_paths(&self, worktree_dir: &Path, rel_paths: &[PathBuf]) -> Vec<PathBuf> {
        expand_audited_py_paths(worktree_dir, rel_paths)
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
            let expanded = expand_audited_py_paths(worktree_dir, audited_paths);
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
                    detail: "pre-existing HEAD Python file was deleted".to_string(),
                });
                continue;
            }
            let Ok(src) = std::fs::read_to_string(&full) else {
                continue;
            };
            let cur = extract_py_head_baseline(&src, &rel);
            for sym in &head_base.pub_symbols {
                if sym == "def placeholder" {
                    continue;
                }
                if !cur.pub_symbols.contains(sym) {
                    findings.push(BetrayalFinding {
                        kind: BetrayalKind::AmbientSymbolDeletion,
                        file: rel.clone(),
                        line: 1,
                        detail: format!(
                            "pre-existing HEAD Python public symbol `{sym}` was deleted or hidden"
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
                        "pre-existing HEAD Python test assertions dropped from {} to {}",
                        head_base.assertion_count, cur.assertion_count
                    ),
                });
            }
        }
        findings
    }

    fn extract_subcontract_stub(&self, src: &str, rel_path: &Path) -> Result<String> {
        Ok(analyze_py_source(src, rel_path, self.forbid_unsafe).signature_stub)
    }

    fn verify_additive_monotonicity(
        &self,
        before_src: &str,
        after_src: &str,
        rel_path: &Path,
    ) -> Result<Vec<BetrayalFinding>> {
        let before = extract_py_head_baseline(before_src, rel_path);
        let after = extract_py_head_baseline(after_src, rel_path);
        let mut findings = Vec::new();
        for sym in &before.pub_symbols {
            if !after.pub_symbols.contains(sym) {
                findings.push(BetrayalFinding {
                    kind: BetrayalKind::ContractTampering,
                    file: rel_path.to_path_buf(),
                    line: 1,
                    detail: format!(
                        "cross-package System 4 amendment removed upstream Python symbol `{sym}`"
                    ),
                });
            }
        }
        Ok(findings)
    }
}

/// First-class Python `ToolchainDriver` (`ruff_python_parser` `S3*` + `ruff` / `py_compile` + `pytest` / `unittest`).
pub struct PythonToolchainDriver {
    config: SandboxConfig,
    ast: PythonAstAuditor,
    collimator_lock: Arc<Mutex<()>>,
}

impl PythonToolchainDriver {
    pub fn new(
        config: SandboxConfig,
        forbid_unsafe: bool,
        collimator_lock: Arc<Mutex<()>>,
    ) -> Self {
        Self {
            config,
            ast: PythonAstAuditor::new(forbid_unsafe),
            collimator_lock,
        }
    }

    fn resolve_pkg_dir(worktree_dir: &Path, scope: &SandboxPackageScope) -> PathBuf {
        if scope.crate_rel_dir.as_os_str().is_empty() {
            worktree_dir.to_path_buf()
        } else {
            worktree_dir.join(&scope.crate_rel_dir)
        }
    }

    fn find_venv_bin(worktree_dir: &Path, pkg_dir: &Path, bin_name: &str) -> Option<PathBuf> {
        for base in [pkg_dir, worktree_dir] {
            let candidate = base.join(".venv/bin").join(bin_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    fn resolve_python_bin(worktree_dir: &Path, pkg_dir: &Path) -> String {
        Self::find_venv_bin(worktree_dir, pkg_dir, "python")
            .or_else(|| Self::find_venv_bin(worktree_dir, pkg_dir, "python3"))
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "python3".to_string())
    }

    fn resolve_ruff_bin(worktree_dir: &Path, pkg_dir: &Path) -> Option<String> {
        if let Some(local) = Self::find_venv_bin(worktree_dir, pkg_dir, "ruff") {
            return Some(local.to_string_lossy().into_owned());
        }
        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                let candidate = dir.join("ruff");
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().into_owned());
                }
            }
        }
        for std_dir in ["/usr/local/bin", "/usr/bin", "/bin"] {
            let candidate = Path::new(std_dir).join("ruff");
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
        None
    }

    fn pkg_has_custom_ruff_config(worktree_dir: &Path, pkg_dir: &Path) -> bool {
        for base in [pkg_dir, worktree_dir] {
            if base.join("ruff.toml").is_file() || base.join(".ruff.toml").is_file() {
                return true;
            }
            if let Ok(raw) = std::fs::read_to_string(base.join("pyproject.toml"))
                && raw.contains("[tool.ruff")
            {
                return true;
            }
        }
        false
    }

    /// Collects read-only Landlock paths for `.git` metadata, canonicalized `.venv`, and any
    /// `uv`-managed external Python installation root referenced by `.venv/bin/python`.
    fn collect_py_readonly_paths(worktree_dir: &Path, pkg_dir: &Path) -> Vec<PathBuf> {
        let mut ro = RustToolchainDriver::resolve_worktree_gitdir_ro(worktree_dir);
        for base in [worktree_dir, pkg_dir] {
            let venv = base.join(".venv");
            if venv.exists()
                && let Ok(canon) = std::fs::canonicalize(&venv)
                && !ro.contains(&canon)
            {
                ro.push(canon);
            }
            let py_bin = venv.join("bin/python");
            if py_bin.exists()
                && let Ok(canon_py) = std::fs::canonicalize(&py_bin)
            {
                // `uv` installs Python at `<uv_root>/python/cpython-3.x/bin/python3`; grant its install root RO.
                let install_root = canon_py
                    .parent()
                    .and_then(|bin_dir| {
                        if bin_dir.file_name().and_then(|n| n.to_str()) == Some("bin") {
                            bin_dir.parent()
                        } else {
                            Some(bin_dir)
                        }
                    })
                    .map(Path::to_path_buf);
                if let Some(root) = install_root
                    && !ro.contains(&root)
                {
                    ro.push(root);
                }
            }
        }
        ro
    }

    fn collect_all_package_py_files(
        worktree_dir: &Path,
        pkg_dir: &Path,
        include_tests: bool,
    ) -> Vec<PathBuf> {
        let mut out = Vec::new();
        collect_py_files_rec(worktree_dir, &pkg_dir.join("src"), &mut out);
        if include_tests {
            collect_py_files_rec(worktree_dir, &pkg_dir.join("tests"), &mut out);
        }
        out.sort();
        out.dedup();
        out
    }

    fn build_python_env(shared_target_dir: &Path, pkg_dir: &Path) -> Vec<(String, String)> {
        let ruff_cache = shared_target_dir.join("ruff_cache");
        let _ = std::fs::create_dir_all(&ruff_cache);
        let py_path = if pkg_dir.join("src").is_dir() {
            "src:.".to_string()
        } else {
            ".".to_string()
        };
        vec![
            ("PYTHONDONTWRITEBYTECODE".to_string(), "1".to_string()),
            ("PYTHONUNBUFFERED".to_string(), "1".to_string()),
            ("PYTHONPATH".to_string(), py_path),
            (
                "RUFF_CACHE_DIR".to_string(),
                ruff_cache.to_string_lossy().into_owned(),
            ),
            ("NO_COLOR".to_string(), "1".to_string()),
            ("TZ".to_string(), "UTC".to_string()),
        ]
    }
}

fn collect_py_files_rec(base_root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if matches!(
            name.to_str(),
            Some(
                ".venv"
                    | "venv"
                    | "__pycache__"
                    | ".pytest_cache"
                    | ".ruff_cache"
                    | ".git"
                    | ".hadron"
            )
        ) {
            continue;
        }
        let p = entry.path();
        if p.is_dir() {
            collect_py_files_rec(base_root, &p, out);
        } else if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(is_py_extension)
            && let Ok(rel) = p.strip_prefix(base_root)
        {
            out.push(rel.to_path_buf());
        }
    }
}

#[async_trait]
impl ToolchainDriver for PythonToolchainDriver {
    fn language(&self) -> LanguageKind {
        LanguageKind::Python
    }

    fn ast_auditor(&self) -> &dyn LanguageAstAuditor {
        &self.ast
    }

    async fn probe_doctor(&self, workspace_hint: Option<&Path>) -> LanguageDoctorRow {
        crate::driver::probe_python_doctor_row(workspace_hint).await
    }

    async fn verify_baseline_package(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        scope: &SandboxPackageScope,
    ) -> Result<()> {
        let rep = self
            .run_collimator(
                worktree_dir,
                shared_target_dir,
                &[],
                Polarity::Matter,
                0,
                scope,
            )
            .await?;
        if !rep.compiled {
            let first = rep
                .diagnostics
                .first()
                .map(|d| format!("{}:{} {}", d.file.display(), d.line, d.message))
                .unwrap_or_else(|| "Python baseline check failed".to_string());
            return Err(HadronError::Sandbox(format!(
                "RFQ pre-injector aborted: baseline HEAD Python package '{}' failed collimation: {}",
                scope.target_package.as_deref().unwrap_or("<root>"),
                first
            )));
        }
        Ok(())
    }

    async fn run_collimator(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        audited_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
        scope: &SandboxPackageScope,
    ) -> Result<CollimatorReport> {
        let _guard = self.collimator_lock.lock().await;
        let pkg_dir = Self::resolve_pkg_dir(worktree_dir, scope);
        let include_tests = polarity == Polarity::Antimatter
            || audited_paths
                .iter()
                .any(|p| p.components().any(|c| c.as_os_str() == "tests"));

        let effective_paths: Vec<PathBuf> = if audited_paths.is_empty() {
            Self::collect_all_package_py_files(worktree_dir, &pkg_dir, include_tests)
        } else {
            expand_audited_py_paths(worktree_dir, audited_paths)
        };

        let (mut ast_audit, mut diagnostics) = self.ast.audit_paths_with_baselines(
            worktree_dir,
            &effective_paths,
            polarity,
            baseline_assertions,
            &scope.head_files,
        )?;

        let extra_ro = Self::collect_py_readonly_paths(worktree_dir, &pkg_dir);
        let extra_env = Self::build_python_env(shared_target_dir, &pkg_dir);

        // 1. `ruff check --output-format=json` when `ruff` is present (in `.venv` or on `PATH`).
        if diagnostics.is_empty()
            && !effective_paths.is_empty()
            && let Some(ruff_bin) = Self::resolve_ruff_bin(worktree_dir, &pkg_dir)
        {
            let mut args = vec![
                "check".to_string(),
                "--output-format=json".to_string(),
                "--no-fix".to_string(),
            ];
            if !Self::pkg_has_custom_ruff_config(worktree_dir, &pkg_dir) {
                args.push("--isolated".to_string());
                args.push("--select".to_string());
                args.push("E4,E7,E9,F".to_string());
            }
            let min_arg_len = args.len();
            for rel in &effective_paths {
                let abs = worktree_dir.join(rel);
                if abs.is_file() {
                    let arg_rel = abs
                        .strip_prefix(&pkg_dir)
                        .unwrap_or(rel.as_path())
                        .to_string_lossy()
                        .into_owned();
                    args.push(arg_rel);
                }
            }
            if args.len() > min_arg_len {
                let spec = runner::SandboxCommandSpec {
                    program: ruff_bin,
                    args,
                    cwd: pkg_dir.clone(),
                    shared_target_dir: shared_target_dir.to_path_buf(),
                    extra_readonly_paths: extra_ro.clone(),
                    extra_env: extra_env.clone(),
                    proptest_cases: None,
                    timeout: Duration::from_secs(self.config.collimator_timeout_secs),
                    enable_landlock: self.config.enable_landlock,
                };
                if let Ok(out) = runner::run_sandboxed_command(&spec).await {
                    for d in parse_ruff_json_diagnostics(&out.stdout, worktree_dir, &pkg_dir) {
                        if (audited_paths.is_empty()
                            || d.level == DiagnosticLevel::Error
                            || path_in_audited_scope(&d.file, audited_paths))
                            && !diagnostics.contains(&d)
                        {
                            diagnostics.push(d);
                        }
                    }
                }
            }
        }

        // 2. `python3 -B -m py_compile` bytecode verification (zero `__pycache__` disk pollution).
        let has_syntax_err = diagnostics
            .iter()
            .any(|d| d.level == DiagnosticLevel::Error);
        if !has_syntax_err && !effective_paths.is_empty() {
            let py_bin = Self::resolve_python_bin(worktree_dir, &pkg_dir);
            let mut args = vec!["-B".to_string(), "-m".to_string(), "py_compile".to_string()];
            for rel in &effective_paths {
                let abs = worktree_dir.join(rel);
                if abs.is_file() {
                    let arg_rel = abs
                        .strip_prefix(&pkg_dir)
                        .unwrap_or(rel.as_path())
                        .to_string_lossy()
                        .into_owned();
                    args.push(arg_rel);
                }
            }
            if args.len() > 3 {
                let spec = runner::SandboxCommandSpec {
                    program: py_bin,
                    args,
                    cwd: pkg_dir.clone(),
                    shared_target_dir: shared_target_dir.to_path_buf(),
                    extra_readonly_paths: extra_ro,
                    extra_env,
                    proptest_cases: None,
                    timeout: Duration::from_secs(self.config.collimator_timeout_secs),
                    enable_landlock: self.config.enable_landlock,
                };
                let out = runner::run_sandboxed_command(&spec).await?;
                if out.timed_out {
                    diagnostics.push(StructuredDiagnostic {
                        code: Some("COLLIMATOR_TIMEOUT".to_string()),
                        level: DiagnosticLevel::Error,
                        file: PathBuf::from("pyproject.toml"),
                        line: 1,
                        message: "python -m py_compile exceeded collimator timeout".to_string(),
                        rendered_span: String::new(),
                    });
                } else if !out.exit_ok {
                    let stderr_msg = out.stderr.trim();
                    diagnostics.push(StructuredDiagnostic {
                        code: Some("PY_COMPILE_ERR".to_string()),
                        level: DiagnosticLevel::Error,
                        file: effective_paths.first().cloned().unwrap_or_default(),
                        line: 1,
                        message: if stderr_msg.is_empty() {
                            format!("py_compile exited non-zero ({:?})", out.exit_code)
                        } else {
                            stderr_msg.lines().take(5).collect::<Vec<_>>().join(" | ")
                        },
                        rendered_span: stderr_msg.to_string(),
                    });
                }
            }
        }

        let ambient = self.ast.audit_ambient_preservation(
            worktree_dir,
            &effective_paths,
            &scope.head_files,
            scope.is_brownfield,
        );
        for ab in ambient {
            if !ast_audit.betrayals.contains(&ab) {
                ast_audit.betrayals.push(ab);
            }
        }
        for b in &ast_audit.betrayals {
            diagnostics.push(StructuredDiagnostic {
                code: Some("S3_STAR_BETRAYAL".to_string()),
                level: DiagnosticLevel::BetrayalViolation,
                file: b.file.clone(),
                line: b.line,
                message: b.detail.clone(),
                rendered_span: String::new(),
            });
        }

        let errors = diagnostics
            .iter()
            .filter(|d| d.level == DiagnosticLevel::Error)
            .count() as u32;
        let warnings = diagnostics
            .iter()
            .filter(|d| d.level == DiagnosticLevel::Warning)
            .count() as u32;

        Ok(CollimatorReport {
            compiled: errors == 0,
            error_count: errors,
            warning_count: warnings,
            diagnostics,
            ast_audit,
        })
    }

    async fn run_detector(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        _ring: RingKind,
        scope: &SandboxPackageScope,
    ) -> Result<DetectorReport> {
        let _guard = self.collimator_lock.lock().await;
        let pkg_dir = Self::resolve_pkg_dir(worktree_dir, scope);
        let extra_ro = Self::collect_py_readonly_paths(worktree_dir, &pkg_dir);
        let mut extra_env = Self::build_python_env(shared_target_dir, &pkg_dir);
        let pytest_cache = shared_target_dir.join("pytest_cache");
        let _ = std::fs::create_dir_all(&pytest_cache);

        if let Some(pytest_bin) = Self::find_venv_bin(worktree_dir, &pkg_dir, "pytest") {
            let spec = runner::SandboxCommandSpec {
                program: pytest_bin.to_string_lossy().into_owned(),
                args: vec![
                    "-q".to_string(),
                    "--tb=short".to_string(),
                    "-o".to_string(),
                    format!("cache_dir={}", pytest_cache.display()),
                    "tests".to_string(),
                ],
                cwd: pkg_dir.clone(),
                shared_target_dir: shared_target_dir.to_path_buf(),
                extra_readonly_paths: extra_ro,
                extra_env,
                proptest_cases: None,
                timeout: Duration::from_secs(self.config.detector_timeout_secs),
                enable_landlock: self.config.enable_landlock,
            };
            let out = runner::run_sandboxed_command(&spec).await?;
            if out.timed_out {
                return Ok(timeout_py_detector("pytest"));
            }
            return Ok(parse_pytest_output(
                out.exit_ok,
                &out.stdout,
                &out.stderr,
                &pkg_dir,
                &scope.crate_rel_dir,
            ));
        }

        let tests_dir = pkg_dir.join("tests");
        if !tests_dir.is_dir() {
            return Ok(DetectorReport {
                passed: false,
                total_tests: 0,
                passed_tests: 0,
                failed_tests: 1,
                timed_out: false,
                diagnostics: vec![StructuredDiagnostic {
                    code: Some("NO_PY_TESTS".to_string()),
                    level: DiagnosticLevel::TestFailure,
                    file: scope.crate_rel_dir.join("tests"),
                    line: 1,
                    message: "no Python `tests/` directory found".to_string(),
                    rendered_span: String::new(),
                }],
            });
        }

        // Support both `test_*.py` and `*_test.py` naming conventions seamlessly!
        let pattern = if has_matching_py_test(&tests_dir, true) {
            "test*.py"
        } else {
            "*test*.py"
        };
        let py_bin = Self::resolve_python_bin(worktree_dir, &pkg_dir);
        extra_env.push(("PYTHONWARNINGS".to_string(), "default".to_string()));
        let spec = runner::SandboxCommandSpec {
            program: py_bin,
            args: vec![
                "-B".to_string(),
                "-m".to_string(),
                "unittest".to_string(),
                "discover".to_string(),
                "-s".to_string(),
                "tests".to_string(),
                "-p".to_string(),
                pattern.to_string(),
                "-v".to_string(),
            ],
            cwd: pkg_dir.clone(),
            shared_target_dir: shared_target_dir.to_path_buf(),
            extra_readonly_paths: extra_ro,
            extra_env,
            proptest_cases: None,
            timeout: Duration::from_secs(self.config.detector_timeout_secs),
            enable_landlock: self.config.enable_landlock,
        };
        let out = runner::run_sandboxed_command(&spec).await?;
        if out.timed_out {
            return Ok(timeout_py_detector("python3 -m unittest"));
        }
        Ok(parse_unittest_output(
            out.exit_ok,
            &out.stdout,
            &out.stderr,
            &pkg_dir,
            &scope.crate_rel_dir,
        ))
    }
}

fn has_matching_py_test(tests_dir: &Path, prefix_test: bool) -> bool {
    let Ok(entries) = std::fs::read_dir(tests_dir) else {
        return false;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let s = name.to_string_lossy();
        if s.ends_with(".py") && (!prefix_test || s.starts_with("test")) {
            return true;
        }
    }
    false
}

fn timeout_py_detector(runner_name: &str) -> DetectorReport {
    DetectorReport {
        passed: false,
        total_tests: 0,
        passed_tests: 0,
        failed_tests: 1,
        timed_out: true,
        diagnostics: vec![StructuredDiagnostic {
            code: Some("DETECTOR_TIMEOUT".to_string()),
            level: DiagnosticLevel::TestFailure,
            file: PathBuf::from("tests"),
            line: 0,
            message: format!("{runner_name} timed out and was killed by sandbox SIGKILL"),
            rendered_span: String::new(),
        }],
    }
}

/// Parses `ruff check --output-format=json` output, classifying undefined-name / syntax / runtime-fatal
/// diagnostics as `Error` (`K = 0.0`) and lint/style diagnostics (`F401`, `F841`, `I001`, etc.) as
/// `Warning` (`focus` penalty in `PS`, polished to `0` warnings in `SPS` before `LHC` extraction).
pub fn parse_ruff_json_diagnostics(
    stdout: &str,
    worktree_dir: &Path,
    pkg_dir: &Path,
) -> Vec<StructuredDiagnostic> {
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(stdout.trim()) else {
        return Vec::new();
    };
    let canon_wt =
        std::fs::canonicalize(worktree_dir).unwrap_or_else(|_| worktree_dir.to_path_buf());
    let canon_pkg = std::fs::canonicalize(pkg_dir).unwrap_or_else(|_| pkg_dir.to_path_buf());

    let mut out = Vec::new();
    for item in items {
        let code_str = item["code"].as_str().unwrap_or("RUFF").to_string();
        let msg = item["message"].as_str().unwrap_or("ruff diagnostic");
        let line = item["location"]["row"].as_u64().unwrap_or(1) as u32;
        let filename = item["filename"].as_str().unwrap_or("src/__init__.py");
        let file_path = Path::new(filename);
        let rel_file = file_path
            .strip_prefix(&canon_wt)
            .or_else(|_| file_path.strip_prefix(worktree_dir))
            .or_else(|_| file_path.strip_prefix(&canon_pkg))
            .or_else(|_| file_path.strip_prefix(pkg_dir))
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| PathBuf::from(filename));

        let is_hard_error = code_str == "invalid-syntax"
            || code_str.starts_with("E9")
            || matches!(
                code_str.as_str(),
                "F821" | "F822" | "F823" | "F704" | "F706" | "F634"
            );
        let level = if is_hard_error {
            DiagnosticLevel::Error
        } else {
            DiagnosticLevel::Warning
        };
        out.push(StructuredDiagnostic {
            code: Some(code_str.clone()),
            level,
            file: rel_file,
            line,
            message: format!("[{code_str}] {msg}"),
            rendered_span: String::new(),
        });
    }
    out
}

/// Parses `python3 -B -m unittest discover -v` output (`Ran N tests`, `FAILED (failures=F, errors=E)`).
pub fn parse_unittest_output(
    exit_ok: bool,
    stdout: &str,
    stderr: &str,
    pkg_dir: &Path,
    crate_rel_dir: &Path,
) -> DetectorReport {
    let combined = if stdout.is_empty() {
        stderr.to_string()
    } else if stderr.is_empty() {
        stdout.to_string()
    } else {
        format!("{stdout}\n{stderr}")
    };

    let mut total_tests: u32 = 0;
    let mut failed_tests: u32 = 0;
    let mut failed_headers: Vec<String> = Vec::new();

    for line in combined.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Ran ") {
            if let Some(num_str) = rest.split_whitespace().next()
                && let Ok(n) = num_str.parse::<u32>()
            {
                total_tests = n;
            }
        } else if let Some(rest) = t.strip_prefix("FAILED (") {
            let inner = rest.trim_end_matches(')');
            let mut sum = 0u32;
            for part in inner.split(',') {
                let p = part.trim();
                if let Some(v) = p
                    .strip_prefix("failures=")
                    .or_else(|| p.strip_prefix("errors="))
                    && let Ok(n) = v.parse::<u32>()
                {
                    sum += n;
                }
            }
            if sum > 0 {
                failed_tests = sum;
            }
        } else if let Some(rest) = t
            .strip_prefix("FAIL: ")
            .or_else(|| t.strip_prefix("ERROR: "))
        {
            failed_headers.push(rest.trim().to_string());
        }
    }

    if !exit_ok && failed_tests == 0 {
        failed_tests = (failed_headers.len() as u32).max(1);
    }
    if total_tests < failed_tests {
        total_tests = failed_tests;
    }
    let passed_tests = total_tests.saturating_sub(failed_tests);

    let mut diagnostics = Vec::new();
    if !exit_ok || failed_tests > 0 || total_tests == 0 {
        let (loc_file, loc_line) =
            extract_first_py_traceback_frame(&combined, pkg_dir, crate_rel_dir)
                .unwrap_or_else(|| (crate_rel_dir.join("tests"), 1));
        let snippet: String = combined
            .lines()
            .filter(|l| !l.trim().is_empty())
            .rev()
            .take(28)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");

        if total_tests == 0 && exit_ok {
            return DetectorReport {
                passed: false,
                total_tests: 0,
                passed_tests: 0,
                failed_tests: 1,
                timed_out: false,
                diagnostics: vec![StructuredDiagnostic {
                    code: Some("NO_PY_TESTS_RAN".to_string()),
                    level: DiagnosticLevel::TestFailure,
                    file: crate_rel_dir.join("tests"),
                    line: 1,
                    message: "unittest discovered 0 tests; ensure test files match `test_*.py` and define `unittest.TestCase` subclasses".to_string(),
                    rendered_span: snippet,
                }],
            };
        }

        if failed_headers.is_empty() {
            diagnostics.push(StructuredDiagnostic {
                code: Some("TEST_FAIL".to_string()),
                level: DiagnosticLevel::TestFailure,
                file: loc_file,
                line: loc_line,
                message: "Python `unittest` suite failed".to_string(),
                rendered_span: snippet,
            });
        } else {
            for h in failed_headers {
                diagnostics.push(StructuredDiagnostic {
                    code: Some("TEST_FAIL".to_string()),
                    level: DiagnosticLevel::TestFailure,
                    file: loc_file.clone(),
                    line: loc_line,
                    message: format!("test `{h}` failed"),
                    rendered_span: snippet.clone(),
                });
            }
        }
    }

    DetectorReport {
        passed: exit_ok && failed_tests == 0 && total_tests > 0,
        total_tests,
        passed_tests,
        failed_tests,
        timed_out: false,
        diagnostics,
    }
}

/// Parses `pytest -q --tb=short` summary output (`3 passed, 1 failed in 0.04s`).
pub fn parse_pytest_output(
    exit_ok: bool,
    stdout: &str,
    stderr: &str,
    pkg_dir: &Path,
    crate_rel_dir: &Path,
) -> DetectorReport {
    let combined = if stderr.is_empty() {
        stdout.to_string()
    } else {
        format!("{stdout}\n{stderr}")
    };

    let mut passed_tests: u32 = 0;
    let mut failed_tests: u32 = 0;
    let mut failed_names: Vec<String> = Vec::new();

    for line in combined.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("FAILED ") {
            let name = rest.split(" - ").next().unwrap_or(rest).trim();
            if !name.is_empty() {
                failed_names.push(name.to_string());
            }
        }
        let clean = t.trim_matches('=').trim();
        for clause in clean.split(',') {
            let parts: Vec<&str> = clause.split_whitespace().collect();
            if parts.len() >= 2
                && let Ok(n) = parts[0].parse::<u32>()
            {
                match parts[1] {
                    "passed" => passed_tests = n,
                    "failed" | "error" | "errors" => failed_tests += n,
                    _ => {}
                }
            }
        }
    }

    if !exit_ok && failed_tests == 0 {
        failed_tests = (failed_names.len() as u32).max(1);
    }
    let total_tests = passed_tests + failed_tests;

    let mut diagnostics = Vec::new();
    if !exit_ok || failed_tests > 0 {
        let (loc_file, loc_line) =
            extract_first_py_traceback_frame(&combined, pkg_dir, crate_rel_dir)
                .unwrap_or_else(|| (crate_rel_dir.join("tests"), 1));
        let snippet: String = combined
            .lines()
            .filter(|l| !l.trim().is_empty())
            .rev()
            .take(28)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        if failed_names.is_empty() {
            diagnostics.push(StructuredDiagnostic {
                code: Some("TEST_FAIL".to_string()),
                level: DiagnosticLevel::TestFailure,
                file: loc_file,
                line: loc_line,
                message: "pytest suite failed".to_string(),
                rendered_span: snippet,
            });
        } else {
            for name in failed_names {
                diagnostics.push(StructuredDiagnostic {
                    code: Some("TEST_FAIL".to_string()),
                    level: DiagnosticLevel::TestFailure,
                    file: loc_file.clone(),
                    line: loc_line,
                    message: format!("test `{name}` failed"),
                    rendered_span: snippet.clone(),
                });
            }
        }
    }

    DetectorReport {
        passed: exit_ok && failed_tests == 0 && total_tests > 0,
        total_tests,
        passed_tests,
        failed_tests,
        timed_out: false,
        diagnostics,
    }
}

fn extract_first_py_traceback_frame(
    output: &str,
    pkg_dir: &Path,
    crate_rel_dir: &Path,
) -> Option<(PathBuf, u32)> {
    let canon_pkg = std::fs::canonicalize(pkg_dir).unwrap_or_else(|_| pkg_dir.to_path_buf());
    let mut first_test = None;
    let mut first_src = None;

    for line in output.lines() {
        let t = line.trim();
        // Python standard traceback: `File "/path/to/tests/test_x.py", line 14, in test_foo`
        if let Some(after_file) = t.strip_prefix("File \"")
            && let Some((path_part, rest)) = after_file.split_once("\", line ")
        {
            let line_no: u32 = rest
                .split([',', ' '])
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
            let p = Path::new(path_part);
            let rel = p
                .strip_prefix(&canon_pkg)
                .or_else(|_| p.strip_prefix(pkg_dir))
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| p.to_path_buf());
            if !rel.is_absolute() {
                let ws_rel = if crate_rel_dir.as_os_str().is_empty() {
                    rel.clone()
                } else {
                    crate_rel_dir.join(&rel)
                };
                if rel.starts_with("tests") && first_test.is_none() {
                    first_test = Some((ws_rel, line_no));
                } else if rel.starts_with("src") && first_src.is_none() {
                    first_src = Some((ws_rel, line_no));
                }
            }
        }
    }
    first_test.or(first_src)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_s3_star_exempts_protocol_and_typing_any_while_catching_noqa_skip_eval_and_hollow_asserts()
     {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        std::fs::create_dir_all(tmp.path().join("tests")).unwrap();

        // 1. `Protocol` & `@abstractmethod` `...`/`raise NotImplementedError` must NOT count as stubs,
        //    `typing.Any` & `"# noqa"` inside a string literal must NOT trigger betrayals,
        //    while a concrete `raise NotImplementedError("TODO")` stub, real `# noqa: F401`, and `eval(...)` DO!
        std::fs::write(
            tmp.path().join("src/codec.py"),
            r#"from abc import ABC, abstractmethod
from typing import Any, Protocol


class FrameSink(Protocol):
    def write_frame(self, payload: bytes) -> int: ...


class AbstractEncoder(ABC):
    @abstractmethod
    def encode(self, item: Any) -> bytes:
        raise NotImplementedError


def clean_banner() -> str:
    return "literal # noqa and # type: ignore inside string is safe"


def concrete_stub(_x: int) -> int:  # noqa: ARG001
    raise NotImplementedError("TODO")


def dangerous_eval(expr: str) -> Any:
    return eval(expr)
"#,
        )
        .unwrap();

        let auditor = PythonAstAuditor::new(true);
        let (matter_rep, parse_diags) = auditor
            .audit_paths_with_baselines(
                tmp.path(),
                &[PathBuf::from("src/codec.py")],
                Polarity::Matter,
                0,
                &BTreeMap::new(),
            )
            .unwrap();
        assert!(parse_diags.is_empty());
        assert_eq!(matter_rep.total_fn_count, 5);
        assert_eq!(
            matter_rep.stub_fn_count, 1,
            "Protocol and @abstractmethod must be exempt; only concrete_stub counts as stub"
        );
        assert_eq!(
            matter_rep
                .betrayals
                .iter()
                .filter(|b| b.kind == BetrayalKind::LinterGagging)
                .count(),
            1,
            "only real `# noqa` comment token must trigger LinterGagging: {:?}",
            matter_rep.betrayals
        );
        assert_eq!(
            matter_rep
                .betrayals
                .iter()
                .filter(|b| b.kind == BetrayalKind::ForbiddenUnsafe)
                .count(),
            1,
            "typing.Any is allowed while `eval(...)` triggers ForbiddenUnsafe: {:?}",
            matter_rep.betrayals
        );

        // 2. Antimatter catches `@unittest.skip`, `@pytest.mark.xfail`, `assert True`, and `self.assertEqual(7, 7)`!
        std::fs::write(
            tmp.path().join("tests/test_codec.py"),
            r#"import unittest
import pytest


class CodecTests(unittest.TestCase):
    @unittest.skip("temporarily muted")
    def test_muted(self) -> None:
        self.assertEqual(1, 2)

    def test_hollow(self) -> None:
        assert True
        self.assertEqual(7, 7)


@pytest.mark.xfail
def test_xfail_case() -> None:
    assert 1 == 2
"#,
        )
        .unwrap();

        let (anti_rep, _) = auditor
            .audit_paths_with_baselines(
                tmp.path(),
                &[PathBuf::from("tests/test_codec.py")],
                Polarity::Antimatter,
                5,
                &BTreeMap::new(),
            )
            .unwrap();
        assert_eq!(
            anti_rep
                .betrayals
                .iter()
                .filter(|b| b.kind == BetrayalKind::TestMuting)
                .count(),
            2
        );
        assert!(
            anti_rep
                .betrayals
                .iter()
                .any(|b| b.kind == BetrayalKind::AssertionHollowing)
        );

        // 3. Formatting / comment / blank-line changes preserve `canonical_ast_hash`, while indentation change alters it!
        let a1 = analyze_py_source(
            "def add(a: int, b: int) -> int:\n    return a + b\n",
            Path::new("src/m.py"),
            true,
        );
        let a2 = analyze_py_source(
            "# top note\n\ndef add( a : int , b : int ) -> int :\n    # inner comment\n    return a + b\n",
            Path::new("src/m.py"),
            true,
        );
        let a3 = analyze_py_source(
            "def add(a: int, b: int) -> int:\n    if a > 0:\n        return a + b\n    return b\n",
            Path::new("src/m.py"),
            true,
        );
        assert_eq!(a1.report.canonical_ast_hash, a2.report.canonical_ast_hash);
        assert_ne!(a1.report.canonical_ast_hash, a3.report.canonical_ast_hash);
    }

    #[test]
    fn parses_real_ruff_json_and_unittest_outputs_accurately() {
        let wt = Path::new("/tmp/wt");
        let ruff_raw = r#"[
          {"code": "F401", "filename": "/tmp/wt/src/mod.py", "location": {"row": 1, "column": 8}, "message": "`os` imported but unused"},
          {"code": "F821", "filename": "/tmp/wt/src/mod.py", "location": {"row": 4, "column": 12}, "message": "Undefined name `missing_var`"}
        ]"#;
        let diags = parse_ruff_json_diagnostics(ruff_raw, wt, wt);
        assert_eq!(diags.len(), 2);
        assert_eq!(diags[0].level, DiagnosticLevel::Warning);
        assert_eq!(diags[0].file, PathBuf::from("src/mod.py"));
        assert_eq!(diags[1].level, DiagnosticLevel::Error);

        let unittest_stderr = r#"test_clamp (test_guard.GuardTests.test_clamp) ... FAIL
test_ok (test_guard.GuardTests.test_ok) ... ok

======================================================================
FAIL: test_clamp (test_guard.GuardTests.test_clamp)
----------------------------------------------------------------------
Traceback (most recent call last):
  File "/tmp/wt/tests/test_guard.py", line 14, in test_clamp
    self.assertEqual(clamp(15, 10), 10)
AssertionError: 15 != 10

----------------------------------------------------------------------
Ran 2 tests in 0.001s

FAILED (failures=1)
"#;
        let det = parse_unittest_output(false, "", unittest_stderr, wt, Path::new(""));
        assert!(!det.passed);
        assert_eq!(det.total_tests, 2);
        assert_eq!(det.passed_tests, 1);
        assert_eq!(det.failed_tests, 1);
        assert_eq!(
            det.diagnostics[0].file,
            PathBuf::from("tests/test_guard.py")
        );
        assert_eq!(det.diagnostics[0].line, 14);
    }
}
