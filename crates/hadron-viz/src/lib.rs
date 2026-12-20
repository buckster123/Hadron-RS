//! `hadron-viz` — Embedded 3D WebGPU/WebGL2 Synchrotron Collider Observatory & Headless PNG Exporter (`D20`).
//!
//! Isolates `axum` HTTP/SSE serving, embedded airgap-safe browser WGSL/GLSL shaders, and pure-Rust
//! `resvg` CPU PNG rasterization away from `hadron-core`, `hadron-mcp`, and `hadron-acp` (`D1` / `D6`).

pub mod raster;
pub mod server;

pub use raster::render_svg_to_png;
pub use server::{
    DEFAULT_VIZ_BIND, EventsQuery, LoadedProjectedRun, RunsApiResponse, SnapshotApiResponse,
    SnapshotQuery, VizAppState, VizServerConfig, build_observatory_router, load_projected_run,
    resolve_requested_run_path, serve_observatory, serve_observatory_on_listener,
};

use anyhow::{Context, anyhow};
use hadron_core::render_scene_svg;
use std::path::Path;

/// Exports deterministic headless `.svg` and/or `.png` collider observatory frames for a recorded run
/// without starting an HTTP server (`hadron viz --dump-svg` / `--dump-png`).
pub fn export_headless_frames(
    cfg: &VizServerConfig,
    run_selector: Option<&str>,
    seq: Option<u64>,
    elapsed_ms: Option<u64>,
    dump_svg: Option<&Path>,
    dump_png: Option<&Path>,
) -> anyhow::Result<LoadedProjectedRun> {
    let q = SnapshotQuery {
        seq,
        elapsed_ms,
        ..SnapshotQuery::default()
    };
    let loaded = load_projected_run(cfg, run_selector, &q).map_err(|e| anyhow!(e))?;
    let svg_markup = render_scene_svg(&loaded.scene, &loaded.camera);

    if let Some(svg_out) = dump_svg {
        if let Some(parent) = svg_out.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(svg_out, svg_markup.as_bytes())
            .with_context(|| format!("failed writing SVG frame to '{}'", svg_out.display()))?;
    }

    if let Some(png_out) = dump_png {
        if let Some(parent) = png_out.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let png_bytes = render_svg_to_png(&svg_markup)?;
        std::fs::write(png_out, &png_bytes)
            .with_context(|| format!("failed writing PNG frame to '{}'", png_out.display()))?;
    }

    Ok(loaded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hadron_core::{
        BroadcastEventBus, CrateTargetKind, ElementTier, EnergyVector, EventSink,
        FlightRecorderSink, HadronEvent, MorphogenState, Polarity, RingKind,
    };
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::Arc;
    use uuid::Uuid;

    fn write_sample_flight(ws_dir: &Path, data_dir: &Path) -> Uuid {
        let run_id = Uuid::from_u128(0x0800_d200_cafe_babe_0000_0000_0000_0026);
        let b_core = Uuid::from_u128(101);
        let b_viz = Uuid::from_u128(102);
        let p_mat = Uuid::from_u128(201);
        let p_ant = Uuid::from_u128(202);
        let sink = FlightRecorderSink::open(
            run_id,
            ws_dir,
            data_dir,
            Arc::new(BroadcastEventBus::default()),
        )
        .unwrap();

        let events = vec![
            HadronEvent::RunStarted {
                run_id,
                task: "3D Observatory WebGPU & resvg verification".into(),
                target_ring: RingKind::Lhc,
                workspace_path: Some(ws_dir.to_path_buf()),
                reaction: Some("oxygen".into()),
            },
            HadronEvent::SuperBunchPlanned {
                run_id,
                wavefronts: vec![vec!["hadron-core".into()], vec!["hadron-viz".into()]],
                edges: vec![("hadron-core".into(), "hadron-viz".into())],
                package_scores: BTreeMap::from([
                    ("hadron-core".into(), 9.4),
                    ("hadron-viz".into(), 14.8),
                ]),
                planner_source: Some("rfq_bm25".into()),
            },
            HadronEvent::BunchWavefrontAssigned {
                run_id,
                bunch_id: b_core,
                package_name: "hadron-core".into(),
                target_kind: CrateTargetKind::Lib {
                    bin_names: Vec::new(),
                },
                wavefront_idx: 0,
                total_wavefronts: 2,
            },
            HadronEvent::BunchWavefrontAssigned {
                run_id,
                bunch_id: b_viz,
                package_name: "hadron-viz".into(),
                target_kind: CrateTargetKind::Lib {
                    bin_names: Vec::new(),
                },
                wavefront_idx: 1,
                total_wavefronts: 2,
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id: b_core,
                particle_id: p_mat,
                module_name: "observatory".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Lhc,
                owned_paths: vec![PathBuf::from("crates/hadron-core/src/observatory.rs")],
                initial_energy: Some(EnergyVector {
                    kinetic: 1.0,
                    focus: 1.0,
                    luminosity: 1.0,
                    coherence: 0.99,
                }),
                initial_morphogens: Some(MorphogenState::default()),
                initial_loc: Some((420, 420)),
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id: b_viz,
                particle_id: p_ant,
                module_name: "raster".into(),
                polarity: Polarity::Antimatter,
                ring: RingKind::Lhc,
                owned_paths: vec![PathBuf::from("crates/hadron-viz/tests/viz_adversarial.rs")],
                initial_energy: Some(EnergyVector {
                    kinetic: 1.0,
                    focus: 1.0,
                    luminosity: 1.0,
                    coherence: 0.99,
                }),
                initial_morphogens: Some(MorphogenState::default()),
                initial_loc: Some((260, 260)),
            },
            HadronEvent::CoulombBarrierIgnited {
                run_id,
                bunch_id: b_core,
                particle_id: p_mat,
                module_name: "observatory".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Sps,
                orbit: 2,
                from_tier: ElementTier::Helium,
                to_tier: ElementTier::Carbon,
                model_id: "gemini-4-carbon".into(),
                trigger: "s2_limit_cycle".into(),
            },
            HadronEvent::DetectorCompleted {
                run_id,
                bunch_id: None,
                ring: RingKind::Lhc,
                passed: true,
                passed_tests: 42,
                total_tests: 42,
                failed_tests: 0,
                timed_out: false,
                top_failure: None,
            },
            HadronEvent::RunCompleted {
                run_id,
                extracted: true,
                branch_or_patch: Some(format!("hadron/{run_id}")),
                total_orbits: 6,
                total_tokens: 210_000,
                final_energy: None,
                final_particles: Vec::new(),
            },
        ];

        for ev in events {
            sink.emit(ev);
        }
        run_id
    }

    #[test]
    fn headless_dump_svg_and_resvg_png_are_byte_reproducible_and_valid_png() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&ws).unwrap();
        let run_id = write_sample_flight(&ws, &data);

        let cfg = VizServerConfig {
            workspace_path: Some(ws),
            data_dir: data,
            default_run: Some(run_id.to_string()),
            bearer_token: None,
        };

        let svg_a = tmp.path().join("frame_a.svg");
        let png_a = tmp.path().join("frame_a.png");
        let svg_b = tmp.path().join("frame_b.svg");
        let png_b = tmp.path().join("frame_b.png");

        export_headless_frames(&cfg, None, None, Some(4_200), Some(&svg_a), Some(&png_a)).unwrap();
        export_headless_frames(&cfg, None, None, Some(4_200), Some(&svg_b), Some(&png_b)).unwrap();

        let bytes_svg_a = std::fs::read(&svg_a).unwrap();
        let bytes_svg_b = std::fs::read(&svg_b).unwrap();
        assert_eq!(bytes_svg_a, bytes_svg_b);

        let bytes_png_a = std::fs::read(&png_a).unwrap();
        let bytes_png_b = std::fs::read(&png_b).unwrap();
        assert_eq!(bytes_png_a, bytes_png_b);
        // Valid PNG magic header (`\x89PNG\r\n\x1a\n`) & substantial raster payload:
        assert_eq!(&bytes_png_a[..8], b"\x89PNG\r\n\x1a\n");
        assert!(bytes_png_a.len() > 8_000);
    }

    #[tokio::test]
    async fn axum_server_serves_airgapped_spa_snapshot_sse_png_and_enforces_bearer_token() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&ws).unwrap();
        let run_id = write_sample_flight(&ws, &data);

        let cfg = VizServerConfig {
            workspace_path: Some(ws),
            data_dir: data,
            default_run: Some(run_id.to_string()),
            bearer_token: Some("top-secret-synchrotron".into()),
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = build_observatory_router(cfg);
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        // 1. Airgapped SPA HTML + JS shaders load with strict CSP and zero external CDN refs:
        let index_resp = client.get(format!("{base}/")).send().await.unwrap();
        assert_eq!(index_resp.status(), 200);
        let csp = index_resp
            .headers()
            .get("content-security-policy")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(csp.contains("default-src 'self'"));
        let html = index_resp.text().await.unwrap();
        assert!(html.contains("HADRON-RS"));
        assert!(!html.contains("https://"));

        let js = client
            .get(format!("{base}/assets/observatory.js"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(js.contains("navigator.gpu"));
        assert!(js.contains("webgl2"));

        // 2. Unauthenticated `/api/runs` is rejected with `401 Unauthorized`:
        let unauth = client.get(format!("{base}/api/runs")).send().await.unwrap();
        assert_eq!(unauth.status(), 401);

        // 3. Bearer-authenticated `/api/runs`, `/snapshot`, `/frame.png`, and `/events` SSE succeed:
        let runs_json: serde_json::Value = client
            .get(format!("{base}/api/runs"))
            .bearer_auth("top-secret-synchrotron")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(runs_json["leaderboard"]["total_runs"], 1);

        let snap_json: serde_json::Value = client
            .get(format!("{base}/api/runs/{run_id}/snapshot?seq=6"))
            .bearer_auth("top-secret-synchrotron")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(snap_json["applied_seq"], 6);
        assert_eq!(snap_json["scene"]["decks"].as_array().unwrap().len(), 2);

        let png_resp = client
            .get(format!("{base}/api/runs/{run_id}/frame.png"))
            .bearer_auth("top-secret-synchrotron")
            .send()
            .await
            .unwrap();
        assert_eq!(png_resp.status(), 200);
        let png_bytes = png_resp.bytes().await.unwrap();
        assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");

        // Query-token SSE stream (`EventSource` compatibility) returns all 9 recorded envelopes and terminates on `RunCompleted`:
        let sse_text = client
            .get(format!(
                "{base}/api/runs/{run_id}/events?token=top-secret-synchrotron"
            ))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(sse_text.contains("event: envelope"));
        assert!(sse_text.contains("run_completed"));

        srv.abort();
    }
}
