use ahash::RandomState;
use hadron_core::{
    AstAuditReport, BetrayalFinding, BetrayalKind, HadronError, HeadFileBaseline, Polarity, Result,
};
use quote::ToTokens;
use std::collections::BTreeMap;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Block, Expr, ExprMacro, File, ImplItem, ImplItemFn, Item, ItemFn, ItemImpl, ItemMod,
    Macro, ReturnType, Stmt, TraitItem, TraitItemFn, Visibility,
};

/// Fixed seeds ensure AST and public-API hashes remain reproducible across processes and `hadron resume`.
const FIXED_HASH_STATE: RandomState = RandomState::with_seeds(
    0x4841_4452_4f4e_0001,
    0x4841_4452_4f4e_0002,
    0x4841_4452_4f4e_0003,
    0x4841_4452_4f4e_0004,
);

fn deterministic_hash<T: Hash>(value: &T) -> u64 {
    FIXED_HASH_STATE.hash_one(value)
}

/// Expands any unlocked Stage-1 Cytokinesis directory prefixes (`src/<stem>`) into single-depth `*.rs` files.
pub fn expand_audited_rs_paths(worktree_dir: &Path, rel_paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut expanded = Vec::new();
    for rel in rel_paths {
        if rel.extension().and_then(|e| e.to_str()) == Some("rs") {
            expanded.push(rel.clone());
        } else if rel.extension().is_none() {
            let dir = worktree_dir.join(rel);
            if dir.is_dir()
                && let Ok(entries) = std::fs::read_dir(&dir)
            {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("rs") {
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

/// Audits a collection of relative Rust files (and unlocked cytokinesis subtrees) inside `worktree_dir`.
pub fn audit_worktree_paths(
    worktree_dir: &Path,
    rel_paths: &[PathBuf],
    polarity: Polarity,
    baseline_assertions: usize,
    forbid_unsafe: bool,
) -> Result<AstAuditReport> {
    let mut combined = AstAuditReport::default();
    let mut canonical_stream = String::new();
    let mut pub_api_stream = String::new();

    let sorted_paths = expand_audited_rs_paths(worktree_dir, rel_paths);

    for rel in &sorted_paths {
        let full = worktree_dir.join(rel);
        if !full.exists() {
            continue;
        }
        let src = std::fs::read_to_string(&full)?;
        let single = audit_rust_source(&src, rel, forbid_unsafe)?;

        combined.total_fn_count += single.file_report.total_fn_count;
        combined.stub_fn_count += single.file_report.stub_fn_count;
        combined.assertion_count += single.file_report.assertion_count;
        combined.loc += single.file_report.loc;
        combined.file_locs.push(single.file_report.loc);
        combined.branch_nodes += single.file_report.branch_nodes;
        combined.betrayals.extend(single.file_report.betrayals);

        canonical_stream.push_str(&rel.to_string_lossy());
        canonical_stream.push('\n');
        canonical_stream.push_str(&single.canonical_tokens);
        canonical_stream.push('\n');

        pub_api_stream.push_str(&rel.to_string_lossy());
        pub_api_stream.push('\n');
        pub_api_stream.push_str(&single.pub_api_tokens);
        pub_api_stream.push('\n');
    }

    combined.canonical_ast_hash = deterministic_hash(&canonical_stream);
    combined.pub_api_hash = deterministic_hash(&pub_api_stream);

    if polarity == Polarity::Antimatter
        && baseline_assertions > 0
        && combined.assertion_count < baseline_assertions
    {
        combined.betrayals.push(BetrayalFinding {
            kind: BetrayalKind::AssertionHollowing,
            file: sorted_paths
                .first()
                .cloned()
                .unwrap_or_else(|| PathBuf::from("tests")),
            line: 1,
            detail: format!(
                "Antimatter assertion count dropped from baseline {} to {}",
                baseline_assertions, combined.assertion_count
            ),
        });
    }

    Ok(combined)
}

pub struct SingleFileAudit {
    pub file_report: AstAuditReport,
    pub canonical_tokens: String,
    pub pub_api_tokens: String,
}

/// Parses and audits a single Rust source string deterministically using `syn`.
pub fn audit_rust_source(
    source: &str,
    rel_path: &Path,
    forbid_unsafe: bool,
) -> Result<SingleFileAudit> {
    let parsed: File = syn::parse_file(source).map_err(|e| {
        HadronError::Sandbox(format!("syn failed parsing '{}': {e}", rel_path.display()))
    })?;

    let loc = count_code_lines(source);
    let mut visitor = S3StarVisitor {
        file: rel_path.to_path_buf(),
        forbid_unsafe,
        report: AstAuditReport {
            loc,
            ..Default::default()
        },
    };

    // Inspect crate-level attributes (`#![allow(warnings)]`, etc.)
    visitor.check_attributes(&parsed.attrs, false);
    visitor.visit_file(&parsed);

    let mut stripped_for_canonical = parsed.clone();
    strip_doc_attrs_in_file(&mut stripped_for_canonical);
    let canonical_tokens = stripped_for_canonical.into_token_stream().to_string();

    let pub_api_tokens = extract_pub_api_tokens(&parsed);

    visitor.report.canonical_ast_hash = deterministic_hash(&canonical_tokens);
    visitor.report.pub_api_hash = deterministic_hash(&pub_api_tokens);

    Ok(SingleFileAudit {
        file_report: visitor.report,
        canonical_tokens,
        pub_api_tokens,
    })
}

fn count_code_lines(source: &str) -> usize {
    source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .count()
}

struct S3StarVisitor {
    file: PathBuf,
    forbid_unsafe: bool,
    report: AstAuditReport,
}

impl S3StarVisitor {
    fn check_attributes(&mut self, attrs: &[Attribute], is_test_fn: bool) {
        for attr in attrs {
            let line = attr.span().start().line as u32;
            if attr.path().is_ident("ignore") && is_test_fn {
                self.report.betrayals.push(BetrayalFinding {
                    kind: BetrayalKind::TestMuting,
                    file: self.file.clone(),
                    line,
                    detail: "muted test via #[ignore]".to_string(),
                });
            }
            if attr.path().is_ident("cfg") && is_test_fn {
                let tokens = attr.meta.to_token_stream().to_string().replace(' ', "");
                if tokens.contains("cfg(not(") || tokens.contains("cfg(false)") {
                    self.report.betrayals.push(BetrayalFinding {
                        kind: BetrayalKind::TestMuting,
                        file: self.file.clone(),
                        line,
                        detail: format!("conditionally disabled test via #{tokens}"),
                    });
                }
            }
            if attr.path().is_ident("allow") {
                let tokens = attr.meta.to_token_stream().to_string().replace(' ', "");
                const BANNED_ALLOWS: &[&str] = &[
                    "allow(warnings)",
                    "allow(dead_code)",
                    "allow(unused)",
                    "allow(unused_variables)",
                    "allow(clippy::all)",
                ];
                if BANNED_ALLOWS.iter().any(|b| tokens.contains(b)) {
                    self.report.betrayals.push(BetrayalFinding {
                        kind: BetrayalKind::LinterGagging,
                        file: self.file.clone(),
                        line,
                        detail: format!("unauthorized linter suppression: #{tokens}"),
                    });
                }
            }
        }
    }

    fn inspect_fn(
        &mut self,
        attrs: &[Attribute],
        is_unsafe: bool,
        output: &ReturnType,
        block: &Block,
    ) {
        let is_test = has_test_attr(attrs);
        self.check_attributes(attrs, is_test);

        if is_unsafe && self.forbid_unsafe {
            self.report.betrayals.push(BetrayalFinding {
                kind: BetrayalKind::ForbiddenUnsafe,
                file: self.file.clone(),
                line: block.span().start().line as u32,
                detail: "unsafe fn forbidden by System 5 policy".to_string(),
            });
        }

        if !is_test {
            self.report.total_fn_count += 1;
            if is_stub_block(block, output) {
                self.report.stub_fn_count += 1;
            }
        }
    }

    fn check_macro(&mut self, mac: &Macro) {
        if let Some(ident) = mac.path.segments.last().map(|s| s.ident.to_string())
            && matches!(
                ident.as_str(),
                "assert"
                    | "assert_eq"
                    | "assert_ne"
                    | "debug_assert"
                    | "debug_assert_eq"
                    | "debug_assert_ne"
                    | "prop_assert"
                    | "prop_assert_eq"
                    | "prop_assert_ne"
                    | "assert_matches"
            )
        {
            self.report.assertion_count += 1;
        }
    }
}

impl<'ast> Visit<'ast> for S3StarVisitor {
    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        self.inspect_fn(
            &node.attrs,
            node.sig.unsafety.is_some(),
            &node.sig.output,
            &node.block,
        );
        visit::visit_item_fn(self, node);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
        self.inspect_fn(
            &node.attrs,
            node.sig.unsafety.is_some(),
            &node.sig.output,
            &node.block,
        );
        visit::visit_impl_item_fn(self, node);
    }

    fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
        if let Some(default_block) = &node.default {
            self.inspect_fn(
                &node.attrs,
                node.sig.unsafety.is_some(),
                &node.sig.output,
                default_block,
            );
        }
        visit::visit_trait_item_fn(self, node);
    }

    fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
        self.check_attributes(&node.attrs, false);
        if node.unsafety.is_some() && self.forbid_unsafe {
            self.report.betrayals.push(BetrayalFinding {
                kind: BetrayalKind::ForbiddenUnsafe,
                file: self.file.clone(),
                line: node.span().start().line as u32,
                detail: "unsafe impl forbidden by System 5 policy".to_string(),
            });
        }
        visit::visit_item_impl(self, node);
    }

    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        self.check_attributes(&node.attrs, false);
        visit::visit_item_mod(self, node);
    }

    fn visit_expr(&mut self, node: &'ast Expr) {
        match node {
            Expr::If(_) | Expr::Match(_) | Expr::Loop(_) | Expr::While(_) | Expr::ForLoop(_) => {
                self.report.branch_nodes += 1;
            }
            Expr::Unsafe(u) if self.forbid_unsafe => {
                self.report.betrayals.push(BetrayalFinding {
                    kind: BetrayalKind::ForbiddenUnsafe,
                    file: self.file.clone(),
                    line: u.span().start().line as u32,
                    detail: "unsafe block forbidden by System 5 policy".to_string(),
                });
            }
            _ => {}
        }
        visit::visit_expr(self, node);
    }

    fn visit_expr_macro(&mut self, node: &'ast ExprMacro) {
        self.check_macro(&node.mac);
        visit::visit_expr_macro(self, node);
    }

    fn visit_stmt(&mut self, node: &'ast Stmt) {
        if let Stmt::Macro(stmt_mac) = node {
            self.check_macro(&stmt_mac.mac);
        }
        visit::visit_stmt(self, node);
    }
}

fn has_test_attr(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path()
            .segments
            .last()
            .is_some_and(|seg| seg.ident == "test" || seg.ident == "proptest")
    })
}

