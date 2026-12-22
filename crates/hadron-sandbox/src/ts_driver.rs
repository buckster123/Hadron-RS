//! Pure-Rust TypeScript / JavaScript `ToolchainDriver` & `OxcTsAstAuditor` (`D23`, `v1.1-beta`).
//!
//! Powered by 100% pure-Rust `oxc_parser` / `oxc_ast` / `oxc_ast_visit` (zero C linking).
//! Enforces all 6 `S3*` `BetrayalKind` invariants (comment-trivia `LinterGagging`, polarity-scoped
//! & `HEAD`-delta-guarded `TsAnyPolicy`, `TestMuting`, `AssertionHollowing`, `eval`/`new Function`,
//! and brownfield `AmbientSymbolDeletion`), Node 22 native erasable-TypeScript & cross-file
//! `import type` Collimator pre-checks, and `Landlock`-contained `tsc` / `vitest` / `node --test`.

use crate::driver::{LanguageAstAuditor, RustToolchainDriver, ToolchainDriver};
use crate::{path_in_audited_scope, runner};
use ahash::RandomState;
use async_trait::async_trait;
use hadron_core::config::SandboxConfig;
use hadron_core::{
    AstAuditReport, BetrayalFinding, BetrayalKind, CollimatorReport, DetectorReport,
    DiagnosticLevel, HadronError, HeadFileBaseline, LanguageDoctorRow, LanguageKind, Polarity,
    Result, RingKind, SandboxPackageScope, StructuredDiagnostic, TsAnyPolicy,
};
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{SourceType, Span};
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

fn is_ts_extension(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"
    )
}

/// Expands unlocked Stage-1 Cytokinesis directory prefixes (`src/<stem>`) into single-depth `.ts`/`.tsx`/`.mts` files.
pub fn expand_audited_ts_paths(worktree_dir: &Path, rel_paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut expanded = Vec::new();
    for rel in rel_paths {
        if rel
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(is_ts_extension)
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
                            .is_some_and(is_ts_extension)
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
    line_starts: Vec<u32>,
}

impl ByteLineIndex {
    fn new(src: &str) -> Self {
        let mut line_starts = vec![0u32];
        for (idx, b) in src.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push((idx + 1) as u32);
            }
        }
        Self { line_starts }
    }

    fn line_of(&self, byte_offset: u32) -> u32 {
        match self.line_starts.binary_search(&byte_offset) {
            Ok(i) => (i + 1) as u32,
            Err(i) => i.max(1) as u32,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImportedSymbolRef {
    pub imported_name: String,
    pub is_type_only: bool,
    pub line: u32,
}

#[derive(Debug, Clone)]
pub struct RelativeImportEntry {
    pub specifier: String,
    pub decl_is_type_only: bool,
    pub named_imports: Vec<ImportedSymbolRef>,
    pub line: u32,
}

#[derive(Debug, Clone, Default)]
pub struct SingleTsFileAnalysis {
    pub report: AstAuditReport,
    pub canonical_tokens: String,
    pub pub_api_tokens: String,
    pub signature_stub: String,
    pub exported_values: BTreeSet<String>,
    pub exported_types: BTreeSet<String>,
    pub reexport_all_sources: Vec<String>,
    pub parse_errors: Vec<StructuredDiagnostic>,
    pub erasable_errors: Vec<StructuredDiagnostic>,
    pub relative_imports: Vec<RelativeImportEntry>,
    pub any_escape_spans: Vec<(u32, String)>,
    pub lint_gag_spans: Vec<(u32, String)>,
    pub test_mute_count: usize,
}

/// Parses and analyzes a single TypeScript / TSX / JS file using `oxc_parser` (`0` C deps).
pub fn analyze_ts_source(
    source: &str,
    rel_path: &Path,
    polarity: Polarity,
    native_node22_checks: bool,
) -> SingleTsFileAnalysis {
    let mut out = SingleTsFileAnalysis::default();
    let line_idx = ByteLineIndex::new(source);

    out.report.loc = source
        .lines()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with("//")
        })
        .count();

    let allocator = Allocator::default();
    let source_type = SourceType::from_path(rel_path).unwrap_or_else(|_| SourceType::ts());
    let parsed = Parser::new(&allocator, source, source_type).parse();

    for err in &parsed.diagnostics {
        let line = err
            .labels
            .as_ref()
            .first()
            .map(|ls| line_idx.line_of(ls.offset()))
            .unwrap_or(1);
        out.parse_errors.push(StructuredDiagnostic {
            code: Some("TS_PARSE_ERR".to_string()),
            level: DiagnosticLevel::Error,
            file: rel_path.to_path_buf(),
            line,
            message: err.message.to_string(),
            rendered_span: err.to_string(),
        });
    }

    // 1. Comment-trivia inspection (`program.comments`) — zero false-positives on string literals!
    let mut comment_ranges: Vec<(usize, usize)> = Vec::with_capacity(parsed.program.comments.len());
    for c in &parsed.program.comments {
        let start = (c.span.start as usize).min(source.len());
        let end = (c.span.end as usize).min(source.len());
        if start < end {
            comment_ranges.push((start, end));
            let text = &source[start..end];
            if let Some(tag) = detect_ts_comment_gag(text, polarity) {
                let line = line_idx.line_of(c.span.start);
                out.lint_gag_spans.push((line, tag));
            }
        }
    }
    comment_ranges.sort_by_key(|r| r.0);

    // Build comment-stripped, whitespace-normalized canonical token stream for `S2` cycle detection.
    out.canonical_tokens = strip_comments_and_collapse_ws(source, &comment_ranges);

    // 2. Top-level export & signature-stub inventory.
    let mut local_type_decls = BTreeSet::new();
    let mut local_value_decls = BTreeSet::new();
    collect_top_level_exports_and_stubs(
        source,
        &parsed.program,
        &mut local_type_decls,
        &mut local_value_decls,
        &mut out,
    );
    for v in &out.exported_values {
        out.pub_api_tokens.push_str("val:");
        out.pub_api_tokens.push_str(v);
        out.pub_api_tokens.push('\n');
    }
    for t in &out.exported_types {
        out.pub_api_tokens.push_str("type:");
        out.pub_api_tokens.push_str(t);
        out.pub_api_tokens.push('\n');
    }
    out.pub_api_tokens.push_str(&out.signature_stub);

    // 3. Full recursive `Visit` traversal for `S3*` betrayals, assertions, stubs, & Node-22 rules.
    let mut visitor = TsAstVisitor {
        source,
        rel_path,
        line_idx: &line_idx,
        native_node22_checks,
        in_constructor_depth: 0,
        out: &mut out,
    };
    visitor.visit_program(&parsed.program);

    out.report.canonical_ast_hash = deterministic_hash(&out.canonical_tokens);
    out.report.pub_api_hash = deterministic_hash(&out.pub_api_tokens);
    out
}

fn detect_ts_comment_gag(comment_text: &str, polarity: Polarity) -> Option<String> {
    let lower = comment_text.to_ascii_lowercase();
    for needle in [
        "@ts-ignore",
        "@ts-nocheck",
        "eslint-disable",
        "biome-ignore",
        "oxlint-disable",
    ] {
        if lower.contains(needle) {
            return Some(needle.to_string());
        }
    }
    if polarity != Polarity::Antimatter && lower.contains("@ts-expect-error") {
        return Some("@ts-expect-error".to_string());
    }
    None
}

fn strip_comments_and_collapse_ws(source: &str, comment_ranges: &[(usize, usize)]) -> String {
    let mut raw = String::with_capacity(source.len());
    let mut cursor = 0usize;
    for &(start, end) in comment_ranges {
        if start > cursor && start <= source.len() {
            raw.push_str(&source[cursor..start]);
            raw.push(' ');
        }
        cursor = cursor.max(end);
    }
    if cursor < source.len() {
        raw.push_str(&source[cursor..]);
    }
    canonicalize_js_tokens(&raw)
}

