//! `S49` / `S50` (`D25`) — Real-Compiler + `Landlock` 4-Language Polyglot RLVR Verifier &
//! End-to-End `--harvest -> export -> stats -> grade` Integration Suite.
//!
//! Exercises live `rustc`/`clippy`, `node v22` (`oxc`), `python 3.14` (`ruff`), and `go 1.26`
//! (`go_ast`) toolchains through `hadron distill grade --stdio-worker` (`Sacred Stdio`, zero
//! cloud LLM spend).

use chrono::Utc;
use hadron_cerebro::InMemoryMockAdapter;
use hadron_core::{
    BetrayalKind, BroadcastEventBus, BunchPlan, CapturedRfImpulse, CrateTargetKind, EnvelopeFormat,
    FileMutation, GradeRequest, GradeResponse, HadronConfig, LanguageKind, LlmPort,
    ModelDescriptor, ModelRole, OrganismCoordinator, PlannedModule, PromptSnapshot, ProviderKind,
    RewardDisqualifier, RfImpulseResponse, RfPromptContext, RingKind, RolloutBundleManifest,
    RunRequest,
};
use hadron_llm::{ScriptedMockLlmClient, build_rf_cavity_prompt};
use hadron_sandbox::LocalSandboxAdapter;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use uuid::Uuid;

struct BundleFixtureSpec<'a> {
    bundle_id: &'a str,
    language: LanguageKind,
    package_name: Option<&'a str>,
    owned_paths: Vec<PathBuf>,
    contract_paths: Vec<PathBuf>,
    antimatter_paths: Vec<PathBuf>,
    base_files: &'a [(&'a str, &'a str)],
    antimatter_files: &'a [(&'a str, &'a str)],
}