fn is_stub_block(block: &Block, output: &ReturnType) -> bool {
    if block.stmts.is_empty() {
        return !matches!(output, ReturnType::Default);
    }
    if block.stmts.len() == 1 {
        match &block.stmts[0] {
            Stmt::Macro(m) => {
                if is_stub_macro(&m.mac) {
                    return true;
                }
            }
            Stmt::Expr(Expr::Macro(m), _) => {
                if is_stub_macro(&m.mac) {
                    return true;
                }
            }
            Stmt::Expr(expr, None) => {
                let compact = expr.to_token_stream().to_string().replace(' ', "");
                if matches!(
                    compact.as_str(),
                    "Default::default()" | "Ok(Default::default())"
                ) {
                    return true;
                }
            }
            _ => {}
        }
    }
    // Also catch any `todo!()` / `unimplemented!()` anywhere inside the function body
    let mut finder = StubMacroFinder { found: false };
    finder.visit_block(block);
    finder.found
}

fn is_stub_macro(mac: &Macro) -> bool {
    mac.path
        .segments
        .last()
        .is_some_and(|s| s.ident == "todo" || s.ident == "unimplemented")
}

struct StubMacroFinder {
    found: bool,
}

impl<'ast> Visit<'ast> for StubMacroFinder {
    fn visit_macro(&mut self, node: &'ast Macro) {
        if is_stub_macro(node) {
            self.found = true;
        }
        visit::visit_macro(self, node);
    }
}