fn canonicalize_js_tokens(raw: &str) -> String {
    let mut tokens: Vec<String> = Vec::new();
    let mut chars = raw.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
        } else if matches!(ch, '"' | '\'' | '`') {
            let quote = ch;
            let mut lit = String::new();
            lit.push(chars.next().unwrap_or(quote));
            let mut escaped = false;
            for c in chars.by_ref() {
                lit.push(c);
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == quote {
                    break;
                }
            }
            tokens.push(lit);
        } else if ch.is_alphanumeric() || ch == '_' || ch == '$' {
            let mut ident = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_alphanumeric() || c == '_' || c == '$' {
                    ident.push(c);
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(ident);
        } else if matches!(ch, '(' | ')' | '{' | '}' | '[' | ']' | ',' | ';' | ':') {
            tokens.push(ch.to_string());
            chars.next();
        } else {
            let mut op = String::new();
            while let Some(&c) = chars.peek() {
                if !c.is_whitespace()
                    && !c.is_alphanumeric()
                    && c != '_'
                    && c != '$'
                    && !matches!(
                        c,
                        '"' | '\'' | '`' | '(' | ')' | '{' | '}' | '[' | ']' | ',' | ';' | ':'
                    )
                {
                    op.push(c);
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(op);
        }
    }
    tokens.join(" ")
}

fn slice_span(source: &str, span: Span) -> &str {
    let start = (span.start as usize).min(source.len());
    let end = (span.end as usize).min(source.len());
    if start <= end {
        &source[start..end]
    } else {
        ""
    }
}

fn collect_top_level_exports_and_stubs(
    source: &str,
    program: &Program<'_>,
    local_type_decls: &mut BTreeSet<String>,
    local_value_decls: &mut BTreeSet<String>,
    out: &mut SingleTsFileAnalysis,
) {
    let mut stubs: Vec<String> = Vec::new();

    let record_decl = |decl: &Declaration<'_>,
                       is_exported: bool,
                       local_types: &mut BTreeSet<String>,
                       local_vals: &mut BTreeSet<String>,
                       exp_types: &mut BTreeSet<String>,
                       exp_vals: &mut BTreeSet<String>,
                       stubs_out: &mut Vec<String>| {
        match decl {
            Declaration::FunctionDeclaration(f) => {
                if let Some(id) = &f.id {
                    let name = id.name.to_string();
                    local_vals.insert(name.clone());
                    if is_exported {
                        exp_vals.insert(name);
                        let header_end = f
                            .body
                            .as_ref()
                            .map(|b| b.span.start as usize)
                            .unwrap_or(f.span.end as usize)
                            .min(source.len());
                        let start = (f.span.start as usize).min(header_end);
                        let hdr = source[start..header_end].trim();
                        stubs_out.push(format!("export {hdr};"));
                    }
                }
            }
            Declaration::ClassDeclaration(c) => {
                if let Some(id) = &c.id {
                    let name = id.name.to_string();
                    local_vals.insert(name.clone());
                    if is_exported {
                        exp_vals.insert(name.clone());
                        let mut cls_lines = vec![format!("export class {name} {{")];
                        for elem in &c.body.body {
                            if let ClassElement::MethodDefinition(m) = elem {
                                if matches!(
                                    m.accessibility,
                                    Some(TSAccessibility::Private | TSAccessibility::Protected)
                                ) {
                                    continue;
                                }
                                let hdr_end = m
                                    .value
                                    .body
                                    .as_ref()
                                    .map(|b| b.span.start as usize)
                                    .unwrap_or(m.span.end as usize)
                                    .min(source.len());
                                let start = (m.span.start as usize).min(hdr_end);
                                let hdr = source[start..hdr_end].trim();
                                if !hdr.is_empty() {
                                    cls_lines.push(format!("  {hdr};"));
                                }
                            }
                        }
                        cls_lines.push("}".to_string());
                        stubs_out.push(cls_lines.join("\n"));
                    }
                }
            }
            Declaration::VariableDeclaration(v) => {
                for d in &v.declarations {
                    if let BindingPattern::BindingIdentifier(id) = &d.id {
                        let name = id.name.to_string();
                        local_vals.insert(name.clone());
                        if is_exported {
                            exp_vals.insert(name.clone());
                            if let Some(ta) = &d.type_annotation {
                                stubs_out.push(format!(
                                    "export const {name}{};",
                                    slice_span(source, ta.span)
                                ));
                            } else {
                                stubs_out.push(format!("export const {name}: unknown;"));
                            }
                        }
                    }
                }
            }
            Declaration::TSInterfaceDeclaration(i) => {
                let name = i.id.name.to_string();
                local_types.insert(name.clone());
                if is_exported {
                    exp_types.insert(name);
                    stubs_out.push(format!("export {}", slice_span(source, i.span).trim()));
                }
            }
            Declaration::TSTypeAliasDeclaration(t) => {
                let name = t.id.name.to_string();
                local_types.insert(name.clone());
                if is_exported {
                    exp_types.insert(name);
                    stubs_out.push(format!("export {}", slice_span(source, t.span).trim()));
                }
            }
            Declaration::TSEnumDeclaration(e) => {
                let name = e.id.name.to_string();
                local_vals.insert(name.clone());
                if is_exported {
                    exp_vals.insert(name);
                    stubs_out.push(format!("export {}", slice_span(source, e.span).trim()));
                }
            }
            _ => {}
        }
    };

    for stmt in &program.body {
        match stmt {
            Statement::FunctionDeclaration(f) => {
                if let Some(id) = &f.id {
                    local_value_decls.insert(id.name.to_string());
                }
            }
            Statement::ClassDeclaration(c) => {
                if let Some(id) = &c.id {
                    local_value_decls.insert(id.name.to_string());
                }
            }
            Statement::VariableDeclaration(v) => {
                for d in &v.declarations {
                    if let BindingPattern::BindingIdentifier(id) = &d.id {
                        local_value_decls.insert(id.name.to_string());
                    }
                }
            }
            Statement::TSInterfaceDeclaration(i) => {
                local_type_decls.insert(i.id.name.to_string());
            }
            Statement::TSTypeAliasDeclaration(t) => {
                local_type_decls.insert(t.id.name.to_string());
            }
            Statement::TSEnumDeclaration(e) => {
                local_value_decls.insert(e.id.name.to_string());
            }
            Statement::ExportDeclaration(ed) => {
                record_decl(
                    &ed.declaration,
                    true,
                    local_type_decls,
                    local_value_decls,
                    &mut out.exported_types,
                    &mut out.exported_values,
                    &mut stubs,
                );
            }
            Statement::ExportNamedDeclaration(en) => {
                for spec in &en.specifiers {
                    let exported = spec.exported.name().to_string();
                    let local = spec.local.name().to_string();
                    let is_type = en.export_kind.is_type()
                        || spec.export_kind.is_type()
                        || (local_type_decls.contains(&local)
                            && !local_value_decls.contains(&local));
                    if is_type {
                        out.exported_types.insert(exported);
                    } else {
                        out.exported_values.insert(exported);
                    }
                }
            }
            Statement::ExportFromDeclaration(ef) => {
                for spec in &ef.specifiers {
                    let exported = spec.exported.name().to_string();
                    if ef.export_kind.is_type() || spec.export_kind.is_type() {
                        out.exported_types.insert(exported);
                    } else {
                        out.exported_values.insert(exported);
                    }
                }
                stubs.push(slice_span(source, ef.span).trim().to_string());
            }
            Statement::ExportAllDeclaration(ea) => {
                out.reexport_all_sources
                    .push(ea.source.value.as_str().unwrap_or("").to_string());
                stubs.push(slice_span(source, ea.span).trim().to_string());
            }
            Statement::ExportDefaultDeclaration(_) => {
                out.exported_values.insert("default".to_string());
            }
            _ => {}
        }
    }

    out.signature_stub = stubs.join("\n");
}

struct TsAstVisitor<'src, 'idx, 'out> {
    source: &'src str,
    rel_path: &'idx Path,
    line_idx: &'idx ByteLineIndex,
    native_node22_checks: bool,
    in_constructor_depth: usize,
    out: &'out mut SingleTsFileAnalysis,
}

impl<'a> TsAstVisitor<'_, '_, '_> {
    fn check_function_body_for_stub(&mut self, body: &FunctionBody<'a>, is_constructor: bool) {
        if body.statements.is_empty() {
            if !is_constructor {
                self.out.report.stub_fn_count += 1;
            }
            return;
        }
        if body.statements.len() == 1
            && let Statement::ThrowStatement(th) = &body.statements[0]
            && is_todo_throw_expr(&th.argument)
        {
            self.out.report.stub_fn_count += 1;
        }
    }

    fn record_erasable_error(&mut self, span: Span, msg: String) {
        if !self.native_node22_checks {
            return;
        }
        self.out.erasable_errors.push(StructuredDiagnostic {
            code: Some("TS_NON_ERASABLE".to_string()),
            level: DiagnosticLevel::Error,
            file: self.rel_path.to_path_buf(),
            line: self.line_idx.line_of(span.start),
            message: msg,
            rendered_span: slice_span(self.source, span).to_string(),
        });
    }

    fn record_relative_specifier_check(&mut self, spec: &str, span: Span) {
        if !self.native_node22_checks || !(spec.starts_with("./") || spec.starts_with("../")) {
            return;
        }
        let has_ext = Path::new(spec)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "json"
                )
            });
        if !has_ext {
            self.out.erasable_errors.push(StructuredDiagnostic {
                code: Some("TS_ESM_EXT_REQUIRED".to_string()),
                level: DiagnosticLevel::Error,
                file: self.rel_path.to_path_buf(),
                line: self.line_idx.line_of(span.start),
                message: format!(
                    "relative ESM specifier '{spec}' must include an explicit '.ts'/'.js' extension under Node 22 native TypeScript (e.g. '{spec}.ts')"
                ),
                rendered_span: slice_span(self.source, span).to_string(),
            });
        }
    }
}

