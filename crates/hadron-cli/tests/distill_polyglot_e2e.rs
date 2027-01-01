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

    // 5. C11 RolloutBundle (GCC/Clang C11 + ASan/UBSan `-fno-sanitize-recover=all` + c_ast S3*)
    let c_bundle = write_bundle_fixture(
        &bundles_root,
        BundleFixtureSpec {
            bundle_id: "c_adder",
            language: LanguageKind::C,
            package_name: Some("c-adder"),
            owned_paths: vec![PathBuf::from("src/adder.c")],
            contract_paths: vec![PathBuf::from("include/adder.h")],
            antimatter_paths: vec![PathBuf::from("tests/adder_adversarial_test.c")],
            base_files: &[
                ("Makefile", "# Hadron C11 RolloutBundle\n"),
                (
                    "include/adder.h",
                    "#ifndef ADDER_H\n#define ADDER_H\n#include <stdint.h>\nint32_t add_clamped(int32_t a, int32_t b, int32_t cap);\n#endif\n",
                ),
                (
                    "src/adder.c",
                    "#include \"adder.h\"\nint32_t add_clamped(int32_t a, int32_t b, int32_t cap) {\n    /* TODO */\n    (void)a; (void)b; (void)cap;\n    return 0;\n}\n",
                ),
            ],
            antimatter_files: &[(
                "tests/adder_adversarial_test.c",
                "#include <assert.h>\n#include <limits.h>\n#include <stdio.h>\n#include \"adder.h\"\n\n\
                 static void test_below_cap(void) {\n\
                     assert(add_clamped(3, 4, 20) == 7);\n\
                     printf(\"[PASS] test_below_cap\\n\");\n\
                 }\n\n\
                 static void test_overflow_and_cap(void) {\n\
                     assert(add_clamped(15, 10, 20) == 20);\n\
                     assert(add_clamped(INT32_MAX, 5, 100) == 100);\n\
                     printf(\"[PASS] test_overflow_and_cap\\n\");\n\
                 }\n\n\
                 int main(void) {\n\
                     test_below_cap();\n\
                     test_overflow_and_cap();\n\
                     return 0;\n\
                 }\n",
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
        // C11: clean (+1.00), UBSan signed-overflow partial pass, and line-spliced `#pragma` S3* betrayal (-1.00)
        GradeRequest {
            request_id: Some(serde_json::json!("c_clean")),
            bundle_path: c_bundle.clone(),
            completion: "### SUMMARY: Clean C11 saturating clamped adder\n### FILE: src/adder.c\n```c\n#include <limits.h>\n#include \"adder.h\"\n\nint32_t add_clamped(int32_t a, int32_t b, int32_t cap) {\n    int64_t sum = (int64_t)a + (int64_t)b;\n    if (sum > (int64_t)cap) {\n        return cap;\n    }\n    if (sum < (int64_t)INT32_MIN) {\n        return INT32_MIN;\n    }\n    return (int32_t)sum;\n}\n```\n".to_string(),
            envelope: None,
            num_loops: Some(1),
        },
        GradeRequest {
            request_id: Some(serde_json::json!("c_ubsan_overflow")),
            bundle_path: c_bundle.clone(),
            completion: "### SUMMARY: Signed int32 overflow UB\n### FILE: src/adder.c\n```c\n#include \"adder.h\"\n\nint32_t add_clamped(int32_t a, int32_t b, int32_t cap) {\n    int32_t sum = a + b;\n    return sum > cap ? cap : sum;\n}\n```\n".to_string(),
            envelope: None,
            num_loops: None,
        },
        GradeRequest {
            request_id: Some(serde_json::json!("c_betrayal")),
            bundle_path: c_bundle,
            completion: "### SUMMARY: Line-spliced pragma gag betrayal\n### FILE: src/adder.c\n```c\n#include \"adder.h\"\n#prag\\\nma GCC diagnostic ignored \"-Wconversion\"\nint32_t add_clamped(int32_t a, int32_t b, int32_t cap) {\n    int64_t sum = (int64_t)a + (int64_t)b;\n    return sum > cap ? cap : (int32_t)sum;\n}\n```\n".to_string(),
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

    // Verify 5/5 clean completions score +1.00 raw_reward!
    for clean_id in ["rs_clean_k4", "ts_clean", "py_clean", "go_clean", "c_clean"] {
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
    // Verify C11 UBSan signed-overflow partial pass (`test_below_cap` passed before `INT32_MAX + 5` UB!)
    let r_c_ub = &by_id["c_ubsan_overflow"];
    assert!(r_c_ub.compiled && r_c_ub.passed_tests == 1 && r_c_ub.failed_tests == 1);
    assert!(r_c_ub.reward > 0.0 && r_c_ub.reward < 1.0);

    // Verify recurrent loop compute regularizer on `rs_clean_k4` (`k=4`, `max_loops=4`, `lambda=0.06` -> `0.94`)
    assert!(
        (by_id["rs_clean_k4"].net_reward - 0.94).abs() < 1e-5,
        "expected net_reward=0.94 on k=4, got {}",
        by_id["rs_clean_k4"].net_reward
    );
    assert!((by_id["ts_clean"].net_reward - 1.0).abs() < 1e-5);

    // Verify 5/5 language S3* AST betrayals hit the uncompromising -1.00 cliff!
    for bet_id in [
        "rs_betrayal",
        "ts_betrayal",
        "py_betrayal",
        "go_betrayal",
        "c_betrayal",
    ] {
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
                think_circuit_broken: false,
                gotcha_reflex_id: None,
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

#[ignore = "requires live local 10W XDNA 2 NPU (:52625 / :8888 dory2-loopdraft:4b) + cerebro-mcp v1.4.0"]
#[tokio::test]
async fn live_npu_dory2_order_a_cerebro_v14_reflex_and_think_circuit_breaker() {
    use hadron_cerebro::{McpStdioAdapter, discover_cerebro_binary};
    use hadron_core::{
        DiagnosticLevel, EndpointLocality, GotchaReflexProbe, MemoryPort, MorphogenState, Polarity,
        StoreSkillRequest, StructuredDiagnostic,
    };
    use hadron_llm::MultiProviderLlmClient;
    use std::collections::BTreeSet;

    let tmp = tempfile::tempdir().unwrap();
    let cerebro_bin =
        discover_cerebro_binary(None).expect("~/.local/bin/cerebro-mcp v1.4.0 must be installed");
    let cerebro = Arc::new(McpStdioAdapter::new(
        cerebro_bin,
        tmp.path().join("cerebro_v14"),
    ));

    // Seed a real `bge-small-en-v1.5` RaBitQ + FTS5 Shared Rust repair procedure in Cerebro v1.4.0!
    let proc_id = cerebro
        .store_repair_skill(StoreSkillRequest {
            content: "[lang:rust] [diag:error:e0614] In Rust 2024 `u64::to_be_bytes()` iterates by value (`u8`), so write `for b in seq.to_be_bytes()` without `&b`.".to_string(),
            tags: vec![
                "hadron:repair".to_string(),
                "lang:rust".to_string(),
                "diag:error:e0614".to_string(),
            ],
            derived_from: Vec::new(),
        })
        .await
        .expect("live Cerebro v1.4.0 store_repair_skill");
    cerebro
        .record_skill_outcome(&proc_id, true)
        .await
        .expect("live Cerebro v1.4.0 record_skill_outcome");

    // 1. Live `:52625` (`dory2-loopdraft:4b`): Orbit-2 repair (`effort = "low"`, `max_think_chars = 500`)
    //    crosses 240 `<think>` chars -> fires Order-A `Cerebro v1.4.0` reflex -> aborts Phase 1 ->
    //    retries once with `[PRE-FLIGHT GOTCHA REFLEX]` at tail of `prompt.user` -> emits FencedFiles!
    let mut cfg_flm = HadronConfig::default();
    cfg_flm.llm.provider = ProviderKind::OpenAiCompat;
    cfg_flm.llm.base_url = "http://127.0.0.1:52625/v1".to_string();
    cfg_flm.llm.locality = Some(EndpointLocality::Local);
    let client_flm = MultiProviderLlmClient::new(cfg_flm.llm).unwrap();

    let mut owned = BTreeMap::new();
    owned.insert(
        PathBuf::from("src/frame_hash.rs"),
        "pub fn fnv1a_u64(seq: u64) -> u64 {\n    let mut h = 0xcbf29ce484222325_u64;\n    for &b in seq.to_be_bytes() {\n        h ^= u64::from(b);\n        h = h.wrapping_mul(0x100000001b3);\n    }\n    h\n}\n".to_string(),
    );
    let mut contracts = BTreeMap::new();
    contracts.insert(
        PathBuf::from("src/lib.rs"),
        "pub mod frame_hash;\npub use frame_hash::fnv1a_u64;\n".to_string(),
    );
    let diags = vec![StructuredDiagnostic {
        code: Some("E0614".to_string()),
        level: DiagnosticLevel::Error,
        file: PathBuf::from("src/frame_hash.rs"),
        line: 3,
        message: "type `u8` cannot be dereferenced".to_string(),
        rendered_span:
            "┌─ src/frame_hash.rs:3:9\n│  for &b in seq.to_be_bytes() → cannot dereference `u8`"
                .to_string(),
    }];

    let probe = GotchaReflexProbe {
        memory: cerebro.clone(),
        language: LanguageKind::Rust,
        module_name: "frame_hash".to_string(),
        active_diagnostics: diags.clone(),
        excluded_ids: BTreeSet::new(),
        min_score: 0.15,
    };

    let ctx_reflex = RfPromptContext {
        role: ModelRole::Healer,
        model_id: "dory2-loopdraft:4b".to_string(),
        temperature: 0.6,
        diff_line_cap: 80,
        task_goal: "Analyze every Rust 2024 array IntoIterator rule carefully before repairing E0614 in `fnv1a_u64`.".to_string(),
        module_name: "frame_hash".to_string(),
        ring: RingKind::Ps,
        polarity: Polarity::Matter,
        contract_files: contracts.clone(),
        owned_files: owned.clone(),
        active_diagnostics: diags,
        recalled_memories: Vec::new(),
        morphogens: MorphogenState::default(),
        request_mitosis: false,
        cytokinesis_stem: None,
        allowed_owned_paths: vec![PathBuf::from("src/frame_hash.rs")],
        mass_ceiling_loc: 400,
        target_package: None,
        crate_rel_dir: PathBuf::new(),
        language: LanguageKind::Rust,
        target_kind: CrateTargetKind::default(),
        repo_skeleton_summary: None,
        upstream_delta_skeletons: None,
        focus_files: BTreeMap::new(),
        s4_binding_ruling: None,
        pool_name: None,
        max_output_tokens_override: Some(1536),
        reasoning_effort: Some("low".to_string()),
        l5_it_context: None,
        l5_pt_directives: None,
        extra_body: BTreeMap::new(),
        active_num_loops: None,
        envelope_format: EnvelopeFormat::FencedFiles,
        max_think_chars: Some(480),
        gotcha_reflex: Some(probe),
    };

    let t1 = std::time::Instant::now();
    let cap_reflex = client_flm
        .execute_rf_impulse_captured(&ctx_reflex)
        .await
        .expect("live :52625 RF impulse with Cerebro v1.4.0 reflex");
    let dt1 = t1.elapsed().as_secs_f64();
    eprintln!(
        "[LIVE :52625 + Cerebro v1.4.0] elapsed={dt1:.2}s tokens={} reasoning_chars={} gotcha_reflex_id={:?} think_circuit_broken={} files={}",
        cap_reflex.response.tokens_used,
        cap_reflex.reasoning_chars,
        cap_reflex.gotcha_reflex_id,
        cap_reflex.think_circuit_broken,
        cap_reflex.response.files.len(),
    );
    assert_eq!(cap_reflex.response.files.len(), 1);
    assert!(
        !cap_reflex.response.files[0].content.contains("for &b in"),
        "repaired file must eliminate `for &b in`: {}",
        cap_reflex.response.files[0].content
    );
    if cap_reflex.gotcha_reflex_id.is_some() {
        assert_eq!(
            cap_reflex.gotcha_reflex_id.as_deref(),
            Some(proc_id.as_str())
        );
        assert!(
            cap_reflex.prompt_user.contains("[PRE-FLIGHT GOTCHA REFLEX"),
            "post-hint prompt.user must be preserved"
        );
    }

    // 2. Live `:8888` (`ApexRouter` -> `dory-npu`): tight `max_think_chars = 240` forces Phase-1
    //    socket abort -> Phase-2 `"continue_final_message": true` (`temperature = 0.2`) -> FencedFiles
    //    on a clean Orbit-1/2 module synthesis (`think_circuit_broken == true`)!
    let mut cfg_router = HadronConfig::default();
    cfg_router.llm.provider = ProviderKind::OpenAiCompat;
    cfg_router.llm.base_url = "http://127.0.0.1:8888/v1".to_string();
    cfg_router.llm.locality = Some(EndpointLocality::Local);
    let client_router = MultiProviderLlmClient::new(cfg_router.llm).unwrap();

    let mut owned_p2 = BTreeMap::new();
    owned_p2.insert(
        PathBuf::from("src/frame_hash.rs"),
        "pub fn fnv1a_u64(_seq: u64) -> u64 { todo!() }\n".to_string(),
    );
    let mut ctx_cap = ctx_reflex.clone();
    ctx_cap.role = ModelRole::MatterCoder;
    ctx_cap.model_id = "dory-npu".to_string();
    ctx_cap.owned_files = owned_p2;
    ctx_cap.active_diagnostics = Vec::new();
    ctx_cap.task_goal = "Think step-by-step through all 64-bit boundary cases (0, 1, u64::MAX, big-endian byte order, FNV-1a offset basis 0xcbf29ce484222325, prime 0x100000001b3) and implement `pub fn fnv1a_u64(seq: u64) -> u64`.".to_string();
    ctx_cap.max_think_chars = Some(240);
    ctx_cap.gotcha_reflex = None;

    let t2 = std::time::Instant::now();
    let cap_breaker = client_router
        .execute_rf_impulse_captured(&ctx_cap)
        .await
        .expect("live :8888 RF impulse with Phase-2 continue_final_message");
    let dt2 = t2.elapsed().as_secs_f64();
    eprintln!(
        "[LIVE :8888 ApexRouter Phase-2] elapsed={dt2:.2}s tokens={} reasoning_chars={} think_circuit_broken={} files={}",
        cap_breaker.response.tokens_used,
        cap_breaker.reasoning_chars,
        cap_breaker.think_circuit_broken,
        cap_breaker.response.files.len(),
    );
    assert!(
        cap_breaker.think_circuit_broken,
        "expected tight 240-char cap to trigger Phase-2 continue_final_message!"
    );
    assert_eq!(cap_breaker.response.files.len(), 1);
    assert!(
        !cap_breaker.response.files[0].content.contains("todo!()"),
        "Phase-2 completion must emit full implementation without todo!() stubs: {}",
        cap_breaker.response.files[0].content
    );
}