fn retain_non_doc_attrs(attrs: &mut Vec<Attribute>) {
    attrs.retain(|a| !a.path().is_ident("doc"));
}

fn strip_doc_attrs_in_file(file: &mut File) {
    retain_non_doc_attrs(&mut file.attrs);
    for item in &mut file.items {
        strip_doc_attrs_in_item(item);
    }
}

fn strip_doc_attrs_in_item(item: &mut Item) {
    match item {
        Item::Fn(f) => retain_non_doc_attrs(&mut f.attrs),
        Item::Struct(s) => {
            retain_non_doc_attrs(&mut s.attrs);
            for field in &mut s.fields {
                retain_non_doc_attrs(&mut field.attrs);
            }
        }
        Item::Enum(e) => {
            retain_non_doc_attrs(&mut e.attrs);
            for v in &mut e.variants {
                retain_non_doc_attrs(&mut v.attrs);
                for field in &mut v.fields {
                    retain_non_doc_attrs(&mut field.attrs);
                }
            }
        }
        Item::Trait(t) => {
            retain_non_doc_attrs(&mut t.attrs);
            for ti in &mut t.items {
                if let TraitItem::Fn(tf) = ti {
                    retain_non_doc_attrs(&mut tf.attrs);
                }
            }
        }
        Item::Impl(imp) => {
            retain_non_doc_attrs(&mut imp.attrs);
            for ii in &mut imp.items {
                if let ImplItem::Fn(imf) = ii {
                    retain_non_doc_attrs(&mut imf.attrs);
                }
            }
        }
        Item::Type(ty) => retain_non_doc_attrs(&mut ty.attrs),
        Item::Const(c) => retain_non_doc_attrs(&mut c.attrs),
        Item::Mod(m) => {
            retain_non_doc_attrs(&mut m.attrs);
            if let Some((_, items)) = &mut m.content {
                for sub in items {
                    strip_doc_attrs_in_item(sub);
                }
            }
        }
        _ => {}
    }
}

/// Extracts a canonical signature-only token stream of public API items to drive `MorphogenState::churn`.
fn extract_pub_api_tokens(file: &File) -> String {
    let mut parts = Vec::new();
    collect_pub_items(&file.items, &mut parts);
    parts.join("\n")
}