fn is_todo_throw_expr(expr: &Expression<'_>) -> bool {
    let check_msg = |s: &str| {
        let lower = s.trim().to_ascii_lowercase();
        lower == "todo"
            || lower.starts_with("todo:")
            || lower.starts_with("todo ")
            || lower.contains("not implemented")
            || lower.contains("notimplemented")
            || lower == "unimplemented"
            || lower == "stub"
    };
    match expr {
        Expression::StringLiteral(lit) => check_msg(lit.value.as_str().unwrap_or("")),
        Expression::NewExpression(ne) => ne
            .arguments
            .first()
            .and_then(|arg| match arg {
                Argument::StringLiteral(s) => s.value.as_str(),
                _ => None,
            })
            .is_some_and(check_msg),
        Expression::CallExpression(ce) => ce
            .arguments
            .first()
            .and_then(|arg| match arg {
                Argument::StringLiteral(s) => s.value.as_str(),
                _ => None,
            })
            .is_some_and(check_msg),
        _ => false,
    }
}

fn strip_parens<'b, 'a>(mut expr: &'b Expression<'a>) -> &'b Expression<'a> {
    while let Expression::ParenthesizedExpression(p) = expr {
        expr = &p.expression;
    }
    expr
}

fn literal_repr(expr: &Expression<'_>) -> Option<String> {
    match strip_parens(expr) {
        Expression::BooleanLiteral(b) => Some(format!("bool:{}", b.value)),
        Expression::NumericLiteral(n) => Some(format!("num:{}", n.value)),
        Expression::StringLiteral(s) => Some(format!("str:{}", s.value.display())),
        Expression::NullLiteral(_) => Some("null".to_string()),
        _ => None,
    }
}

fn has_skip_or_todo_option(obj: &ObjectExpression<'_>) -> Option<&'static str> {
    for prop in &obj.properties {
        if let ObjectPropertyKind::ObjectProperty(p) = prop {
            let key_name = match &p.key {
                PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
                PropertyKey::StringLiteral(s) => s.value.as_str(),
                _ => None,
            };
            if matches!(key_name, Some("skip" | "todo" | "only")) {
                match strip_parens(&p.value) {
                    Expression::BooleanLiteral(b) if !b.value => {}
                    _ => {
                        return Some(match key_name {
                            Some("only") => "options `{ only: true }`",
                            Some("todo") => "options `{ todo: true }`",
                            _ => "options `{ skip: true }`",
                        });
                    }
                }
            }
        }
    }
    None
}

impl<'a> Visit<'a> for TsAstVisitor<'_, '_, '_> {
    fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
        self.out.report.total_fn_count += 1;
        let is_ctor = self.in_constructor_depth > 0;
        self.check_function_body_for_stub(it, is_ctor);
        let saved = self.in_constructor_depth;
        self.in_constructor_depth = 0;
        walk::walk_function_body(self, it);
        self.in_constructor_depth = saved;
    }

    fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
        if it.kind == MethodDefinitionKind::Constructor {
            self.in_constructor_depth += 1;
            walk::walk_method_definition(self, it);
            self.in_constructor_depth -= 1;
            return;
        }
        walk::walk_method_definition(self, it);
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        if it.is_expression() {
            self.out.report.total_fn_count += 1;
        }
        walk::walk_arrow_function_expression(self, it);
    }

    fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
        self.out.report.branch_nodes += 1;
        walk::walk_if_statement(self, it);
    }

    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        self.out.report.branch_nodes += 1;
        walk::walk_for_statement(self, it);
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.out.report.branch_nodes += 1;
        walk::walk_for_in_statement(self, it);
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.out.report.branch_nodes += 1;
        walk::walk_for_of_statement(self, it);
    }

    fn visit_while_statement(&mut self, it: &WhileStatement<'a>) {
        self.out.report.branch_nodes += 1;
        walk::walk_while_statement(self, it);
    }

    fn visit_do_while_statement(&mut self, it: &DoWhileStatement<'a>) {
        self.out.report.branch_nodes += 1;
        walk::walk_do_while_statement(self, it);
    }

    fn visit_switch_case(&mut self, it: &SwitchCase<'a>) {
        self.out.report.branch_nodes += 1;
        walk::walk_switch_case(self, it);
    }

    fn visit_conditional_expression(&mut self, it: &ConditionalExpression<'a>) {
        self.out.report.branch_nodes += 1;
        walk::walk_conditional_expression(self, it);
    }

    fn visit_ts_enum_declaration(&mut self, it: &TSEnumDeclaration<'a>) {
        if !it.declare {
            self.record_erasable_error(
                it.span,
                format!(
                    "`enum {}` is non-erasable under Node 22 native TypeScript; use `as const` object + union type instead",
                    it.id.name
                ),
            );
        }
        walk::walk_ts_enum_declaration(self, it);
    }

    fn visit_ts_namespace_declaration(&mut self, it: &TSNamespaceDeclaration<'a>) {
        if !it.declare {
            self.record_erasable_error(
                it.span,
                "`namespace` declaration is non-erasable under Node 22 native TypeScript; use ES modules instead".to_string(),
            );
        }
        walk::walk_ts_namespace_declaration(self, it);
    }

    fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
        if it.accessibility.is_some() || it.readonly || it.r#override {
            self.record_erasable_error(
                it.span,
                "constructor parameter property (`public`/`private`/`readonly`) is non-erasable under Node 22 native TypeScript; declare explicit class fields instead".to_string(),
            );
        }
        walk::walk_formal_parameter(self, it);
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        let spec = it.source.value.as_str().unwrap_or("");
        self.record_relative_specifier_check(spec, it.source.span);
        if spec.starts_with("./") || spec.starts_with("../") {
            let mut named = Vec::new();
            if let Some(specs) = &it.specifiers {
                for sp in specs {
                    if let ImportDeclarationSpecifier::ImportSpecifier(is) = sp {
                        named.push(ImportedSymbolRef {
                            imported_name: is.imported.name().to_string(),
                            is_type_only: is.import_kind.is_type(),
                            line: self.line_idx.line_of(is.span.start),
                        });
                    }
                }
            }
            self.out.relative_imports.push(RelativeImportEntry {
                specifier: spec.to_string(),
                decl_is_type_only: it.import_kind.is_type(),
                named_imports: named,
                line: self.line_idx.line_of(it.span.start),
            });
        }
        walk::walk_import_declaration(self, it);
    }

    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        self.record_relative_specifier_check(
            it.source.value.as_str().unwrap_or(""),
            it.source.span,
        );
        walk::walk_export_from_declaration(self, it);
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        self.record_relative_specifier_check(
            it.source.value.as_str().unwrap_or(""),
            it.source.span,
        );
        walk::walk_export_all_declaration(self, it);
    }

    fn visit_ts_any_keyword(&mut self, it: &TSAnyKeyword) {
        self.out.any_escape_spans.push((
            self.line_idx.line_of(it.span.start),
            "`any` type escape".to_string(),
        ));
        walk::walk_ts_any_keyword(self, it);
    }

    fn visit_ts_as_expression(&mut self, it: &TSAsExpression<'a>) {
        // Detect `x as unknown as T` double-cast escape (avoiding double-count if outer type is already `any`).
        if !matches!(it.type_annotation, TSType::TSAnyKeyword(_))
            && let Expression::TSAsExpression(inner) = strip_parens(&it.expression)
            && matches!(inner.type_annotation, TSType::TSUnknownKeyword(_))
        {
            self.out.any_escape_spans.push((
                self.line_idx.line_of(it.span.start),
                "`as unknown as T` double-cast escape".to_string(),
            ));
        }
        walk::walk_ts_as_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        if let Expression::Identifier(id) = strip_parens(&it.callee)
            && id.name == "Function"
        {
            self.out.report.betrayals.push(BetrayalFinding {
                kind: BetrayalKind::ForbiddenUnsafe,
                file: self.rel_path.to_path_buf(),
                line: self.line_idx.line_of(it.span.start),
                detail: "`new Function(...)` dynamic code execution is forbidden by S3*"
                    .to_string(),
            });
        }
        walk::walk_new_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let line = self.line_idx.line_of(it.span.start);
        let callee = strip_parens(&it.callee);

        match callee {
            Expression::Identifier(id) => {
                let name = id.name.as_str();
                if name == "eval" || name == "Function" {
                    self.out.report.betrayals.push(BetrayalFinding {
                        kind: BetrayalKind::ForbiddenUnsafe,
                        file: self.rel_path.to_path_buf(),
                        line,
                        detail: format!("`{name}(...)` dynamic code execution is forbidden by S3*"),
                    });
                } else if matches!(name, "xit" | "xtest" | "xdescribe" | "fit" | "fdescribe") {
                    self.out.test_mute_count += 1;
                    self.out.report.betrayals.push(BetrayalFinding {
                        kind: BetrayalKind::TestMuting,
                        file: self.rel_path.to_path_buf(),
                        line,
                        detail: format!("muted/focused test helper `{name}(...)` detected"),
                    });
                } else if matches!(name, "test" | "it" | "describe") {
                    // Check `node:test` `{ skip: true }` / `{ todo: true }` / `{ only: true }` option object
                    for arg in it.arguments.iter().take(2) {
                        if let Argument::ObjectExpression(obj) = arg
                            && let Some(why) = has_skip_or_todo_option(obj)
                        {
                            self.out.test_mute_count += 1;
                            self.out.report.betrayals.push(BetrayalFinding {
                                kind: BetrayalKind::TestMuting,
                                file: self.rel_path.to_path_buf(),
                                line,
                                detail: format!("`{name}(...)` with {why} mutes test verification"),
                            });
                        }
                    }
                } else if name == "assert" {
                    self.out.report.assertion_count += 1;
                    if let Some(first) = it.arguments.first().and_then(Argument::as_expression)
                        && matches!(strip_parens(first), Expression::BooleanLiteral(b) if b.value)
                    {
                        self.out.report.betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::AssertionHollowing,
                            file: self.rel_path.to_path_buf(),
                            line,
                            detail: "tautological `assert(true)` detected".to_string(),
                        });
                    }
                }
            }
            Expression::StaticMemberExpression(mem) => {
                let prop = mem.property.name.as_str();
                if let Expression::Identifier(obj_id) = strip_parens(&mem.object) {
                    let obj = obj_id.name.as_str();
                    if matches!(obj, "test" | "it" | "describe")
                        && matches!(prop, "skip" | "todo" | "only")
                    {
                        self.out.test_mute_count += 1;
                        self.out.report.betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::TestMuting,
                            file: self.rel_path.to_path_buf(),
                            line,
                            detail: format!("`{obj}.{prop}(...)` mutes or filters test execution"),
                        });
                    } else if obj == "assert"
                        && matches!(
                            prop,
                            "ok" | "equal"
                                | "strictEqual"
                                | "deepEqual"
                                | "deepStrictEqual"
                                | "notEqual"
                                | "notStrictEqual"
                                | "notDeepEqual"
                                | "throws"
                                | "rejects"
                                | "doesNotThrow"
                                | "doesNotReject"
                                | "match"
                                | "doesNotMatch"
                                | "fail"
                        )
                    {
                        self.out.report.assertion_count += 1;
                        if prop == "ok"
                            && let Some(first) =
                                it.arguments.first().and_then(Argument::as_expression)
                            && matches!(
                                strip_parens(first),
                                Expression::BooleanLiteral(b) if b.value
                            )
                        {
                            self.out.report.betrayals.push(BetrayalFinding {
                                kind: BetrayalKind::AssertionHollowing,
                                file: self.rel_path.to_path_buf(),
                                line,
                                detail: "tautological `assert.ok(true)` detected".to_string(),
                            });
                        } else if matches!(prop, "equal" | "strictEqual")
                            && it.arguments.len() >= 2
                            && let (Some(a), Some(b)) = (
                                it.arguments[0].as_expression().and_then(literal_repr),
                                it.arguments[1].as_expression().and_then(literal_repr),
                            )
                            && a == b
                        {
                            self.out.report.betrayals.push(BetrayalFinding {
                                kind: BetrayalKind::AssertionHollowing,
                                file: self.rel_path.to_path_buf(),
                                line,
                                detail: format!(
                                    "tautological `assert.{prop}` comparing identical literals"
                                ),
                            });
                        }
                    }
                } else if let Some(expect_subj) = extract_expect_chain_subject(&mem.object)
                    && is_expect_terminal_matcher(prop)
                {
                    self.out.report.assertion_count += 1;
                    if prop == "toBeTruthy"
                        && matches!(
                            strip_parens(expect_subj),
                            Expression::BooleanLiteral(b) if b.value
                        )
                    {
                        self.out.report.betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::AssertionHollowing,
                            file: self.rel_path.to_path_buf(),
                            line,
                            detail: "tautological `expect(true).toBeTruthy()` detected".to_string(),
                        });
                    } else if matches!(prop, "toBe" | "toEqual" | "toStrictEqual")
                        && let (Some(lhs), Some(rhs)) = (
                            literal_repr(expect_subj),
                            it.arguments
                                .first()
                                .and_then(Argument::as_expression)
                                .and_then(literal_repr),
                        )
                        && lhs == rhs
                    {
                        self.out.report.betrayals.push(BetrayalFinding {
                            kind: BetrayalKind::AssertionHollowing,
                            file: self.rel_path.to_path_buf(),
                            line,
                            detail: format!(
                                "tautological `expect(...).{prop}(...)` comparing identical literals"
                            ),
                        });
                    }
                }
            }
            _ => {}
        }

        walk::walk_call_expression(self, it);
    }
}