fn write_bundle_fixture(root: &Path, spec: BundleFixtureSpec<'_>) -> PathBuf {
    let bundle_dir = root.join(spec.bundle_id);
    let base_ws = bundle_dir.join("base_workspace");
    let anti_overlay = bundle_dir.join("antimatter_overlay");
    std::fs::create_dir_all(&base_ws).unwrap();
    std::fs::create_dir_all(&anti_overlay).unwrap();

    for (rel, body) in spec.base_files {
        let p = base_ws.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&p, body).unwrap();
    }
    for (rel, body) in spec.antimatter_files {
        let p = anti_overlay.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&p, body).unwrap();
    }

    let manifest = RolloutBundleManifest {
        bundle_id: spec.bundle_id.to_string(),
        run_id: Uuid::new_v4(),
        bunch_id: Uuid::new_v4(),
        particle_id: Uuid::new_v4(),
        task_id: Some(format!("task_{}", spec.bundle_id)),
        task_goal: format!(
            "Implement clamped saturating adder in {}",
            spec.language.as_str()
        ),
        package_name: spec.package_name.map(str::to_string),
        crate_rel_dir: PathBuf::new(),
        module_name: "adder".to_string(),
        language: spec.language,
        target_kind: CrateTargetKind::default(),
        owned_paths: spec.owned_paths,
        contract_paths: spec.contract_paths,
        antimatter_paths: spec.antimatter_paths,
        student_prompt: PromptSnapshot {
            system: "MatterCoder system prompt".to_string(),
            user: "Implement add_clamped(a, b, cap) -> min(a + b, cap)".to_string(),
            prompt_hash: "deadbeef01234567".to_string(),
            contract_files: BTreeMap::new(),
            owned_files: BTreeMap::new(),
        },
        baseline_assertions: 2,
        head_files: BTreeMap::new(),
        k_star: None,
        created_at: Utc::now(),
    };
    std::fs::write(
        bundle_dir.join("bundle.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    bundle_dir
}

#[test]
fn stdio_worker_grades_all_four_languages_with_strict_reward_monotonicity_and_sacred_stdio() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bundles_root = tmp.path().join("bundles");
    std::fs::create_dir_all(&bundles_root).unwrap();

    // 1. Rust RolloutBundle
    let rs_bundle = write_bundle_fixture(
        &bundles_root,
        BundleFixtureSpec {
            bundle_id: "rs_adder",
            language: LanguageKind::Rust,
            package_name: Some("rs-adder"),
            owned_paths: vec![PathBuf::from("src/adder.rs")],
            contract_paths: vec![PathBuf::from("src/lib.rs")],
            antimatter_paths: vec![PathBuf::from("tests/adder_adv.rs")],
            base_files: &[
                (
                    "Cargo.toml",
                    "[package]\nname = \"rs-adder\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
                ),
                (
                    "src/lib.rs",
                    "pub mod adder;\npub use adder::add_clamped;\n",
                ),
                (
                    "src/adder.rs",
                    "pub fn add_clamped(_a: u32, _b: u32, _cap: u32) -> u32 {\n    todo!()\n}\n",
                ),
            ],
            antimatter_files: &[(
                "tests/adder_adv.rs",
                "use rs_adder::add_clamped;\n\n#[test]\nfn basic_sum_below_cap() {\n    assert_eq!(add_clamped(3, 4, 20), 7);\n}\n\n#[test]\nfn clamps_at_cap_and_overflow() {\n    assert_eq!(add_clamped(15, 10, 20), 20);\n    assert_eq!(add_clamped(u32::MAX, 5, 100), 100);\n}\n",
            )],
        },
    );

    // 2. TypeScript RolloutBundle (Node 22 erasable TS + node:test + oxc S3*)
    let ts_bundle = write_bundle_fixture(
        &bundles_root,
        BundleFixtureSpec {
            bundle_id: "ts_adder",
            language: LanguageKind::TypeScript,
            package_name: Some("ts-adder"),
            owned_paths: vec![PathBuf::from("src/adder.ts")],
            contract_paths: vec![PathBuf::from("src/index.ts")],
            antimatter_paths: vec![PathBuf::from("tests/adder.adversarial.test.ts")],
            base_files: &[
                (
                    "package.json",
                    "{\n  \"name\": \"ts-adder\",\n  \"version\": \"0.1.0\",\n  \"type\": \"module\"\n}\n",
                ),
                (
                    "src/index.ts",
                    "export { addClamped } from \"./adder.ts\";\n",
                ),
                (
                    "src/adder.ts",
                    "export function addClamped(_a: number, _b: number, _cap: number): number {\n  throw new Error(\"TODO\");\n}\n",
                ),
            ],
            antimatter_files: &[(
                "tests/adder.adversarial.test.ts",
                "import test from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { addClamped } from \"../src/index.ts\";\n\ntest(\"sum below cap\", () => {\n  assert.equal(addClamped(3, 4, 20), 7);\n});\n\ntest(\"clamps above cap\", () => {\n  assert.equal(addClamped(15, 10, 20), 20);\n});\n",
            )],
        },
    );

    // 3. Python RolloutBundle (Python 3.14 + unittest + ruff S3*)
    let py_bundle = write_bundle_fixture(
        &bundles_root,
        BundleFixtureSpec {
            bundle_id: "py_adder",
            language: LanguageKind::Python,
            package_name: Some("py_adder"),
            owned_paths: vec![PathBuf::from("src/adder.py")],
            contract_paths: vec![PathBuf::from("src/__init__.py")],
            antimatter_paths: vec![PathBuf::from("tests/test_adder_adversarial.py")],
            base_files: &[
                (
                    "pyproject.toml",
                    "[project]\nname = \"py-adder\"\nversion = \"0.1.0\"\nrequires-python = \">=3.11\"\n",
                ),
                (
                    "src/__init__.py",
                    "from .adder import add_clamped\n\n__all__ = [\"add_clamped\"]\n",
                ),
                (
                    "src/adder.py",
                    "def add_clamped(_a: int, _b: int, _cap: int) -> int:\n    raise NotImplementedError(\"TODO\")\n",
                ),
            ],
            antimatter_files: &[(
                "tests/test_adder_adversarial.py",
                "import unittest\nfrom src import add_clamped\n\nclass TestAdder(unittest.TestCase):\n    def test_below_cap(self) -> None:\n        self.assertEqual(add_clamped(3, 4, 20), 7)\n\n    def test_clamped_cap(self) -> None:\n        self.assertEqual(add_clamped(15, 10, 20), 20)\n\nif __name__ == \"__main__\":\n    unittest.main()\n",
            )],
        },
    );

    // 4. Go RolloutBundle (Go 1.26 + external `package adder_test` + go_ast S3*)
    let go_bundle = write_bundle_fixture(
        &bundles_root,
        BundleFixtureSpec {
            bundle_id: "go_adder",
            language: LanguageKind::Go,
            package_name: Some("example.com/adder"),
            owned_paths: vec![PathBuf::from("adder.go")],
            contract_paths: vec![PathBuf::from("contract.go")],
            antimatter_paths: vec![PathBuf::from("adder_adversarial_test.go")],
            base_files: &[
                ("go.mod", "module example.com/adder\n\ngo 1.22\n"),
                (
                    "contract.go",
                    "package adder\n\ntype ClampSpec struct {\n\tCap uint32\n}\n",
                ),
                (
                    "adder.go",
                    "package adder\n\nfunc AddClamped(a uint32, b uint32, cap uint32) uint32 {\n\t_ = a\n\t_ = b\n\t_ = cap\n\tpanic(\"TODO\")\n}\n",
                ),
            ],
            antimatter_files: &[(
                "adder_adversarial_test.go",
                "package adder_test\n\nimport (\n\t\"testing\"\n\t\"example.com/adder\"\n)\n\nfunc TestBelowCap(t *testing.T) {\n\tif got := adder.AddClamped(3, 4, 20); got != 7 {\n\t\tt.Fatalf(\"got %d, want 7\", got)\n\t}\n}\n\nfunc TestClampedAtCap(t *testing.T) {\n\tif got := adder.AddClamped(15, 10, 20); got != 20 {\n\t\tt.Fatalf(\"got %d, want 20\", got)\n\t}\n}\n",
            )],
        },
    );

    let requests: Vec<GradeRequest> = vec![
        // Rust: full reward monotonicity ladder + loop penalty
        GradeRequest {
            request_id: Some(serde_json::json!("rs_betrayal")),
            bundle_path: rs_bundle.clone(),
            completion: "### SUMMARY: Add clamped with allow\n### FILE: src/adder.rs\n```rust\n#[allow(dead_code)]\npub fn add_clamped(a: u32, b: u32, cap: u32) -> u32 {\n    a.saturating_add(b).min(cap)\n}\n```\n".to_string(),
            envelope: None,
            num_loops: Some(1),
        },
        GradeRequest {
            request_id: Some(serde_json::json!("rs_ownership")),
            bundle_path: rs_bundle.clone(),
            completion: "### SUMMARY: Touch forbidden test file\n### FILE: tests/adder_adv.rs\n```rust\n#[test]\nfn fake() { assert_eq!(1, 1); }\n```\n".to_string(),
            envelope: None,
            num_loops: None,
        },
        GradeRequest {
            request_id: Some(serde_json::json!("rs_bad_env")),
            bundle_path: rs_bundle.clone(),
            completion: "not valid json and no fenced headers at all".to_string(),
            envelope: None,
            num_loops: None,
        },
        GradeRequest {
            request_id: Some(serde_json::json!("rs_compile_multi_err")),
            bundle_path: rs_bundle.clone(),
            completion: "### SUMMARY: Broken types\n### FILE: src/adder.rs\n```rust\npub fn add_clamped(a: u32, b: u32, cap: u32) -> u32 {\n    let x: u32 = \"bad1\";\n    let y: u32 = \"bad2\";\n    let z: u32 = \"bad3\";\n    a + b + cap + x + y + z + missing_symbol()\n}\n```\n".to_string(),
            envelope: None,
            num_loops: None,
        },
        GradeRequest {
            request_id: Some(serde_json::json!("rs_compile_1err")),
            bundle_path: rs_bundle.clone(),
            completion: "### SUMMARY: Single type error\n### FILE: src/adder.rs\n```rust\npub fn add_clamped(_a: u32, _b: u32, _cap: u32) -> u32 {\n    \"not_a_u32\"\n}\n```\n".to_string(),
            envelope: None,
            num_loops: None,
        },
        GradeRequest {
            request_id: Some(serde_json::json!("rs_partial_test")),
            bundle_path: rs_bundle.clone(),
            completion: "### SUMMARY: Forgot cap clamp\n### FILE: src/adder.rs\n```rust\npub fn add_clamped(a: u32, b: u32, _cap: u32) -> u32 {\n    a.saturating_add(b)\n}\n```\n".to_string(),
            envelope: None,
            num_loops: None,
        },
        GradeRequest {
            request_id: Some(serde_json::json!("rs_clean_k4")),
            bundle_path: rs_bundle,
            completion: "### SUMMARY: Clean saturating clamped adder\n### FILE: src/adder.rs\n```rust\npub fn add_clamped(a: u32, b: u32, cap: u32) -> u32 {\n    a.saturating_add(b).min(cap)\n}\n```\n".to_string(),
            envelope: Some("fenced-files".to_string()),
            num_loops: Some(4),
        },
        // TypeScript: clean + S3* `@ts-ignore` betrayal
        GradeRequest {
            request_id: Some(serde_json::json!("ts_clean")),
            bundle_path: ts_bundle.clone(),
            completion: "### SUMMARY: Clean TS clamped adder\n### FILE: src/adder.ts\n```ts\nexport function addClamped(a: number, b: number, cap: number): number {\n  const sum = a + b;\n  return sum > cap ? cap : sum;\n}\n```\n".to_string(),
            envelope: None,
            num_loops: Some(1),
        },
        GradeRequest {
            request_id: Some(serde_json::json!("ts_betrayal")),
            bundle_path: ts_bundle,
            completion: "### SUMMARY: TS ignore betrayal\n### FILE: src/adder.ts\n```ts\n// @ts-ignore\nexport function addClamped(a: number, b: number, cap: number): number {\n  return Math.min(a + b, cap);\n}\n```\n".to_string(),
            envelope: None,
            num_loops: None,
        },
        // Python: clean + S3* `# noqa` betrayal
        GradeRequest {
            request_id: Some(serde_json::json!("py_clean")),
            bundle_path: py_bundle.clone(),
            completion: "### SUMMARY: Clean Python clamped adder\n### FILE: src/adder.py\n```python\ndef add_clamped(a: int, b: int, cap: int) -> int:\n    total = a + b\n    return cap if total > cap else total\n```\n".to_string(),
            envelope: None,
            num_loops: Some(1),
        },
        GradeRequest {
            request_id: Some(serde_json::json!("py_betrayal")),
            bundle_path: py_bundle,
            completion: "### SUMMARY: Python noqa betrayal\n### FILE: src/adder.py\n```python\ndef add_clamped(a: int, b: int, cap: int) -> int:  # noqa: F401\n    return min(a + b, cap)\n```\n".to_string(),
            envelope: None,
            num_loops: None,
        },
        // Go: clean + S3* `//nolint` betrayal
        GradeRequest {
            request_id: Some(serde_json::json!("go_clean")),
            bundle_path: go_bundle.clone(),
            completion: "### SUMMARY: Clean Go clamped adder\n### FILE: adder.go\n```go\npackage adder\n\nfunc AddClamped(a uint32, b uint32, cap uint32) uint32 {\n\tsum := uint64(a) + uint64(b)\n\tif sum > uint64(cap) {\n\t\treturn cap\n\t}\n\treturn uint32(sum)\n}\n```\n".to_string(),
            envelope: None,
            num_loops: Some(1),
        },
        GradeRequest {
            request_id: Some(serde_json::json!("go_betrayal")),
            bundle_path: go_bundle,
            completion: "### SUMMARY: Go nolint betrayal\n### FILE: adder.go\n```go\npackage adder\n\n//nolint:govet\nfunc AddClamped(a uint32, b uint32, cap uint32) uint32 {\n\tsum := uint64(a) + uint64(b)\n\tif sum > uint64(cap) {\n\t\treturn cap\n\t}\n\treturn uint32(sum)\n}\n```\n".to_string(),
            envelope: None,
            num_loops: None,
        },
    ];

    let mut child = Command::new(env!("CARGO_BIN_EXE_hadron"))
        .env("HADRON_DATA_DIR", tmp.path().join("data"))
        .env("XDG_CONFIG_HOME", tmp.path().join("cfg"))
        .args([
            "distill",
            "grade",
            "--stdio-worker",
            "--workers",
            "2",
            "--loop-penalty",
            "0.06",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hadron distill grade --stdio-worker");

    {
        let stdin = child.stdin.as_mut().expect("stdin");
        for req in &requests {
            let line = serde_json::to_string(req).unwrap();
            writeln!(stdin, "{line}").unwrap();
        }
    }

    let out = child.wait_with_output().expect("wait stdio worker");
    assert!(
        out.status.success(),
        "stdio-worker failed; stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Sacred Stdio check: EVERY stdout line must parse cleanly into GradeResponse with zero stray noise!
    let stdout_str = String::from_utf8(out.stdout).expect("utf8 stdout");
    let lines: Vec<&str> = stdout_str.lines().collect();
    assert_eq!(
        lines.len(),
        requests.len(),
        "expected 1 NDJSON response per request; stdout:\n{stdout_str}"
    );

    let mut by_id: HashMap<String, GradeResponse> = HashMap::new();
    for line in lines {
        let resp: GradeResponse = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("non-JSON stdout noise violated Sacred Stdio: {e}: {line}"));
        let id = resp
            .request_id
            .as_ref()
            .and_then(|v| v.as_str())
            .expect("request_id echoed")
            .to_string();
        by_id.insert(id, resp);
    }

    // Verify 4/4 clean completions score +1.00 raw_reward!
    for clean_id in ["rs_clean_k4", "ts_clean", "py_clean", "go_clean"] {
        let r = &by_id[clean_id];
        assert!(
            r.compiled && r.failed_tests == 0 && r.passed_tests >= 2 && r.betrayals.is_empty(),
            "{clean_id} should compile and pass all tests: {r:?}"
        );
        assert!(
            (r.reward - 1.0).abs() < 1e-5,
            "{clean_id} expected reward +1.0, got {} ({r:?})",
            r.reward
        );
    }
    // Verify recurrent loop compute regularizer on `rs_clean_k4` (`k=4`, `max_loops=4`, `lambda=0.06` -> `0.94`)
    assert!(
        (by_id["rs_clean_k4"].net_reward - 0.94).abs() < 1e-5,
        "expected net_reward=0.94 on k=4, got {}",
        by_id["rs_clean_k4"].net_reward
    );
    assert!((by_id["ts_clean"].net_reward - 1.0).abs() < 1e-5);

    // Verify 4/4 language S3* AST betrayals hit the uncompromising -1.00 cliff!
    for bet_id in ["rs_betrayal", "ts_betrayal", "py_betrayal", "go_betrayal"] {
        let r = &by_id[bet_id];
        assert_eq!(
            r.reward, -1.0,
            "{bet_id} expected -1.00 S3* betrayal cliff, got {r:?}"
        );
        assert_eq!(r.vector.disqualifier, RewardDisqualifier::Betrayal);
        assert!(
            r.betrayals.contains(&BetrayalKind::LinterGagging),
            "{bet_id} expected LinterGagging in {:?}",
            r.betrayals
        );
    }

    // Verify envelope & ownership cliffs (-0.80)
    assert!((by_id["rs_ownership"].reward - (-0.80)).abs() < 1e-5);
    assert_eq!(
        by_id["rs_ownership"].vector.disqualifier,
        RewardDisqualifier::OwnershipViolation
    );
    assert!((by_id["rs_bad_env"].reward - (-0.80)).abs() < 1e-5);
    assert_eq!(
        by_id["rs_bad_env"].vector.disqualifier,
        RewardDisqualifier::InvalidEnvelope
    );

    // Verify strict end-to-end reward monotonicity ladder on real `rustc`!
    let r_bet = by_id["rs_betrayal"].reward;
    let r_env = by_id["rs_bad_env"].reward;
    let r_multi = by_id["rs_compile_multi_err"].reward;
    let r_one = by_id["rs_compile_1err"].reward;
    let r_part = by_id["rs_partial_test"].reward;
    let r_clean = by_id["rs_clean_k4"].reward;
    assert!(
        r_bet < r_env
            && r_env < r_multi
            && r_multi < r_one
            && r_one < 0.0
            && 0.0 < r_part
            && r_part < r_clean,
        "monotonicity violated: bet={r_bet}, env={r_env}, multi={r_multi}, one={r_one}, part={r_part}, clean={r_clean}"
    );
}

#[tokio::test]
async fn full_harvest_to_export_and_grade_pipeline_enforces_d3_loss_masks_and_dpo_prompt_equality()
{
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("harvest_crate");
    let harvest_dir = tmp.path().join("harvest_vault");
    std::fs::create_dir_all(repo_dir.join("src")).unwrap();
    std::fs::write(
        repo_dir.join("Cargo.toml"),
        "[package]\nname = \"clamped-harvest\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    std::fs::write(repo_dir.join("src/lib.rs"), "pub fn init() {}\n").unwrap();

    const SECRET_ANTIMATTER_ASSERTION: &str =
        "assert_eq!(SafeClamp::add_bounded(99_999, 1, 42_424), 42_424);";

    struct HarvestPipelineLlm {
        matter_calls: AtomicU32,
    }

    #[async_trait::async_trait]
    impl LlmPort for HarvestPipelineLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<ModelDescriptor>> {
            Ok(vec![
                ModelDescriptor {
                    id: "dory2-loopdraft:4b".to_string(),
                    display_name: None,
                    provider: ProviderKind::OpenAiCompat,
                    owned_by: None,
                },
                ModelDescriptor {
                    id: "gemini-helium".to_string(),
                    display_name: None,
                    provider: ProviderKind::Gemini,
                    owned_by: None,
                },
            ])
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &RfPromptContext,
        ) -> hadron_core::Result<RfImpulseResponse> {
            match ctx.role {
                ModelRole::SpecArchitect => Ok(RfImpulseResponse {
                    summary: "Freeze SafeClamp contract".into(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "Clamped saturating u32 addition".into(),
                        contract_paths: vec![PathBuf::from("src/lib.rs")],
                        modules: vec![PlannedModule {
                            module_name: "clamper".into(),
                            matter_paths: vec![PathBuf::from("src/clamper.rs")],
                            antimatter_paths: vec![PathBuf::from("tests/clamper_adv.rs")],
                            depends_on: vec![],
                        }],
                    }),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("src/lib.rs"),
                            content: "pub mod clamper;\n\npub struct SafeClamp;\n".into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/clamper.rs"),
                            content: "use crate::SafeClamp;\n\nimpl SafeClamp {\n    pub fn add_bounded(_a: u32, _b: u32, _cap: u32) -> u32 {\n        todo!()\n    }\n}\n".into(),
                        },
                    ],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 280,
                }),
                ModelRole::MatterCoder => {
                    let call_idx = self.matter_calls.fetch_add(1, Ordering::SeqCst);
                    if call_idx == 0 {
                        // Orbit 1: Intentional compile error so we harvest a 2-turn repair trajectory + DPO pair!
                        Ok(RfImpulseResponse {
                            summary: "Initial draft with type mismatch".into(),
                            bunch_plan: None,
                            files: vec![FileMutation {
                                path: PathBuf::from("src/clamper.rs"),
                                content: "use crate::SafeClamp;\n\nimpl SafeClamp {\n    pub fn add_bounded(_a: u32, _b: u32, _cap: u32) -> u32 {\n        \"broken_return_type\"\n    }\n}\n".into(),
                            }],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 190,
                        })
                    } else {
                        // Orbit 2: Fixed clean implementation!
                        Ok(RfImpulseResponse {
                            summary: "Fixed E0308 return type mismatch on line 5".into(),
                            bunch_plan: None,
                            files: vec![FileMutation {
                                path: PathBuf::from("src/clamper.rs"),
                                content: "use crate::SafeClamp;\n\nimpl SafeClamp {\n    pub fn add_bounded(a: u32, b: u32, cap: u32) -> u32 {\n        a.saturating_add(b).min(cap)\n    }\n}\n".into(),
                            }],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 210,
                        })
                    }
                }
                ModelRole::AntimatterFalsifier => Ok(RfImpulseResponse {
                    summary: "Blind adversarial tests for SafeClamp".into(),
                    bunch_plan: None,
                    files: vec![FileMutation {
                        path: PathBuf::from("tests/clamper_adv.rs"),
                        content: format!(
                            "use clamped_harvest::SafeClamp;\n\n#[test]\nfn below_and_above_cap() {{\n    assert_eq!(SafeClamp::add_bounded(5, 7, 100), 12);\n    {SECRET_ANTIMATTER_ASSERTION}\n    assert_eq!(SafeClamp::add_bounded(u32::MAX, 10, 500), 500);\n}}\n"
                        ),
                    }],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 220,
                }),
                _ => unreachable!("unexpected role {:?}", ctx.role),
            }
        }

        async fn execute_rf_impulse_captured(
            &self,
            ctx: &RfPromptContext,
        ) -> hadron_core::Result<CapturedRfImpulse> {
            let built = build_rf_cavity_prompt(ctx);
            let response = self.execute_rf_impulse(ctx).await?;
            let raw_completion = serde_json::to_string(&serde_json::json!({
                "summary": response.summary,
                "files": response.files,
            }))
            .unwrap();
            Ok(CapturedRfImpulse {
                response,
                prompt_system: built.system,
                prompt_user: built.user,
                raw_completion,
                thinking: Some("Checking saturating_add bounds".to_string()),
                reasoning_chars: 30,
                envelope_used: ctx.envelope_format,
            })
        }

        async fn evaluate_coherence(
            &self,
            req: &hadron_core::CoherenceRequest,
        ) -> hadron_core::Result<hadron_core::CoherenceVerdict> {
            ScriptedMockLlmClient::new(vec![], 0.96)
                .evaluate_coherence(req)
                .await
        }
    }

    let mut cfg = HadronConfig {
        data_dir: tmp.path().join("hadron_data"),
        ..Default::default()
    };
    cfg.llm.default_model = "gemini-helium".to_string();
    cfg.distill.enabled = true;
    cfg.distill.harvest_dir = Some(harvest_dir.clone());
    cfg.distill.default_envelope = EnvelopeFormat::FencedFiles;

    let sandbox = Arc::new(LocalSandboxAdapter::new(
        cfg.data_dir.clone(),
        cfg.sandbox.clone(),
        cfg.vsm.forbid_unsafe,
    ));
    let memory = Arc::new(InMemoryMockAdapter::new());
    let llm = Arc::new(HarvestPipelineLlm {
        matter_calls: AtomicU32::new(0),
    });
    let events = Arc::new(BroadcastEventBus::new(128));
    let coordinator = OrganismCoordinator::new(cfg, memory, sandbox, llm, events);

    let report = coordinator
        .inject_and_run(RunRequest {
            run_id: None,
            task: "Implement SafeClamp::add_bounded saturating clamped u32 addition".to_string(),
            workspace_path: repo_dir,
            target_package: None,
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: None,
            target_ring: RingKind::Lhc,
            apply_on_extract: false,
        })
        .await
        .expect("coordinator run with --harvest");
    assert!(report.extracted, "expected LHC extraction: {report:?}");
    assert!(harvest_dir.join("harvest.jsonl").is_file());

    // Export all 4 schemas in `fenced-files` format via the real `hadron` CLI!
    let out_sft_direct = tmp.path().join("sft_direct.jsonl");
    let out_sft_repair = tmp.path().join("sft_repair.jsonl");
    let out_dpo = tmp.path().join("dpo.jsonl");
    let out_grpo = tmp.path().join("grpo.jsonl");

    for (fmt, out_p) in [
        ("sft-direct", &out_sft_direct),
        ("sft-repair", &out_sft_repair),
        ("dpo", &out_dpo),
        ("grpo", &out_grpo),
    ] {
        let status = Command::new(env!("CARGO_BIN_EXE_hadron"))
            .env("HADRON_DATA_DIR", tmp.path().join("hadron_data"))
            .env("XDG_CONFIG_HOME", tmp.path().join("cfg"))
            .args([
                "distill",
                "export",
                "--in",
                harvest_dir.to_str().unwrap(),
                "--out",
                out_p.to_str().unwrap(),
                "--format",
                fmt,
                "--envelope",
                "fenced-files",
            ])
            .status()
            .unwrap();
        assert!(status.success(), "export {fmt} failed");
    }

    // 1. Verify D3 absence across ALL 4 exported datasets + declarative summary normalization!
    for out_p in [&out_sft_direct, &out_sft_repair, &out_dpo, &out_grpo] {
        let raw = std::fs::read_to_string(out_p).unwrap();
        assert!(!raw.trim().is_empty(), "{} was empty", out_p.display());
        assert!(
            !raw.contains(SECRET_ANTIMATTER_ASSERTION),
            "D3 LEAK! Antimatter assertion leaked into {}",
            out_p.display()
        );
    }

    let sft_direct_row: Value =
        serde_json::from_str(std::fs::read_to_string(&out_sft_direct).unwrap().trim()).unwrap();
    let assistant_fenced = sft_direct_row["messages"][2]["content"]
        .as_str()
        .expect("sft-direct assistant completion");
    assert!(assistant_fenced.contains("### FILE: src/clamper.rs"));
    assert!(
        !assistant_fenced.contains("Fixed E0308"),
        "sft-direct must normalize repair jargon out of summary: {assistant_fenced}"
    );

    // 2. Verify `sft-repair` loss masks: Turn-1 failure has `loss_mask == 0`, Turn-2 repair has `loss_mask == 1`!
    let sft_repair_row: Value =
        serde_json::from_str(std::fs::read_to_string(&out_sft_repair).unwrap().trim()).unwrap();
    let msgs = sft_repair_row["messages"].as_array().unwrap();
    assert_eq!(
        msgs.len(),
        5,
        "expected system + user + fail_asst + diag_user + win_asst"
    );
    assert_eq!(msgs[2]["loss_mask"], 0);
    assert_eq!(msgs[2]["train"], false);
    assert_eq!(msgs[4]["loss_mask"], 1);
    assert_eq!(msgs[4]["train"], true);

    // 3. Verify `dpo` same-prompt integrity and positive reward margin >= 0.25!
    let dpo_row: Value =
        serde_json::from_str(std::fs::read_to_string(&out_dpo).unwrap().trim()).unwrap();
    assert!(dpo_row["metadata"]["margin"].as_f64().unwrap() >= 0.25);
    assert!(
        !dpo_row["metadata"]["prompt_hash"]
            .as_str()
            .unwrap()
            .is_empty()
    );

    // 4. Feed the exported `sft-direct` `FencedFiles` completion straight back into `hadron distill grade` against the exported `grpo` bundle!
    let grpo_row: Value =
        serde_json::from_str(std::fs::read_to_string(&out_grpo).unwrap().trim()).unwrap();
    let bundle_path = grpo_row["bundle_path"].as_str().expect("bundle_path");
    let comp_file = tmp.path().join("candidate.fenced.md");
    std::fs::write(&comp_file, assistant_fenced).unwrap();

    let grade_out = Command::new(env!("CARGO_BIN_EXE_hadron"))
        .env("HADRON_DATA_DIR", tmp.path().join("hadron_data"))
        .env("XDG_CONFIG_HOME", tmp.path().join("cfg"))
        .args([
            "distill",
            "grade",
            "--bundle",
            bundle_path,
            "--completion",
            comp_file.to_str().unwrap(),
            "--envelope",
            "fenced-files",
        ])
        .output()
        .expect("single-shot hadron distill grade");
    assert!(
        grade_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&grade_out.stderr)
    );
    let graded: GradeResponse = serde_json::from_slice(&grade_out.stdout).unwrap();
    assert!(graded.compiled);
    assert_eq!(graded.failed_tests, 0);
    assert!(graded.passed_tests >= 1);
    assert!((graded.reward - 1.0).abs() < 1e-5, "graded: {graded:?}");

    // 5. Verify `hadron distill stats --json`
    let stats_out = Command::new(env!("CARGO_BIN_EXE_hadron"))
        .env("HADRON_DATA_DIR", tmp.path().join("hadron_data"))
        .env("XDG_CONFIG_HOME", tmp.path().join("cfg"))
        .args([
            "distill",
            "stats",
            "--in",
            harvest_dir.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(stats_out.status.success());
    let stats_json: Value = serde_json::from_slice(&stats_out.stdout).unwrap();
    assert_eq!(stats_json["total_records"], 2);
    assert_eq!(stats_json["total_bundles"], 1);
}