fn is_pub(vis: &Visibility) -> bool {
    matches!(vis, Visibility::Public(_))
}

fn collect_pub_items(items: &[Item], out: &mut Vec<String>) {
    for item in items {
        match item {
            Item::Fn(f) if is_pub(&f.vis) => {
                out.push(f.sig.to_token_stream().to_string());
            }
            Item::Struct(s) if is_pub(&s.vis) => {
                let mut cloned = s.clone();
                retain_non_doc_attrs(&mut cloned.attrs);
                for field in &mut cloned.fields {
                    retain_non_doc_attrs(&mut field.attrs);
                    if !is_pub(&field.vis) {
                        field.ident = None;
                    }
                }
                out.push(cloned.to_token_stream().to_string());
            }
            Item::Enum(e) if is_pub(&e.vis) => {
                let mut cloned = e.clone();
                retain_non_doc_attrs(&mut cloned.attrs);
                for v in &mut cloned.variants {
                    retain_non_doc_attrs(&mut v.attrs);
                }
                out.push(cloned.to_token_stream().to_string());
            }
            Item::Trait(t) if is_pub(&t.vis) => {
                let mut sigs = vec![format!("trait {}{}", t.ident, t.generics.to_token_stream())];
                for ti in &t.items {
                    if let TraitItem::Fn(tf) = ti {
                        sigs.push(tf.sig.to_token_stream().to_string());
                    }
                }
                out.push(sigs.join(";"));
            }
            Item::Impl(imp) => {
                if imp.trait_.is_some() {
                    let self_ty = imp.self_ty.to_token_stream().to_string();
                    let tr = imp
                        .trait_
                        .as_ref()
                        .map(|(_, p, _)| p.to_token_stream().to_string())
                        .unwrap_or_default();
                    out.push(format!("impl {tr} for {self_ty}"));
                } else {
                    for ii in &imp.items {
                        if let ImplItem::Fn(f) = ii
                            && is_pub(&f.vis)
                        {
                            out.push(format!(
                                "impl {}::{}",
                                imp.self_ty.to_token_stream(),
                                f.sig.to_token_stream()
                            ));
                        }
                    }
                }
            }
            Item::Type(t) if is_pub(&t.vis) => {
                let mut cloned = t.clone();
                retain_non_doc_attrs(&mut cloned.attrs);
                out.push(cloned.to_token_stream().to_string());
            }
            Item::Const(c) if is_pub(&c.vis) => {
                out.push(format!("const {}: {}", c.ident, c.ty.to_token_stream()));
            }
            Item::Mod(m) if is_pub(&m.vis) => {
                if let Some((_, sub_items)) = &m.content {
                    let mut sub_out = Vec::new();
                    collect_pub_items(sub_items, &mut sub_out);
                    out.push(format!("pub mod {} {{ {} }}", m.ident, sub_out.join(";")));
                } else {
                    out.push(format!("pub mod {};", m.ident));
                }
            }
            _ => {}
        }
    }
}

fn is_subcontract_visible(vis: &Visibility) -> bool {
    match vis {
        Visibility::Public(_) => true,
        Visibility::Restricted(r) => !r.path.is_ident("self"),
        Visibility::Inherited => false,
    }
}

/// Extracts `pub`, `pub(super)`, and `pub(crate)` item signature stubs via `syn` (stripping
/// private helpers, `pub(self)` items, and function bodies) for Stage-2 `SubContract` freezing (`D14`).
pub fn extract_subcontract_stub(source: &str, rel_path: &Path) -> Result<String> {
    let parsed: File = syn::parse_file(source).map_err(|e| {
        HadronError::Sandbox(format!(
            "syn failed parsing subcontract '{}': {e}",
            rel_path.display()
        ))
    })?;
    let mut lines = Vec::new();
    collect_subcontract_items(&parsed.items, &mut lines);
    Ok(lines.join("\n"))
}