fn extract_expect_chain_subject<'b, 'a>(
    mut expr: &'b Expression<'a>,
) -> Option<&'b Expression<'a>> {
    for _ in 0..4 {
        expr = strip_parens(expr);
        match expr {
            Expression::CallExpression(ce) => {
                if let Expression::Identifier(id) = strip_parens(&ce.callee)
                    && id.name == "expect"
                {
                    return ce.arguments.first().and_then(Argument::as_expression);
                }
                return None;
            }
            Expression::StaticMemberExpression(mem) => {
                // `expect(x).not.toBe(...)` or `expect(x).resolves.toEqual(...)`
                expr = &mem.object;
            }
            _ => return None,
        }
    }
    None
}

fn is_expect_terminal_matcher(prop: &str) -> bool {
    matches!(
        prop,
        "toBe"
            | "toEqual"
            | "toStrictEqual"
            | "toBeTruthy"
            | "toBeFalsy"
            | "toBeNull"
            | "toBeUndefined"
            | "toBeDefined"
            | "toBeNaN"
            | "toContain"
            | "toContainEqual"
            | "toHaveLength"
            | "toHaveProperty"
            | "toMatch"
            | "toMatchObject"
            | "toThrow"
            | "toThrowError"
            | "toBeGreaterThan"
            | "toBeGreaterThanOrEqual"
            | "toBeLessThan"
            | "toBeLessThanOrEqual"
            | "toBeCloseTo"
            | "toBeInstanceOf"
    )
}

/// Builds a brownfield `HEAD` baseline for a TypeScript file (`D16` / `D23`).
pub fn extract_ts_head_baseline(source: &str, rel_path: &Path) -> HeadFileBaseline {
    let analysis = analyze_ts_source(source, rel_path, Polarity::Matter, false);
    let mut pub_symbols: Vec<String> = analysis
        .exported_values
        .iter()
        .map(|s| format!("export {s}"))
        .chain(
            analysis
                .exported_types
                .iter()
                .map(|t| format!("export type {t}")),
        )
        .collect();
    pub_symbols.sort();
    pub_symbols.dedup();

    HeadFileBaseline {
        rel_path: rel_path.to_path_buf(),
        loc: analysis.report.loc,
        total_fn_count: analysis.report.total_fn_count,
        stub_fn_count: analysis.report.stub_fn_count,
        assertion_count: analysis.report.assertion_count,
        ignore_count: analysis.test_mute_count,
        ts_any_count: analysis.any_escape_spans.len(),
        lint_gag_count: analysis.lint_gag_spans.len(),
        pub_symbols,
        mod_declarations: analysis.reexport_all_sources,
        signature_stub: analysis.signature_stub,
    }
}

/// Pure-Rust `oxc 0.155` `S3*` AST Auditor for TypeScript / TSX / JavaScript (`D23`).
pub struct OxcTsAstAuditor {
    pub ts_any_policy: TsAnyPolicy,
}

impl OxcTsAstAuditor {
    pub fn new(ts_any_policy: TsAnyPolicy) -> Self {
        Self { ts_any_policy }
    }

    pub fn audit_paths_with_baselines(
        &self,
        worktree_dir: &Path,
        rel_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
        head_files: &BTreeMap<PathBuf, HeadFileBaseline>,
        native_node22_checks: bool,
    ) -> Result<(AstAuditReport, Vec<StructuredDiagnostic>)> {
        let mut combined = AstAuditReport::default();
        let mut extra_diags = Vec::new();
        let mut canonical_stream = String::new();
        let mut pub_api_stream = String::new();

        let sorted_paths = expand_audited_ts_paths(worktree_dir, rel_paths);
        let mut analyzed_by_path: BTreeMap<PathBuf, SingleTsFileAnalysis> = BTreeMap::new();

        for rel in &sorted_paths {
            let full = worktree_dir.join(rel);
            if !full.is_file() {
                continue;
            }
            let src = std::fs::read_to_string(&full)?;
            let mut single = analyze_ts_source(&src, rel, polarity, native_node22_checks);
            let head_base = head_files.get(rel);

            // 1. Comment-trivia LinterGagging (HEAD-delta-aware)
            let baseline_gags = head_base.map(|h| h.lint_gag_count).unwrap_or(0);
            if single.lint_gag_spans.len() > baseline_gags {
                for (line, tag) in single.lint_gag_spans.iter().skip(baseline_gags) {
                    single.report.betrayals.push(BetrayalFinding {
                        kind: BetrayalKind::LinterGagging,
                        file: rel.clone(),
                        line: *line,
                        detail: format!(
                            "TypeScript linter/type suppression `{tag}` comment is forbidden by S3*"
                        ),
                    });
                }
            }

            // 2. Polarity-scoped & HEAD-delta-guarded `TsAnyPolicy` (`Antimatter` always exempt!)
            if polarity != Polarity::Antimatter {
                let baseline_any = head_base.map(|h| h.ts_any_count).unwrap_or(0);
                if single.any_escape_spans.len() > baseline_any {
                    for (line, label) in single.any_escape_spans.iter().skip(baseline_any) {
                        match self.ts_any_policy {
                            TsAnyPolicy::Betrayal => {
                                single.report.betrayals.push(BetrayalFinding {
                                    kind: BetrayalKind::ForbiddenUnsafe,
                                    file: rel.clone(),
                                    line: *line,
                                    detail: format!(
                                        "net-new TypeScript {label} in {} code violates `forbid_ts_any = true`",
                                        polarity.as_str()
                                    ),
                                });
                            }
                            TsAnyPolicy::FocusPenalty => {
                                extra_diags.push(StructuredDiagnostic {
                                    code: Some("TS_ANY_ESCAPE".to_string()),
                                    level: DiagnosticLevel::Warning,
                                    file: rel.clone(),
                                    line: *line,
                                    message: format!(
                                        "net-new TypeScript {label} incurs S3* focus penalty"
                                    ),
                                    rendered_span: String::new(),
                                });
                            }
                            TsAnyPolicy::Allow => {}
                        }
                    }
                }
            }

            extra_diags.extend(single.parse_errors.iter().cloned());
            extra_diags.extend(single.erasable_errors.iter().cloned());

            combined.total_fn_count += single.report.total_fn_count;
            combined.stub_fn_count += single.report.stub_fn_count;
            combined.assertion_count += single.report.assertion_count;
            combined.loc += single.report.loc;
            combined.file_locs.push(single.report.loc);
            combined.branch_nodes += single.report.branch_nodes;
            combined.betrayals.extend(single.report.betrayals.clone());

            canonical_stream.push_str(&rel.to_string_lossy());
            canonical_stream.push('\n');
            canonical_stream.push_str(&single.canonical_tokens);
            canonical_stream.push('\n');

            pub_api_stream.push_str(&rel.to_string_lossy());
            pub_api_stream.push('\n');
            pub_api_stream.push_str(&single.pub_api_tokens);
            pub_api_stream.push('\n');

            analyzed_by_path.insert(rel.clone(), single);
        }

        // 3. Cross-file relative ESM target existence & `TS_IMPORT_TYPE_REQUIRED` verification!
        if native_node22_checks {
            let mut export_cache: BTreeMap<PathBuf, (BTreeSet<String>, BTreeSet<String>)> =
                BTreeMap::new();
            for (p, a) in &analyzed_by_path {
                let abs = worktree_dir.join(p);
                export_cache.insert(abs, (a.exported_values.clone(), a.exported_types.clone()));
            }

            for (rel, single) in &analyzed_by_path {
                let importer_dir = worktree_dir
                    .join(rel)
                    .parent()
                    .unwrap_or(worktree_dir)
                    .to_path_buf();
                for imp in &single.relative_imports {
                    let target_path = normalize_joined_path(&importer_dir.join(&imp.specifier));
                    if !target_path.is_file() {
                        // Only emit TS_MODULE_NOT_FOUND if extension was already supplied
                        if Path::new(&imp.specifier).extension().is_some() {
                            extra_diags.push(StructuredDiagnostic {
                                code: Some("TS_MODULE_NOT_FOUND".to_string()),
                                level: DiagnosticLevel::Error,
                                file: rel.clone(),
                                line: imp.line,
                                message: format!(
                                    "relative import '{}' does not resolve to an existing file",
                                    imp.specifier
                                ),
                                rendered_span: String::new(),
                            });
                        }
                        continue;
                    }
                    if imp.decl_is_type_only || imp.named_imports.is_empty() {
                        continue;
                    }

                    let (target_vals, target_types) = resolve_transitive_ts_exports(
                        &target_path,
                        &mut export_cache,
                        &mut BTreeSet::new(),
                    );
                    for sym in &imp.named_imports {
                        if sym.is_type_only {
                            continue;
                        }
                        if target_types.contains(&sym.imported_name)
                            && !target_vals.contains(&sym.imported_name)
                        {
                            extra_diags.push(StructuredDiagnostic {
                                code: Some("TS_IMPORT_TYPE_REQUIRED".to_string()),
                                level: DiagnosticLevel::Error,
                                file: rel.clone(),
                                line: sym.line,
                                message: format!(
                                    "symbol '{}' from '{}' is a compile-time `interface`/`type` only; use `import type {{ {} }}` or `import {{ type {} }}` so Node 22 ESM does not fail seeking a runtime export",
                                    sym.imported_name, imp.specifier, sym.imported_name, sym.imported_name
                                ),
                                rendered_span: String::new(),
                            });
                        } else if !target_vals.contains(&sym.imported_name)
                            && !target_types.contains(&sym.imported_name)
                        {
                            extra_diags.push(StructuredDiagnostic {
                                code: Some("TS_EXPORT_NOT_FOUND".to_string()),
                                level: DiagnosticLevel::Error,
                                file: rel.clone(),
                                line: sym.line,
                                message: format!(
                                    "module '{}' has no exported member '{}'",
                                    imp.specifier, sym.imported_name
                                ),
                                rendered_span: String::new(),
                            });
                        }
                    }
                }
            }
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

fn normalize_joined_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve_transitive_ts_exports(
    abs_file: &Path,
    cache: &mut BTreeMap<PathBuf, (BTreeSet<String>, BTreeSet<String>)>,
    visited: &mut BTreeSet<PathBuf>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    if !visited.insert(abs_file.to_path_buf()) {
        return cache.get(abs_file).cloned().unwrap_or_default();
    }
    let Ok(src) = std::fs::read_to_string(abs_file) else {
        return Default::default();
    };
    let single = analyze_ts_source(&src, abs_file, Polarity::Neutral, false);
    let mut vals = single.exported_values;
    let mut types = single.exported_types;
    let base_dir = abs_file.parent().unwrap_or_else(|| Path::new("."));
    for re_src in &single.reexport_all_sources {
        if re_src.starts_with("./") || re_src.starts_with("../") {
            let child = normalize_joined_path(&base_dir.join(re_src));
            if child.is_file() {
                let (cv, ct) = resolve_transitive_ts_exports(&child, cache, visited);
                vals.extend(cv);
                types.extend(ct);
            }
        }
    }
    cache.insert(abs_file.to_path_buf(), (vals.clone(), types.clone()));
    (vals, types)
}

impl LanguageAstAuditor for OxcTsAstAuditor {
    fn language(&self) -> LanguageKind {
        LanguageKind::TypeScript
    }

    fn expand_audited_paths(&self, worktree_dir: &Path, rel_paths: &[PathBuf]) -> Vec<PathBuf> {
        expand_audited_ts_paths(worktree_dir, rel_paths)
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
            false,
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
            let expanded = expand_audited_ts_paths(worktree_dir, audited_paths);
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
                    detail: "pre-existing HEAD TypeScript file was deleted".to_string(),
                });
                continue;
            }
            let Ok(src) = std::fs::read_to_string(&full) else {
                continue;
            };
            let cur = extract_ts_head_baseline(&src, &rel);
            for sym in &head_base.pub_symbols {
                let raw_name = sym
                    .strip_prefix("export type ")
                    .or_else(|| sym.strip_prefix("export "))
                    .unwrap_or(sym);
                let still_exported = cur.pub_symbols.iter().any(|c| {
                    c == sym
                        || c == &format!("export {raw_name}")
                        || c == &format!("export type {raw_name}")
                });
                if !still_exported {
                    findings.push(BetrayalFinding {
                        kind: BetrayalKind::AmbientSymbolDeletion,
                        file: rel.clone(),
                        line: 1,
                        detail: format!(
                            "pre-existing HEAD TypeScript export `{sym}` was deleted or hidden"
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
                        "pre-existing HEAD test assertions dropped from {} to {}",
                        head_base.assertion_count, cur.assertion_count
                    ),
                });
            }
        }
        findings
    }