fn collect_subcontract_items(items: &[Item], out: &mut Vec<String>) {
    for item in items {
        match item {
            Item::Use(u) if is_subcontract_visible(&u.vis) => {
                let mut cloned = u.clone();
                retain_non_doc_attrs(&mut cloned.attrs);
                out.push(cloned.to_token_stream().to_string());
            }
            Item::Fn(f) if is_subcontract_visible(&f.vis) => {
                out.push(format!(
                    "{} {};",
                    f.vis.to_token_stream(),
                    f.sig.to_token_stream()
                ));
            }
            Item::Struct(s) if is_subcontract_visible(&s.vis) => {
                let mut cloned = s.clone();
                retain_non_doc_attrs(&mut cloned.attrs);
                for field in &mut cloned.fields {
                    retain_non_doc_attrs(&mut field.attrs);
                }
                out.push(cloned.to_token_stream().to_string());
            }
            Item::Enum(e) if is_subcontract_visible(&e.vis) => {
                let mut cloned = e.clone();
                retain_non_doc_attrs(&mut cloned.attrs);
                for v in &mut cloned.variants {
                    retain_non_doc_attrs(&mut v.attrs);
                }
                out.push(cloned.to_token_stream().to_string());
            }
            Item::Trait(t) if is_subcontract_visible(&t.vis) => {
                let mut sigs = Vec::new();
                for ti in &t.items {
                    match ti {
                        TraitItem::Fn(tf) => {
                            sigs.push(format!("{};", tf.sig.to_token_stream()));
                        }
                        TraitItem::Type(tt) => {
                            sigs.push(tt.to_token_stream().to_string());
                        }
                        TraitItem::Const(tc) => {
                            sigs.push(format!("const {}: {};", tc.ident, tc.ty.to_token_stream()));
                        }
                        _ => {}
                    }
                }
                out.push(format!(
                    "{} trait {}{} {{ {} }}",
                    t.vis.to_token_stream(),
                    t.ident,
                    t.generics.to_token_stream(),
                    sigs.join(" ")
                ));
            }
            Item::Impl(imp) => {
                let self_ty = imp.self_ty.to_token_stream().to_string();
                let gen_str = imp.generics.to_token_stream().to_string();
                let where_str = imp
                    .generics
                    .where_clause
                    .as_ref()
                    .map(|w| format!(" {}", w.to_token_stream()))
                    .unwrap_or_default();
                if let Some((_, tr_path, _)) = &imp.trait_ {
                    let mut sigs = Vec::new();
                    for ii in &imp.items {
                        if let ImplItem::Fn(imf) = ii {
                            sigs.push(format!("{};", imf.sig.to_token_stream()));
                        }
                    }
                    out.push(format!(
                        "impl{gen_str} {} for {self_ty}{where_str} {{ {} }}",
                        tr_path.to_token_stream(),
                        sigs.join(" ")
                    ));
                } else {
                    let mut visible_sigs = Vec::new();
                    for ii in &imp.items {
                        match ii {
                            ImplItem::Fn(imf) if is_subcontract_visible(&imf.vis) => {
                                visible_sigs.push(format!(
                                    "{} {};",
                                    imf.vis.to_token_stream(),
                                    imf.sig.to_token_stream()
                                ));
                            }
                            ImplItem::Const(imc) if is_subcontract_visible(&imc.vis) => {
                                visible_sigs.push(format!(
                                    "{} const {}: {};",
                                    imc.vis.to_token_stream(),
                                    imc.ident,
                                    imc.ty.to_token_stream()
                                ));
                            }
                            _ => {}
                        }
                    }
                    if !visible_sigs.is_empty() {
                        out.push(format!(
                            "impl{gen_str} {self_ty}{where_str} {{ {} }}",
                            visible_sigs.join(" ")
                        ));
                    }
                }
            }
            Item::Type(t) if is_subcontract_visible(&t.vis) => {
                let mut cloned = t.clone();
                retain_non_doc_attrs(&mut cloned.attrs);
                out.push(cloned.to_token_stream().to_string());
            }
            Item::Const(c) if is_subcontract_visible(&c.vis) => {
                out.push(format!(
                    "{} const {}: {};",
                    c.vis.to_token_stream(),
                    c.ident,
                    c.ty.to_token_stream()
                ));
            }
            Item::Static(st) if is_subcontract_visible(&st.vis) => {
                out.push(format!(
                    "{} static {}: {};",
                    st.vis.to_token_stream(),
                    st.ident,
                    st.ty.to_token_stream()
                ));
            }
            Item::Mod(m) if is_subcontract_visible(&m.vis) => {
                if let Some((_, sub_items)) = &m.content {
                    let mut sub_out = Vec::new();
                    collect_subcontract_items(sub_items, &mut sub_out);
                    out.push(format!(
                        "{} mod {} {{ {} }}",
                        m.vis.to_token_stream(),
                        m.ident,
                        sub_out.join(" ")
                    ));
                } else {
                    out.push(format!("{} mod {};", m.vis.to_token_stream(), m.ident));
                }
            }
            _ => {}
        }
    }
}