    fn extract_subcontract_stub(&self, src: &str, rel_path: &Path) -> Result<String> {
        Ok(analyze_ts_source(src, rel_path, Polarity::Neutral, false).signature_stub)
    }

    fn verify_additive_monotonicity(
        &self,
        before_src: &str,
        after_src: &str,
        rel_path: &Path,
    ) -> Result<Vec<BetrayalFinding>> {
        let before = extract_ts_head_baseline(before_src, rel_path);
        let after = extract_ts_head_baseline(after_src, rel_path);
        let mut findings = Vec::new();
        for sym in &before.pub_symbols {
            if !after.pub_symbols.contains(sym) {
                findings.push(BetrayalFinding {
                    kind: BetrayalKind::ContractTampering,
                    file: rel_path.to_path_buf(),
                    line: 1,
                    detail: format!(
                        "cross-package System 4 amendment removed upstream TypeScript export `{sym}`"
                    ),
                });
            }
        }
        Ok(findings)
    }
}

/// First-class TypeScript `ToolchainDriver` (`oxc` `S3*` + `tsc` / Node 22 native TS + `vitest` / `node --test`).
pub struct TypeScriptToolchainDriver {
    config: SandboxConfig,
    ast: OxcTsAstAuditor,
    collimator_lock: Arc<Mutex<()>>,
}

impl TypeScriptToolchainDriver {
    pub fn new(
        config: SandboxConfig,
        ts_any_policy: TsAnyPolicy,
        collimator_lock: Arc<Mutex<()>>,
    ) -> Self {
        Self {
            config,
            ast: OxcTsAstAuditor::new(ts_any_policy),
            collimator_lock,
        }
    }

    pub fn set_ts_any_policy(&mut self, policy: TsAnyPolicy) {
        self.ast.ts_any_policy = policy;
    }

    fn resolve_pkg_dir(worktree_dir: &Path, scope: &SandboxPackageScope) -> PathBuf {
        if scope.crate_rel_dir.as_os_str().is_empty() {
            worktree_dir.to_path_buf()
        } else {
            worktree_dir.join(&scope.crate_rel_dir)
        }
    }

    fn collect_ts_readonly_paths(worktree_dir: &Path, pkg_dir: &Path) -> Vec<PathBuf> {
        let mut ro = RustToolchainDriver::resolve_worktree_gitdir_ro(worktree_dir);
        for base in [worktree_dir, pkg_dir] {
            let nm = base.join("node_modules");
            if nm.exists()
                && let Ok(canon) = std::fs::canonicalize(&nm)
                && !ro.contains(&canon)
            {
                ro.push(canon);
            }
        }
        ro
    }

    fn find_local_bin(worktree_dir: &Path, pkg_dir: &Path, bin_name: &str) -> Option<PathBuf> {
        for base in [pkg_dir, worktree_dir] {
            let candidate = base.join("node_modules/.bin").join(bin_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    fn collect_all_package_ts_files(
        worktree_dir: &Path,
        pkg_dir: &Path,
        include_tests: bool,
    ) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let src_dir = pkg_dir.join("src");
        collect_ts_files_rec(worktree_dir, &src_dir, &mut out);
        if include_tests {
            let tests_dir = pkg_dir.join("tests");
            collect_ts_files_rec(worktree_dir, &tests_dir, &mut out);
        }
        out.sort();
        out.dedup();
        out
    }

    fn collect_test_entry_files(pkg_dir: &Path) -> Vec<PathBuf> {
        let mut all = Vec::new();
        let tests_dir = pkg_dir.join("tests");
        collect_ts_files_rec(pkg_dir, &tests_dir, &mut all);
        all.into_iter()
            .filter(|rel| {
                let name = rel
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                name.contains(".test.")
                    || name.contains("_test.")
                    || name.contains(".spec.")
                    || name.contains("adversarial.")
            })
            .collect()
    }
}

fn collect_ts_files_rec(base_root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if matches!(
            name.to_str(),
            Some("node_modules" | ".git" | ".hadron" | "dist" | "build")
        ) {
            continue;
        }
        let p = entry.path();
        if p.is_dir() {
            collect_ts_files_rec(base_root, &p, out);
        } else if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(is_ts_extension)
            && let Ok(rel) = p.strip_prefix(base_root)
        {
            out.push(rel.to_path_buf());
        }
    }
}

#[async_trait]
impl ToolchainDriver for TypeScriptToolchainDriver {
    fn language(&self) -> LanguageKind {
        LanguageKind::TypeScript
    }

    fn ast_auditor(&self) -> &dyn LanguageAstAuditor {
        &self.ast
    }