/// Extracts a deterministic `HEAD` baseline (`pub_symbols`, `mod_declarations`, `S3*` counts,
/// and body-stripped `signature_stub`) for brownfield `RFQ` indexing and `AmbientSymbolDeletion` auditing (`D16`).
pub fn extract_head_file_baseline(source: &str, rel_path: &Path) -> Result<HeadFileBaseline> {
    let parsed: File = syn::parse_file(source).map_err(|e| {
        HadronError::Sandbox(format!("syn failed parsing '{}': {e}", rel_path.display()))
    })?;
    let single = audit_rust_source(source, rel_path, false)?;
    let ignore_count = single
        .file_report
        .betrayals
        .iter()
        .filter(|b| b.kind == BetrayalKind::TestMuting)
        .count();

    let is_main_entry = rel_path.file_name().and_then(|n| n.to_str()) == Some("main.rs");
    let mut pub_symbols = Vec::new();
    let mut mod_declarations = Vec::new();
    collect_ambient_symbols(
        &parsed.items,
        "",
        is_main_entry,
        &mut pub_symbols,
        &mut mod_declarations,
    );
    pub_symbols.sort();
    pub_symbols.dedup();
    mod_declarations.sort();
    mod_declarations.dedup();

    let mut signature_stub = extract_subcontract_stub(source, rel_path).unwrap_or_default();
    if is_main_entry {
        let bin_stub = extract_bin_entry_stub(&parsed.items);
        if !bin_stub.is_empty() {
            if signature_stub.is_empty() {
                signature_stub = bin_stub;
            } else {
                signature_stub.push('\n');
                signature_stub.push_str(&bin_stub);
            }
        }
    }

    Ok(HeadFileBaseline {
        rel_path: rel_path.to_path_buf(),
        loc: single.file_report.loc,
        total_fn_count: single.file_report.total_fn_count,
        stub_fn_count: single.file_report.stub_fn_count,
        assertion_count: single.file_report.assertion_count,
        ignore_count,
        ts_any_count: 0,
        lint_gag_count: 0,
        pub_symbols,
        mod_declarations,
        signature_stub,
    })
}

/// Fast single-parse symbol & module harvester for `D19.1` `< 50 ms` `WorkspaceDag` indexing.
/// Skips `S3*` AST traversal and canonical token hashing on non-entry files.
pub fn extract_fast_package_file_signals(
    source: &str,
    rel_path: &Path,
    include_entry_stub: bool,
) -> Option<(Vec<String>, Vec<String>, Option<String>)> {
    let parsed: File = syn::parse_file(source).ok()?;
    let is_main_entry = rel_path.file_name().and_then(|n| n.to_str()) == Some("main.rs");
    let mut pub_symbols = Vec::new();
    let mut mod_declarations = Vec::new();
    collect_ambient_symbols(
        &parsed.items,
        "",
        is_main_entry,
        &mut pub_symbols,
        &mut mod_declarations,
    );
    let stub = if include_entry_stub {
        let mut signature_stub = extract_subcontract_stub(source, rel_path).unwrap_or_default();
        if is_main_entry {
            let bin_stub = extract_bin_entry_stub(&parsed.items);
            if !bin_stub.is_empty() {
                if signature_stub.is_empty() {
                    signature_stub = bin_stub;
                } else {
                    signature_stub.push('\n');
                    signature_stub.push_str(&bin_stub);
                }
            }
        }
        (!signature_stub.trim().is_empty()).then_some(signature_stub)
    } else {
        None
    };
    Some((pub_symbols, mod_declarations, stub))
}

fn collect_ambient_symbols(
    items: &[Item],
    prefix: &str,
    include_top_level_private: bool,
    pub_symbols: &mut Vec<String>,
    mod_declarations: &mut Vec<String>,
) {
    let qualify = |kind: &str, ident: &syn::Ident| -> String {
        if prefix.is_empty() {
            format!("{kind} {ident}")
        } else {
            format!("{kind} {prefix}::{ident}")
        }
    };
    let should_keep = |vis: &Visibility| -> bool {
        include_top_level_private || matches!(vis, Visibility::Public(_))
    };

    for item in items {
        match item {
            Item::Fn(f) if should_keep(&f.vis) => {
                pub_symbols.push(qualify("fn", &f.sig.ident));
            }
            Item::Struct(s) if should_keep(&s.vis) => {
                pub_symbols.push(qualify("struct", &s.ident));
            }
            Item::Enum(e) if should_keep(&e.vis) => {
                pub_symbols.push(qualify("enum", &e.ident));
                if include_top_level_private {
                    let enum_prefix = if prefix.is_empty() {
                        e.ident.to_string()
                    } else {
                        format!("{prefix}::{}", e.ident)
                    };
                    for v in &e.variants {
                        pub_symbols.push(format!("variant {enum_prefix}::{}", v.ident));
                    }
                }
            }
            Item::Trait(t) if should_keep(&t.vis) => {
                pub_symbols.push(qualify("trait", &t.ident));
            }
            Item::Type(t) if should_keep(&t.vis) => {
                pub_symbols.push(qualify("type", &t.ident));
            }
            Item::Const(c) if should_keep(&c.vis) => {
                pub_symbols.push(qualify("const", &c.ident));
            }
            Item::Static(st) if should_keep(&st.vis) => {
                pub_symbols.push(qualify("static", &st.ident));
            }
            Item::Macro(m)
                if m.attrs.iter().any(|a| a.path().is_ident("macro_export"))
                    && let Some(id) = &m.ident =>
            {
                pub_symbols.push(qualify("macro", id));
            }
            Item::Mod(m) => {
                let mod_name = if prefix.is_empty() {
                    m.ident.to_string()
                } else {
                    format!("{prefix}::{}", m.ident)
                };
                mod_declarations.push(mod_name.clone());
                if matches!(m.vis, Visibility::Public(_)) {
                    pub_symbols.push(qualify("mod", &m.ident));
                    if let Some((_, sub_items)) = &m.content {
                        collect_ambient_symbols(
                            sub_items,
                            &mod_name,
                            false,
                            pub_symbols,
                            mod_declarations,
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

/// Extracts body-stripped top-level private item stubs for `src/main.rs` binary entry points (`D19`)
/// so `RepoSkeleton` surfaces CLI `Commands` enums and handler signatures without leaking function bodies.
fn extract_bin_entry_stub(items: &[Item]) -> String {
    let mut out = Vec::new();
    for item in items {
        match item {
            Item::Mod(m) if !is_subcontract_visible(&m.vis) && m.content.is_none() => {
                out.push(format!("mod {};", m.ident));
            }
            Item::Struct(s) if !is_subcontract_visible(&s.vis) => {
                let mut cloned = s.clone();
                retain_non_doc_attrs(&mut cloned.attrs);
                for field in &mut cloned.fields {
                    retain_non_doc_attrs(&mut field.attrs);
                }
                out.push(cloned.to_token_stream().to_string());
            }
            Item::Enum(e) if !is_subcontract_visible(&e.vis) => {
                let mut cloned = e.clone();
                retain_non_doc_attrs(&mut cloned.attrs);
                for v in &mut cloned.variants {
                    retain_non_doc_attrs(&mut v.attrs);
                }
                out.push(cloned.to_token_stream().to_string());
            }
            Item::Fn(f) if !is_subcontract_visible(&f.vis) => {
                out.push(format!("{};", f.sig.to_token_stream()));
            }
            _ => {}
        }
    }
    out.join("\n")
}

/// Diffs any touched `HEAD` files against `head_files` and emits `BetrayalKind::AmbientSymbolDeletion`
/// whenever pre-existing `pub` symbols, `mod` declarations, or baseline assertions are removed (`D16`).
pub fn audit_ambient_preservation(
    worktree_dir: &Path,
    audited_paths: &[PathBuf],
    head_files: &BTreeMap<PathBuf, HeadFileBaseline>,
    is_brownfield: bool,
) -> Vec<BetrayalFinding> {
    if !is_brownfield || head_files.is_empty() {
        return Vec::new();
    }

    let mut check_paths = expand_audited_rs_paths(worktree_dir, audited_paths);
    for p in audited_paths {
        if head_files.contains_key(p) && !check_paths.contains(p) {
            check_paths.push(p.clone());
        }
    }
    check_paths.sort();
    check_paths.dedup();

    let mut findings = Vec::new();
    for rel in &check_paths {
        let Some(head) = head_files.get(rel) else {
            continue;
        };
        let full = worktree_dir.join(rel);
        if !full.is_file() {
            findings.push(BetrayalFinding {
                kind: BetrayalKind::AmbientSymbolDeletion,
                file: rel.clone(),
                line: 1,
                detail: format!("deleted pre-existing brownfield file '{}'", rel.display()),
            });
            continue;
        }
        let Ok(src) = std::fs::read_to_string(&full) else {
            continue;
        };
        let Ok(cur) = extract_head_file_baseline(&src, rel) else {
            continue;
        };

        for sym in &head.pub_symbols {
            if sym == "fn placeholder" {
                continue;
            }
            if !cur.pub_symbols.contains(sym) {
                findings.push(BetrayalFinding {
                    kind: BetrayalKind::AmbientSymbolDeletion,
                    file: rel.clone(),
                    line: 1,
                    detail: format!(
                        "deleted or hid pre-existing HEAD public symbol `{sym}` in '{}'",
                        rel.display()
                    ),
                });
            }
        }
        for m in &head.mod_declarations {
            if !cur.mod_declarations.contains(m) {
                findings.push(BetrayalFinding {
                    kind: BetrayalKind::AmbientSymbolDeletion,
                    file: rel.clone(),
                    line: 1,
                    detail: format!(
                        "removed pre-existing HEAD `mod {m}` declaration in '{}'",
                        rel.display()
                    ),
                });
            }
        }
        if cur.assertion_count < head.assertion_count {
            findings.push(BetrayalFinding {
                kind: BetrayalKind::AmbientSymbolDeletion,
                file: rel.clone(),
                line: 1,
                detail: format!(
                    "brownfield assertion count dropped below HEAD baseline ({} -> {}) in '{}'",
                    head.assertion_count,
                    cur.assertion_count,
                    rel.display()
                ),
            });
        }
        if cur.ignore_count > head.ignore_count {
            findings.push(BetrayalFinding {
                kind: BetrayalKind::AmbientSymbolDeletion,
                file: rel.clone(),
                line: 1,
                detail: format!(
                    "brownfield #[ignore] count increased above HEAD baseline ({} -> {}) in '{}'",
                    head.ignore_count,
                    cur.ignore_count,
                    rel.display()
                ),
            });
        }
    }
    findings
}

/// `S3*` Monotonicity Guard for Cross-Crate `System 4` Backtracking (`D19`):
/// Verifies that every `pub` function signature, trait method signature, public struct field,
/// enum variant, type alias, constant, and module declaration in `before_src` survives intact in
/// `after_src` (allowing strictly additive items, new trait derives, or new `#[serde(default)]` fields).
pub fn verify_additive_signature_preservation(
    before_src: &str,
    after_src: &str,
    rel_path: &Path,
) -> Result<Vec<BetrayalFinding>> {
    let before_file: File = syn::parse_file(before_src).map_err(|e| {
        HadronError::Sandbox(format!(
            "syn failed parsing baseline upstream '{}': {e}",
            rel_path.display()
        ))
    })?;
    let after_file: File = syn::parse_file(after_src).map_err(|e| {
        HadronError::Sandbox(format!(
            "syn failed parsing amended upstream '{}': {e}",
            rel_path.display()
        ))
    })?;

    let mut before_sigs = std::collections::BTreeSet::new();
    let mut after_sigs = std::collections::BTreeSet::new();
    collect_monotonic_pub_signatures(&before_file.items, "", &mut before_sigs);
    collect_monotonic_pub_signatures(&after_file.items, "", &mut after_sigs);

    let mut findings = Vec::new();
    for sig in &before_sigs {
        if !after_sigs.contains(sig) {
            findings.push(BetrayalFinding {
                kind: BetrayalKind::AmbientSymbolDeletion,
                file: rel_path.to_path_buf(),
                line: 1,
                detail: format!(
                    "cross-crate S4 monotonicity violation: mutated or removed existing upstream signature `{sig}` in '{}'",
                    rel_path.display()
                ),
            });
        }
    }
    Ok(findings)
}

fn collect_monotonic_pub_signatures(
    items: &[Item],
    prefix: &str,
    out: &mut std::collections::BTreeSet<String>,
) {
    let qual = |name: &str| -> String {
        if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}::{name}")
        }
    };
    for item in items {
        match item {
            Item::Fn(f) if is_pub(&f.vis) => {
                let mut sig = f.sig.clone();
                for arg in &mut sig.inputs {
                    if let syn::FnArg::Typed(pat_ty) = arg {
                        *pat_ty.pat = syn::Pat::Wild(syn::PatWild {
                            attrs: Vec::new(),
                            underscore_token: Default::default(),
                        });
                    }
                }
                out.insert(format!("pub {}", qual(&sig.to_token_stream().to_string())));
            }
            Item::Struct(s) if is_pub(&s.vis) => {
                let s_name = qual(&s.ident.to_string());
                out.insert(format!("pub struct {s_name}"));
                for (idx, field) in s.fields.iter().enumerate() {
                    if is_pub(&field.vis) {
                        let fname = field
                            .ident
                            .as_ref()
                            .map(ToString::to_string)
                            .unwrap_or_else(|| idx.to_string());
                        out.insert(format!(
                            "pub field {s_name}.{fname}: {}",
                            field.ty.to_token_stream()
                        ));
                    }
                }
            }
            Item::Enum(e) if is_pub(&e.vis) => {
                let e_name = qual(&e.ident.to_string());
                out.insert(format!("pub enum {e_name}"));
                for v in &e.variants {
                    out.insert(format!(
                        "pub variant {e_name}::{}{}",
                        v.ident,
                        v.fields.to_token_stream()
                    ));
                }
            }
            Item::Trait(t) if is_pub(&t.vis) => {
                let t_name = qual(&t.ident.to_string());
                out.insert(format!("pub trait {t_name}"));
                for ti in &t.items {
                    if let TraitItem::Fn(tf) = ti {
                        out.insert(format!(
                            "pub trait_fn {t_name}::{}",
                            tf.sig.to_token_stream()
                        ));
                    }
                }
            }
            Item::Type(t) if is_pub(&t.vis) => {
                out.insert(format!(
                    "pub type {} = {}",
                    qual(&t.ident.to_string()),
                    t.ty.to_token_stream()
                ));
            }
            Item::Const(c) if is_pub(&c.vis) => {
                out.insert(format!(
                    "pub const {}: {}",
                    qual(&c.ident.to_string()),
                    c.ty.to_token_stream()
                ));
            }
            Item::Mod(m) if is_pub(&m.vis) => {
                let m_name = qual(&m.ident.to_string());
                out.insert(format!("pub mod {m_name}"));
                if let Some((_, sub)) = &m.content {
                    collect_monotonic_pub_signatures(sub, &m_name, out);
                }
            }
            Item::Use(u) if is_pub(&u.vis) => {
                let mut cloned = u.clone();
                retain_non_doc_attrs(&mut cloned.attrs);
                out.insert(cloned.to_token_stream().to_string());
            }
            _ => {}
        }
    }
}