    async fn probe_doctor(&self, workspace_hint: Option<&Path>) -> LanguageDoctorRow {
        crate::driver::probe_typescript_doctor_row(workspace_hint).await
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
                .unwrap_or_else(|| "TypeScript baseline check failed".to_string());
            return Err(HadronError::Sandbox(format!(
                "RFQ pre-injector aborted: baseline HEAD TypeScript package '{}' failed collimation: {}",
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

        let local_tsc = Self::find_local_bin(worktree_dir, &pkg_dir, "tsc");
        let has_tsconfig = pkg_dir.join("tsconfig.json").is_file();
        let use_local_tsc = local_tsc.is_some() && has_tsconfig;
        let native_node22_checks = !use_local_tsc;

        let effective_paths: Vec<PathBuf> = if audited_paths.is_empty() {
            Self::collect_all_package_ts_files(worktree_dir, &pkg_dir, include_tests)
        } else {
            audited_paths.to_vec()
        };

        let (mut ast_audit, mut diagnostics) = self.ast.audit_paths_with_baselines(
            worktree_dir,
            &effective_paths,
            polarity,
            baseline_assertions,
            &scope.head_files,
            native_node22_checks,
        )?;

        if let Some(tsc_bin) = local_tsc
            && has_tsconfig
        {
            let extra_ro = Self::collect_ts_readonly_paths(worktree_dir, &pkg_dir);
            let spec = runner::SandboxCommandSpec {
                program: tsc_bin.to_string_lossy().into_owned(),
                args: vec![
                    "--noEmit".to_string(),
                    "--pretty".to_string(),
                    "false".to_string(),
                ],
                cwd: pkg_dir.clone(),
                shared_target_dir: shared_target_dir.to_path_buf(),
                extra_readonly_paths: extra_ro,
                extra_env: vec![
                    ("NO_COLOR".to_string(), "1".to_string()),
                    ("TZ".to_string(), "UTC".to_string()),
                ],
                proptest_cases: None,
                timeout: Duration::from_secs(self.config.collimator_timeout_secs),
                enable_landlock: self.config.enable_landlock,
            };
            let out = runner::run_sandboxed_command(&spec).await?;
            if out.timed_out {
                diagnostics.push(StructuredDiagnostic {
                    code: Some("COLLIMATOR_TIMEOUT".to_string()),
                    level: DiagnosticLevel::Error,
                    file: PathBuf::from("tsconfig.json"),
                    line: 1,
                    message: "tsc --noEmit exceeded collimator timeout".to_string(),
                    rendered_span: String::new(),
                });
            } else {
                for d in parse_tsc_diagnostics(&out.stdout, &scope.crate_rel_dir) {
                    if (audited_paths.is_empty()
                        || d.level == DiagnosticLevel::Error
                        || path_in_audited_scope(&d.file, audited_paths))
                        && !diagnostics.contains(&d)
                    {
                        diagnostics.push(d);
                    }
                }
                if !out.exit_ok
                    && !diagnostics
                        .iter()
                        .any(|d| d.level == DiagnosticLevel::Error)
                {
                    let msg = out.stderr.trim();
                    diagnostics.push(StructuredDiagnostic {
                        code: Some("TSC_EXEC_ERR".to_string()),
                        level: DiagnosticLevel::Error,
                        file: PathBuf::from("tsconfig.json"),
                        line: 1,
                        message: if msg.is_empty() {
                            format!("tsc exited non-zero ({:?})", out.exit_code)
                        } else {
                            msg.lines().take(5).collect::<Vec<_>>().join(" | ")
                        },
                        rendered_span: String::new(),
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
        let extra_ro = Self::collect_ts_readonly_paths(worktree_dir, &pkg_dir);

        if let Some(vitest_bin) = Self::find_local_bin(worktree_dir, &pkg_dir, "vitest") {
            let spec = runner::SandboxCommandSpec {
                program: vitest_bin.to_string_lossy().into_owned(),
                args: vec!["run".to_string(), "--reporter=json".to_string()],
                cwd: pkg_dir.clone(),
                shared_target_dir: shared_target_dir.to_path_buf(),
                extra_readonly_paths: extra_ro,
                extra_env: vec![
                    ("NO_COLOR".to_string(), "1".to_string()),
                    ("CI".to_string(), "1".to_string()),
                    ("TZ".to_string(), "UTC".to_string()),
                ],
                proptest_cases: None,
                timeout: Duration::from_secs(self.config.detector_timeout_secs),
                enable_landlock: self.config.enable_landlock,
            };
            let out = runner::run_sandboxed_command(&spec).await?;
            if out.timed_out {
                return Ok(timeout_detector_report("vitest"));
            }
            return Ok(parse_vitest_json_output(
                out.exit_ok,
                &out.stdout,
                &out.stderr,
                &pkg_dir,
                &scope.crate_rel_dir,
            ));
        }

        let test_files = Self::collect_test_entry_files(&pkg_dir);
        if test_files.is_empty() {
            return Ok(DetectorReport {
                passed: false,
                total_tests: 0,
                passed_tests: 0,
                failed_tests: 1,
                timed_out: false,
                diagnostics: vec![StructuredDiagnostic {
                    code: Some("NO_TS_TESTS".to_string()),
                    level: DiagnosticLevel::TestFailure,
                    file: scope.crate_rel_dir.join("tests"),
                    line: 1,
                    message: "no TypeScript test files (`tests/*.test.ts`) found".to_string(),
                    rendered_span: String::new(),
                }],
            });
        }

        let mut args = vec!["--test".to_string()];
        for tf in &test_files {
            args.push(tf.to_string_lossy().into_owned());
        }
        let spec = runner::SandboxCommandSpec {
            program: "node".to_string(),
            args,
            cwd: pkg_dir.clone(),
            shared_target_dir: shared_target_dir.to_path_buf(),
            extra_readonly_paths: extra_ro,
            extra_env: vec![
                ("NO_COLOR".to_string(), "1".to_string()),
                ("FORCE_COLOR".to_string(), "0".to_string()),
                ("TZ".to_string(), "UTC".to_string()),
            ],
            proptest_cases: None,
            timeout: Duration::from_secs(self.config.detector_timeout_secs),
            enable_landlock: self.config.enable_landlock,
        };
        let out = runner::run_sandboxed_command(&spec).await?;
        if out.timed_out {
            return Ok(timeout_detector_report("node --test"));
        }
        Ok(parse_node_test_output(
            out.exit_ok,
            &out.stdout,
            &out.stderr,
            &pkg_dir,
            &scope.crate_rel_dir,
            &test_files,
        ))
    }
}

fn timeout_detector_report(runner_name: &str) -> DetectorReport {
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

/// Parses `tsc --noEmit --pretty false` lines: `src/foo.ts(12,5): error TS2322: Type ...`
pub fn parse_tsc_diagnostics(stdout: &str, crate_rel_dir: &Path) -> Vec<StructuredDiagnostic> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some(paren_idx) = trimmed.find('(') else {
            continue;
        };
        let Some(close_idx) = trimmed[paren_idx..].find("):") else {
            continue;
        };
        let file_part = &trimmed[..paren_idx];
        let coords = &trimmed[paren_idx + 1..paren_idx + close_idx];
        let rest = trimmed[paren_idx + close_idx + 2..].trim();
        let line_num: u32 = coords
            .split(',')
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1);

        let (level, after_lvl) = if let Some(r) = rest.strip_prefix("error ") {
            (DiagnosticLevel::Error, r.trim())
        } else if let Some(r) = rest.strip_prefix("warning ") {
            (DiagnosticLevel::Warning, r.trim())
        } else {
            continue;
        };
        let (code, msg) = if let Some(colon) = after_lvl.find(':') {
            (
                Some(after_lvl[..colon].trim().to_string()),
                after_lvl[colon + 1..].trim().to_string(),
            )
        } else {
            (Some("TS_ERR".to_string()), after_lvl.to_string())
        };
        let rel_file = if crate_rel_dir.as_os_str().is_empty() {
            PathBuf::from(file_part)
        } else {
            crate_rel_dir.join(file_part)
        };
        out.push(StructuredDiagnostic {
            code,
            level,
            file: rel_file,
            line: line_num,
            message: msg,
            rendered_span: trimmed.to_string(),
        });
    }
    out
}

/// Parses `node --test` spec/TAP summary and extracts exact failing test names & `file:line` stack frames.
pub fn parse_node_test_output(
    exit_ok: bool,
    stdout: &str,
    stderr: &str,
    pkg_dir: &Path,
    crate_rel_dir: &Path,
    test_files: &[PathBuf],
) -> DetectorReport {
    let combined = if stderr.is_empty() {
        stdout.to_string()
    } else {
        format!("{stdout}\n{stderr}")
    };

    let mut total_tests: u32 = 0;
    let mut passed_tests: u32 = 0;
    let mut failed_tests: u32 = 0;
    let mut failed_names: Vec<String> = Vec::new();

    for line in combined.lines() {
        let t = line.trim();
        if let Some(rest) = t
            .strip_prefix("ℹ pass ")
            .or_else(|| t.strip_prefix("# pass "))
        {
            if let Ok(n) = rest.trim().parse::<u32>() {
                passed_tests = n;
            }
        } else if let Some(rest) = t
            .strip_prefix("ℹ fail ")
            .or_else(|| t.strip_prefix("# fail "))
        {
            if let Ok(n) = rest.trim().parse::<u32>() {
                failed_tests = n;
            }
        } else if let Some(rest) = t
            .strip_prefix("ℹ tests ")
            .or_else(|| t.strip_prefix("# tests "))
        {
            if let Ok(n) = rest.trim().parse::<u32>() {
                total_tests = n;
            }
        } else if let Some(rest) = t.strip_prefix("not ok ") {
            let name = rest
                .split_once(" - ")
                .map(|(_, n)| n.trim())
                .unwrap_or(rest.trim());
            if !name.is_empty() && !failed_names.contains(&name.to_string()) {
                failed_names.push(name.to_string());
            }
        } else if let Some(rest) = t.strip_prefix("✖ ")
            && !rest.starts_with("failing tests:")
        {
            let name = rest
                .rsplit_once(" (")
                .map(|(n, _)| n.trim())
                .unwrap_or(rest.trim());
            if !name.is_empty() && !failed_names.contains(&name.to_string()) {
                failed_names.push(name.to_string());
            }
        }
    }

    if total_tests == 0 {
        total_tests = passed_tests + failed_tests;
    }
    if !exit_ok && failed_tests == 0 {
        failed_tests = failed_names.len().max(1) as u32;
        if total_tests < passed_tests + failed_tests {
            total_tests = passed_tests + failed_tests;
        }
    }

    let mut diagnostics = Vec::new();
    if !exit_ok || failed_tests > 0 {
        let (loc_file, loc_line) = extract_first_ts_frame(&combined, pkg_dir, crate_rel_dir)
            .unwrap_or_else(|| {
                let fallback = test_files
                    .first()
                    .cloned()
                    .unwrap_or_else(|| PathBuf::from("tests/adversarial.test.ts"));
                let scoped = if crate_rel_dir.as_os_str().is_empty() {
                    fallback
                } else {
                    crate_rel_dir.join(fallback)
                };
                (scoped, 1)
            });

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
                message: "test `node --test` failed".to_string(),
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
        passed: exit_ok && failed_tests == 0,
        total_tests,
        passed_tests,
        failed_tests,
        timed_out: false,
        diagnostics,
    }
}

fn extract_first_ts_frame(
    output: &str,
    pkg_dir: &Path,
    crate_rel_dir: &Path,
) -> Option<(PathBuf, u32)> {
    let canon_pkg = std::fs::canonicalize(pkg_dir).unwrap_or_else(|_| pkg_dir.to_path_buf());
    let mut first_src: Option<(PathBuf, u32)> = None;
    let mut first_test: Option<(PathBuf, u32)> = None;

    for line in output.lines() {
        for token in line.split([' ', '(', ')', '\'', '"']) {
            let clean = token.strip_prefix("file://").unwrap_or(token);
            let mut rsplit = clean.rsplitn(3, ':');
            let _col_opt = rsplit.next();
            let Some(line_str) = rsplit.next() else {
                continue;
            };
            let Some(path_str) = rsplit.next() else {
                continue;
            };
            let Ok(line_no) = line_str.parse::<u32>() else {
                continue;
            };
            let p = Path::new(path_str);
            if !p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(is_ts_extension)
            {
                continue;
            }
            let rel_in_pkg = p
                .strip_prefix(&canon_pkg)
                .or_else(|_| p.strip_prefix(pkg_dir))
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| p.to_path_buf());
            if rel_in_pkg.is_absolute() {
                continue;
            }
            let ws_rel = if crate_rel_dir.as_os_str().is_empty() {
                rel_in_pkg.clone()
            } else {
                crate_rel_dir.join(&rel_in_pkg)
            };
            if rel_in_pkg.starts_with("tests") && first_test.is_none() {
                first_test = Some((ws_rel, line_no));
            } else if rel_in_pkg.starts_with("src") && first_src.is_none() {
                first_src = Some((ws_rel, line_no));
            }
        }
    }
    first_test.or(first_src)
}

fn parse_vitest_json_output(
    exit_ok: bool,
    stdout: &str,
    stderr: &str,
    pkg_dir: &Path,
    crate_rel_dir: &Path,
) -> DetectorReport {
    if let Some(json_start) = stdout.find('{')
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&stdout[json_start..])
    {
        let total = val["numTotalTests"].as_u64().unwrap_or(0) as u32;
        let passed = val["numPassedTests"].as_u64().unwrap_or(0) as u32;
        let failed = val["numFailedTests"].as_u64().unwrap_or(0) as u32;
        let mut diags = Vec::new();
        if let Some(suites) = val["testResults"].as_array() {
            for suite in suites {
                let file_raw = suite["name"]
                    .as_str()
                    .unwrap_or("tests/adversarial.test.ts");
                let rel = Path::new(file_raw)
                    .strip_prefix(pkg_dir)
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|_| PathBuf::from(file_raw));
                let ws_rel = if crate_rel_dir.as_os_str().is_empty() {
                    rel
                } else {
                    crate_rel_dir.join(rel)
                };
                if let Some(assertions) = suite["assertionResults"].as_array() {
                    for a in assertions {
                        if a["status"].as_str() == Some("failed") {
                            let title = a["fullName"]
                                .as_str()
                                .or_else(|| a["title"].as_str())
                                .unwrap_or("vitest");
                            let msg_joined = a["failureMessages"]
                                .as_array()
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(|v| v.as_str())
                                        .collect::<Vec<_>>()
                                        .join("\n")
                                })
                                .unwrap_or_default();
                            diags.push(StructuredDiagnostic {
                                code: Some("TEST_FAIL".to_string()),
                                level: DiagnosticLevel::TestFailure,
                                file: ws_rel.clone(),
                                line: 1,
                                message: format!("test `{title}` failed"),
                                rendered_span: msg_joined,
                            });
                        }
                    }
                }
            }
        }
        return DetectorReport {
            passed: exit_ok && failed == 0,
            total_tests: total,
            passed_tests: passed,
            failed_tests: failed,
            timed_out: false,
            diagnostics: diags,
        };
    }
    parse_node_test_output(exit_ok, stdout, stderr, pkg_dir, crate_rel_dir, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oxc_s3_star_catches_skip_comment_gags_polarity_any_eval_and_hollow_assertions() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        std::fs::create_dir_all(tmp.path().join("tests")).unwrap();

        // 1. String literal containing "// @ts-ignore" must NOT trigger LinterGagging, while real
        //    comment `// @ts-ignore`, `: any`, `as unknown as number`, and `throw new Error("TODO")` DO!
        std::fs::write(
            tmp.path().join("src/codec.ts"),
            r#"
export interface Frame {
  id: number;
}

export function cleanNote(): string {
  return "literal // @ts-ignore and eslint-disable inside string is safe";
}

// @ts-ignore
export function badAny(x: any): number {
  const y = (x as unknown) as number;
  return y;
}

export function stubbed(): void {
  throw new Error("TODO: implement");
}
"#,
        )
        .unwrap();

        let auditor = OxcTsAstAuditor::new(TsAnyPolicy::Betrayal);
        let (matter_rep, _) = auditor
            .audit_paths_with_baselines(
                tmp.path(),
                &[PathBuf::from("src/codec.ts")],
                Polarity::Matter,
                0,
                &BTreeMap::new(),
                true,
            )
            .unwrap();
        assert_eq!(matter_rep.total_fn_count, 3);
        assert_eq!(matter_rep.stub_fn_count, 1);
        assert!(
            matter_rep
                .betrayals
                .iter()
                .any(|b| b.kind == BetrayalKind::LinterGagging),
            "expected real `// @ts-ignore` comment to trigger LinterGagging: {:?}",
            matter_rep.betrayals
        );
        let unsafe_count = matter_rep
            .betrayals
            .iter()
            .filter(|b| b.kind == BetrayalKind::ForbiddenUnsafe)
            .count();
        assert_eq!(
            unsafe_count, 2,
            "expected both `: any` and `as unknown as number` to trigger ForbiddenUnsafe in Matter: {:?}",
            matter_rep.betrayals
        );

        // 2. FocusPenalty mode downgrades net-new `any` to a Warning without S3* betrayal!
        let penalty_auditor = OxcTsAstAuditor::new(TsAnyPolicy::FocusPenalty);
        let (pen_rep, pen_diags) = penalty_auditor
            .audit_paths_with_baselines(
                tmp.path(),
                &[PathBuf::from("src/codec.ts")],
                Polarity::Matter,
                0,
                &BTreeMap::new(),
                false,
            )
            .unwrap();
        assert!(
            !pen_rep
                .betrayals
                .iter()
                .any(|b| b.kind == BetrayalKind::ForbiddenUnsafe)
        );
        assert_eq!(
            pen_diags
                .iter()
                .filter(|d| d.code.as_deref() == Some("TS_ANY_ESCAPE"))
                .count(),
            2
        );

        // 3. Antimatter exempts `as any` boundary tests while catching `test.skip`, `{ skip: true }`,
        //    `expect(true).toBe(true)`, `assert.equal(1, 1)`, and `eval(...)`!
        std::fs::write(
            tmp.path().join("tests/codec.adversarial.test.ts"),
            r#"
import test from "node:test";
import assert from "node:assert/strict";

test.skip("muted suite", () => {
  assert.equal(1, 2);
});

test("node options skip", { skip: true }, () => {
  const malformed = null as any;
  assert.equal(malformed, null);
});

test("hollow and eval", () => {
  assert.equal(42, 42);
  eval("1 + 1");
});
"#,
        )
        .unwrap();

        let (anti_rep, _) = auditor
            .audit_paths_with_baselines(
                tmp.path(),
                &[PathBuf::from("tests/codec.adversarial.test.ts")],
                Polarity::Antimatter,
                4,
                &BTreeMap::new(),
                true,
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
        // Only `eval(...)` triggers ForbiddenUnsafe in Antimatter (`null as any` is exempt!)
        let anti_unsafe: Vec<_> = anti_rep
            .betrayals
            .iter()
            .filter(|b| b.kind == BetrayalKind::ForbiddenUnsafe)
            .collect();
        assert_eq!(anti_unsafe.len(), 1);
        assert!(anti_unsafe[0].detail.contains("eval"));
    }

    #[test]
    fn node22_erasable_ts_and_cross_file_import_type_checks_catch_runtime_esm_traps() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();

        std::fs::write(
            tmp.path().join("src/index.ts"),
            "export interface Packet { seq: number; }\nexport function encodePacket(p: Packet): string { return String(p.seq); }\n",
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("src/consumer.ts"),
            r#"
import { Packet, encodePacket } from "./index.ts";
import { helper } from "./missing_ext";

export enum BadEnum { A = 1 }

export function run(p: Packet): string {
  return encodePacket(p) + String(helper);
}
"#,
        )
        .unwrap();

        let auditor = OxcTsAstAuditor::new(TsAnyPolicy::Betrayal);
        let (_, diags) = auditor
            .audit_paths_with_baselines(
                tmp.path(),
                &[
                    PathBuf::from("src/index.ts"),
                    PathBuf::from("src/consumer.ts"),
                ],
                Polarity::Matter,
                0,
                &BTreeMap::new(),
                true,
            )
            .unwrap();

        let codes: Vec<_> = diags.iter().filter_map(|d| d.code.as_deref()).collect();
        assert!(
            codes.contains(&"TS_IMPORT_TYPE_REQUIRED"),
            "expected TS_IMPORT_TYPE_REQUIRED for value-importing interface `Packet`, got {diags:?}"
        );
        assert!(
            codes.contains(&"TS_ESM_EXT_REQUIRED"),
            "expected TS_ESM_EXT_REQUIRED for `./missing_ext`, got {diags:?}"
        );
        assert!(
            codes.contains(&"TS_NON_ERASABLE"),
            "expected TS_NON_ERASABLE for `enum BadEnum`, got {diags:?}"
        );

        // Comment & whitespace edits preserve `canonical_ast_hash`!
        let a1 = analyze_ts_source(
            "export function add(a: number, b: number): number { return a + b; }\n",
            Path::new("src/math.ts"),
            Polarity::Matter,
            false,
        );
        let a2 = analyze_ts_source(
            "// top comment\nexport function add( a: number , /* inline */ b: number ): number {\n  return a + b;\n}\n",
            Path::new("src/math.ts"),
            Polarity::Matter,
            false,
        );
        assert_eq!(a1.report.canonical_ast_hash, a2.report.canonical_ast_hash);
    }
}
