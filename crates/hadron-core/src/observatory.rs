//! Pure-Rust 3D Synchrotron Collider Kinematics & Deterministic Dark-Space SVG Projector (`D20`).
//!
//! Keeps 100% of 3D stepped coaxial wavefront coordinates, counter-rotating `Matter`/`Antimatter`
//! orbital kinematics, Stage-2 fission epicycle sub-lanes, `D18` elemental spectra & Coulomb flares,
//! cubic 3D Bezier `TT10` transfer-line pulses, `P1`/`P5` collision shockwaves, `[f32; 16]` camera
//! matrices, and headless dark-space `.svg` projection inside `hadron-core` with zero windowing or
//! GPU driver dependencies (`D1` / `D2` / `D6`).

use crate::hud::{HudParticleRow, HudRunPhase, HudState};
use crate::model::{Octant, Polarity, RingKind};
use crate::topology::ElementTier;
use crate::wavefront::short_package_badge;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_4, PI, TAU};
use std::fmt::Write as _;
use uuid::Uuid;

/// Vertical Y spacing between successive topological wavefront levels (`Wavefront 0` at `y = 0`).
pub const DECK_ELEVATION_STEP: f32 = 15.0;
/// Horizontal radial offset for concurrent sibling crate decks within the same wavefront level.
pub const SIBLING_DECK_OFFSET: f32 = 28.0;
/// Radii of the 4 concentric accelerator rings on each [`BunchDeck3D`].
pub const RING_RADII: [f32; 4] = [5.6, 10.6, 15.6, 20.6];
/// Radius of the unified outer `Super-LHC` collider torus beneath multi-crate wavefronts.
pub const SUPER_LHC_RADIUS: f32 = 46.0;

/// Pure 3D Cartesian coordinate / vector (`+X` right, `+Y` up, `+Z` toward viewer).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub fn plus(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }

    pub fn minus(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }

    pub fn scale(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }

    pub fn dot(self, rhs: Self) -> f32 {
        self.x * rhs.x + self.y * rhs.y + self.z * rhs.z
    }

    pub fn cross(self, rhs: Self) -> Self {
        Self::new(
            self.y * rhs.z - self.z * rhs.y,
            self.z * rhs.x - self.x * rhs.z,
            self.x * rhs.y - self.y * rhs.x,
        )
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn normalized(self) -> Self {
        let len = self.length();
        if len <= 1e-6 {
            Self::new(0.0, 0.0, 1.0)
        } else {
            self.scale(1.0 / len)
        }
    }

    /// Evaluates a cubic 3D Bezier curve at `t in [0.0..=1.0]`.
    pub fn cubic_bezier(p0: Self, c1: Self, c2: Self, p3: Self, t: f32) -> Self {
        let u = (1.0 - t).clamp(0.0, 1.0);
        let tt = t.clamp(0.0, 1.0);
        let u2 = u * u;
        let t2 = tt * tt;
        p0.scale(u2 * u)
            .plus(c1.scale(3.0 * u2 * tt))
            .plus(c2.scale(3.0 * u * t2))
            .plus(p3.scale(t2 * tt))
    }
}

/// Canonical `D18` elemental color spectrum (`hex`, linear/sRGB `[r, g, b]` in `0.0..=1.0`, symbol).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElementVisualPalette {
    pub symbol: String,
    pub hex: String,
    pub glow_hex: String,
    pub rgb: [f32; 3],
}

/// Maps an [`ElementTier`] (defaulting to `Helium` when `None`) to its canonical `D20` spectrum.
pub fn element_visual_palette(tier: Option<ElementTier>) -> ElementVisualPalette {
    match tier {
        Some(ElementTier::Hydrogen) => ElementVisualPalette {
            symbol: "H".to_string(),
            hex: "#e2e8f0".to_string(),
            glow_hex: "#94a3b8".to_string(),
            rgb: [0.886, 0.910, 0.941],
        },
        Some(ElementTier::Helium) | None => ElementVisualPalette {
            symbol: "He".to_string(),
            hex: "#38bdf8".to_string(),
            glow_hex: "#0284c7".to_string(),
            rgb: [0.220, 0.741, 0.973],
        },
        Some(ElementTier::Carbon) => ElementVisualPalette {
            symbol: "C".to_string(),
            hex: "#f59e0b".to_string(),
            glow_hex: "#d97706".to_string(),
            rgb: [0.961, 0.620, 0.043],
        },
        Some(ElementTier::Neon) => ElementVisualPalette {
            symbol: "Ne".to_string(),
            hex: "#f97316".to_string(),
            glow_hex: "#ea580c".to_string(),
            rgb: [0.976, 0.451, 0.086],
        },
        Some(ElementTier::Argon) => ElementVisualPalette {
            symbol: "Ar".to_string(),
            hex: "#a855f7".to_string(),
            glow_hex: "#7e22ce".to_string(),
            rgb: [0.659, 0.333, 0.969],
        },
    }
}

/// Radius of a [`RingKind`] track on a [`BunchDeck3D`].
pub fn ring_track_radius(ring: RingKind) -> f32 {
    match ring {
        RingKind::Linac => RING_RADII[0],
        RingKind::Ps => RING_RADII[1],
        RingKind::Sps => RING_RADII[2],
        RingKind::Lhc => RING_RADII[3],
    }
}

/// Canonical polar angle (`0..2π` on the `(X, Z)` collider plane) for an [`Octant`].
pub fn octant_polar_angle(octant: Octant, secondary_chamber: bool) -> f32 {
    match octant {
        Octant::Detector => {
            if secondary_chamber {
                PI // P5 (CMS)
            } else {
                0.0 // P1 (ATLAS)
            }
        }
        Octant::Collimator => {
            if secondary_chamber {
                1.5 * PI // P7
            } else {
                0.5 * PI // P3
            }
        }
        Octant::RfCavity => 0.75 * PI,      // P4
        Octant::BeamDumpCheck => 1.25 * PI, // P6
        Octant::Quadrupole => 0.25 * PI,    // P2 / focusing arc
    }
}

/// Single concentric accelerator ring track on a [`BunchDeck3D`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RingTrack3D {
    pub ring: RingKind,
    pub label: String,
    pub radius: f32,
    pub active: bool,
    pub completed: bool,
}

/// Physical octant station beacon along a deck's outer synchrotron rim (`P1`..`P8`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OctantStation3D {
    pub code: String,
    pub label: String,
    pub theta_rad: f32,
    pub position: Vec3,
    pub active: bool,
}

/// A 3D coaxial synchrotron deck representing one crate's bunch inside a topological wavefront (`D20`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BunchDeck3D {
    pub deck_id: String,
    pub package_name: String,
    pub short_badge: String,
    pub target_kind: String,
    pub wavefront_idx: usize,
    pub bm25_score: Option<f32>,
    pub center: Vec3,
    pub outer_radius: f32,
    pub active_ring: RingKind,
    pub completed: bool,
    pub rings: Vec<RingTrack3D>,
    pub stations: Vec<OctantStation3D>,
}

/// Expanding Coulomb-barrier ignition halo around an escalated particle (`D18` / `D20`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoulombFlare3D {
    pub inner_radius: f32,
    pub outer_radius: f32,
    pub intensity: f32,
    pub color_hex: String,
}

/// Deterministic 3D orbital body for a `Neutral`, `Matter`, or `Antimatter` particle (`D20`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParticleBody3D {
    pub id: Uuid,
    pub deck_id: String,
    pub package_name: Option<String>,
    pub module_name: String,
    pub polarity: Polarity,
    pub ring: RingKind,
    pub octant: Octant,
    pub station_badge: String,
    pub orbit: u32,
    pub composite: f32,
    pub kinetic: f32,
    pub focus: f32,
    pub luminosity: f32,
    pub coherence: f32,
    pub mass: f32,
    pub churn: f32,
    pub inflammation: f32,
    pub loc: usize,
    pub owned_paths: Vec<String>,
    pub last_diagnostic: Option<String>,
    pub element_tier: Option<ElementTier>,
    pub element_symbol: String,
    pub color_hex: String,
    pub glow_hex: String,
    pub color_rgb: [f32; 3],
    pub position: Vec3,
    pub orbit_radius: f32,
    pub theta_rad: f32,
    pub omega_rad_per_sec: f32,
    pub body_radius: f32,
    pub opacity: f32,
    pub phase_locked: bool,
    pub quarantined: bool,
    pub extracted: bool,
    pub apoptosed: bool,
    /// `true` when this particle underwent Stage-2 fission and acts as a translucent parent anchor (`D14`).
    pub is_fissioned_anchor: bool,
    /// Stage-2 fission provenance tether back to the parent anchor (`D14`).
    pub parent_id: Option<Uuid>,
    pub parent_anchor_pos: Option<Vec3>,
    pub epicycle_lane_offset: f32,
    pub coulomb_flare: Option<CoulombFlare3D>,
    /// Short 3D orbital wake trail behind circulating `Matter` and `Antimatter` particles.
    pub trail: Vec<Vec3>,
}

/// Cubic 3D Bezier `TT10` / `TI-2` / `TI-8` transfer-line spline connecting wavefront decks and `Super-LHC`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransferConduit3D {
    pub conduit_id: String,
    pub from_deck: String,
    pub to_deck: String,
    pub control_points: [Vec3; 4],
    pub pulse_progress: f32,
    pub pulse_position: Vec3,
    pub active: bool,
    pub completed: bool,
    pub is_backtrack: bool,
    pub to_super_lhc: bool,
}

/// Expanding `P1` (`0 rad`) or `P5` (`π rad`) detector interaction shockwave (`D20`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollisionShockwave3D {
    pub chamber_code: String,
    pub deck_id: String,
    pub center: Vec3,
    pub theta_rad: f32,
    pub clean_annihilation: bool,
    pub passed_tests: u32,
    pub total_tests: u32,
    pub inner_radius: f32,
    pub outer_radius: f32,
    pub intensity: f32,
    pub color_hex: String,
}

/// Grand outer `Super-LHC` unified workspace collider ring below multi-crate wavefronts (`D19` / `D20`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SuperLhcTorus {
    pub center: Vec3,
    pub radius: f32,
    pub tube_radius: f32,
    pub active: bool,
    pub extracted: bool,
    pub passed_tests: u32,
    pub total_tests: u32,
}

/// Complete deterministic 3D scene snapshot projected from [`HudState`] + `elapsed_ms` (`D20`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneSnapshot {
    pub run_id: Option<Uuid>,
    pub task: String,
    pub reaction: Option<String>,
    pub phase: HudRunPhase,
    pub current_ring: RingKind,
    pub last_seq: u64,
    pub elapsed_ms: u64,
    pub total_orbits: u32,
    pub total_tokens: u64,
    pub mean_active_composite: f32,
    pub active_particle_count: usize,
    pub fissioned_parent_count: usize,
    pub coulomb_ignitions: u32,
    pub cross_crate_backtracks: u32,
    pub s3_permits: usize,
    pub s3_max_permits: usize,
    pub s3_ema_failure: f32,
    pub wavefront_planner_source: Option<String>,
    pub decks: Vec<BunchDeck3D>,
    pub super_lhc: Option<SuperLhcTorus>,
    pub particles: Vec<ParticleBody3D>,
    pub conduits: Vec<TransferConduit3D>,
    pub shockwaves: Vec<CollisionShockwave3D>,
}

/// 3D orbit camera pose with pure-Rust column-major `[f32; 16]` view-projection matrix (`D20`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CameraPose {
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub distance: f32,
    pub fov_y_rad: f32,
    pub target: Vec3,
    pub viewport_width: u32,
    pub viewport_height: u32,
}

impl Default for CameraPose {
    fn default() -> Self {
        Self {
            yaw_rad: -0.62,
            pitch_rad: 0.56,
            distance: 78.0,
            fov_y_rad: 0.72,
            target: Vec3::ZERO,
            viewport_width: 1440,
            viewport_height: 900,
        }
    }
}

/// Projected 2D viewport point + normalized device depth for Painter's back-to-front sorting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectedPoint {
    pub x: f32,
    pub y: f32,
    /// Camera-space distance along view ray (`> 0.0` when in front of camera).
    pub depth: f32,
    /// Perspective scale factor (`focal_px / depth`) for 3D-proportional screen radii.
    pub scale: f32,
}

impl CameraPose {
    /// Automatically frames single-deck or multi-wavefront stepped collider topologies cleanly.
    pub fn auto_frame(scene: &SceneSnapshot) -> Self {
        let mut min_y = 0.0f32;
        let mut max_y = 0.0f32;
        let mut max_horiz = RING_RADII[3] + 6.0;

        for deck in &scene.decks {
            min_y = min_y.min(deck.center.y);
            max_y = max_y.max(deck.center.y);
            let h = (deck.center.x.hypot(deck.center.z)) + deck.outer_radius + 4.0;
            max_horiz = max_horiz.max(h);
        }
        if let Some(slhc) = &scene.super_lhc {
            min_y = min_y.min(slhc.center.y);
            max_horiz = max_horiz.max(slhc.radius + 6.0);
        }

        let mid_y = 0.5 * (min_y + max_y);
        let vertical_span = (max_y - min_y).abs();
        let distance = (max_horiz * 2.15 + vertical_span * 1.10).clamp(64.0, 175.0);

        Self {
            yaw_rad: -0.62,
            pitch_rad: if scene.decks.len() > 1 { 0.52 } else { 0.60 },
            distance,
            fov_y_rad: 0.72,
            target: Vec3::new(0.0, mid_y - 1.0, 0.0),
            viewport_width: 1440,
            viewport_height: 900,
        }
    }

    /// Eye position in world space orbiting `target` at `(yaw_rad, pitch_rad, distance)`.
    pub fn eye_position(&self) -> Vec3 {
        let cp = self.pitch_rad.cos();
        let sp = self.pitch_rad.sin();
        let cy = self.yaw_rad.cos();
        let sy = self.yaw_rad.sin();
        let offset = Vec3::new(
            self.distance * cp * sy,
            self.distance * sp,
            self.distance * cp * cy,
        );
        self.target.plus(offset)
    }

    /// Orthonormal camera basis `(right, up, forward_into_scene)`.
    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let eye = self.eye_position();
        let forward = self.target.minus(eye).normalized();
        let world_up = Vec3::new(0.0, 1.0, 0.0);
        let mut right = forward.cross(world_up);
        if right.length() <= 1e-5 {
            right = Vec3::new(1.0, 0.0, 0.0);
        } else {
            right = right.normalized();
        }
        let up = right.cross(forward).normalized();
        (right, up, forward)
    }

    /// Column-major `[f32; 16]` `Projection * View` matrix (OpenGL/WebGL/WebGPU clip conventions).
    pub fn view_projection_matrix(&self) -> [f32; 16] {
        let eye = self.eye_position();
        let (right, up, forward) = self.basis();
        let back = forward.scale(-1.0);

        // Column-major View matrix:
        let view = [
            right.x,
            up.x,
            back.x,
            0.0,
            right.y,
            up.y,
            back.y,
            0.0,
            right.z,
            up.z,
            back.z,
            0.0,
            -right.dot(eye),
            -up.dot(eye),
            -back.dot(eye),
            1.0,
        ];

        let aspect = (self.viewport_width.max(1) as f32) / (self.viewport_height.max(1) as f32);
        let f = 1.0 / (0.5 * self.fov_y_rad.clamp(0.15, 2.4)).tan();
        let near = 1.0f32;
        let far = 600.0f32;
        let nf = 1.0 / (near - far);

        let proj = [
            f / aspect,
            0.0,
            0.0,
            0.0,
            0.0,
            f,
            0.0,
            0.0,
            0.0,
            0.0,
            (far + near) * nf,
            -1.0,
            0.0,
            0.0,
            (2.0 * far * near) * nf,
            0.0,
        ];

        mul_mat4_col_major(&proj, &view)
    }

    /// Projects a world-space [`Vec3`] onto 2D SVG pixel coordinates (`0..viewport_width`, `0..viewport_height`).
    pub fn project_point(&self, world: Vec3) -> Option<ProjectedPoint> {
        let eye = self.eye_position();
        let (right, up, forward) = self.basis();
        let rel = world.minus(eye);
        let depth = rel.dot(forward);
        if depth <= 0.25 {
            return None;
        }
        let cam_x = rel.dot(right);
        let cam_y = rel.dot(up);

        let h = self.viewport_height.max(1) as f32;
        let w = self.viewport_width.max(1) as f32;
        let focal_px = (0.5 * h) / (0.5 * self.fov_y_rad.clamp(0.15, 2.4)).tan();
        let scale = focal_px / depth;

        let sx = 0.5 * w + cam_x * scale;
        let sy = 0.5 * h - cam_y * scale;
        Some(ProjectedPoint {
            x: sx,
            y: sy,
            depth,
            scale,
        })
    }
}

fn mul_mat4_col_major(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for col in 0..4 {
        for row in 0..4 {
            let mut sum = 0.0f32;
            for k in 0..4 {
                sum += a[k * 4 + row] * b[col * 4 + k];
            }
            out[col * 4 + row] = sum;
        }
    }
    out
}

/// Deterministically projects a [`HudState`] at timestamp `elapsed_ms` into a 3D [`SceneSnapshot`].
pub fn project_hud_scene(hud: &HudState, elapsed_ms: u64) -> SceneSnapshot {
    let t_sec = (elapsed_ms as f32) / 1000.0;
    let pulse_wave = (t_sec * 3.2).sin() * 0.5 + 0.5; // [0.0 .. 1.0]

    // 1. Discover wavefront topology (`Wavefront 0 .. W-1`).
    let mut wf_levels: Vec<Vec<String>> = if !hud.wavefronts.is_empty() {
        hud.wavefronts.clone()
    } else if !hud.bunch_assignments.is_empty() {
        let mut by_wf: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for a in &hud.bunch_assignments {
            let entry = by_wf.entry(a.wavefront_idx).or_default();
            if !entry.contains(&a.package_name) {
                entry.push(a.package_name.clone());
            }
        }
        by_wf.into_values().collect()
    } else {
        let pkgs = hud.distinct_packages();
        if pkgs.is_empty() {
            vec![vec!["primary".to_string()]]
        } else {
            vec![pkgs]
        }
    };
    if wf_levels.is_empty() {
        wf_levels.push(vec!["primary".to_string()]);
    }

    let total_packages: usize = wf_levels.iter().map(Vec::len).sum();
    let is_multi_crate = total_packages > 1;

    // Build lookup tables for per-package target kind & active ring.
    let mut pkg_target_kind: BTreeMap<String, String> = BTreeMap::new();
    for a in &hud.bunch_assignments {
        pkg_target_kind.insert(a.package_name.clone(), a.target_kind.label().to_string());
    }
    for p in &hud.particles {
        if let (Some(pkg), Some(tk)) = (&p.package_name, &p.target_kind) {
            pkg_target_kind
                .entry(pkg.clone())
                .or_insert_with(|| tk.label().to_string());
        }
    }

    // 2. Construct stepped coaxial `BunchDeck3D`s.
    let mut decks: Vec<BunchDeck3D> = Vec::with_capacity(total_packages);
    let mut deck_index_by_id: BTreeMap<String, usize> = BTreeMap::new();

    for (wf_idx, pkgs) in wf_levels.iter().enumerate() {
        let count = pkgs.len().max(1);
        let y = -(wf_idx as f32) * DECK_ELEVATION_STEP;

        for (sib_idx, pkg_name) in pkgs.iter().enumerate() {
            let center = if count == 1 {
                Vec3::new(0.0, y, 0.0)
            } else {
                // Arrange sibling bunches symmetrically on `(X, Z)` around the central synchrotron axis.
                let az = if count == 2 {
                    if sib_idx == 0 { PI } else { 0.0 }
                } else {
                    (sib_idx as f32) * TAU / (count as f32)
                };
                Vec3::new(
                    SIBLING_DECK_OFFSET * az.cos(),
                    y,
                    SIBLING_DECK_OFFSET * az.sin() * 0.65,
                )
            };

            let deck_active_ring = infer_deck_ring(hud, pkg_name, is_multi_crate);
            let deck_completed = hud.phase == HudRunPhase::Extracted
                || (is_multi_crate && wf_idx < hud.active_wavefront_idx)
                || hud
                    .particles
                    .iter()
                    .filter(|p| {
                        !p.fissioned
                            && (p.package_name.as_deref() == Some(pkg_name.as_str())
                                || !is_multi_crate)
                    })
                    .all(|p| p.extracted)
                    && hud.particles.iter().any(|p| {
                        p.package_name.as_deref() == Some(pkg_name.as_str()) || !is_multi_crate
                    });

            let rings: Vec<RingTrack3D> = [
                (RingKind::Linac, "LINAC"),
                (RingKind::Ps, "PS"),
                (RingKind::Sps, "SPS"),
                (RingKind::Lhc, "LHC"),
            ]
            .into_iter()
            .map(|(rk, lbl)| RingTrack3D {
                ring: rk,
                label: lbl.to_string(),
                radius: ring_track_radius(rk),
                active: deck_active_ring == rk && hud.phase == HudRunPhase::Circulating,
                completed: deck_completed || deck_active_ring > rk,
            })
            .collect();

            let outer_r = RING_RADII[3];
            let stations = build_octant_stations(hud, center, outer_r);
            let badge = if pkg_name == "primary" {
                "bunch".to_string()
            } else {
                short_package_badge(pkg_name)
            };
            let target_kind = pkg_target_kind
                .get(pkg_name)
                .cloned()
                .unwrap_or_else(|| "lib".to_string());

            let idx = decks.len();
            deck_index_by_id.insert(pkg_name.clone(), idx);
            decks.push(BunchDeck3D {
                deck_id: pkg_name.clone(),
                package_name: pkg_name.clone(),
                short_badge: badge,
                target_kind,
                wavefront_idx: wf_idx,
                bm25_score: hud.wavefront_package_scores.get(pkg_name).copied(),
                center,
                outer_radius: outer_r,
                active_ring: deck_active_ring,
                completed: deck_completed,
                rings,
                stations,
            });
        }
    }

    // 3. Construct unified outer `SuperLhcTorus` when `is_multi_crate`.
    let super_lhc = if is_multi_crate {
        let slhc_y = -(wf_levels.len() as f32) * DECK_ELEVATION_STEP + 2.0;
        let slhc_active = hud.current_ring == RingKind::Lhc || hud.phase == HudRunPhase::Extracted;
        Some(SuperLhcTorus {
            center: Vec3::new(0.0, slhc_y, 0.0),
            radius: SUPER_LHC_RADIUS,
            tube_radius: 1.35,
            active: slhc_active,
            extracted: hud.phase == HudRunPhase::Extracted,
            passed_tests: hud.collision_passed_tests,
            total_tests: hud.collision_total_tests,
        })
    } else {
        None
    };

    // 4. Project `ParticleBody3D` orbital bodies, Stage-2 fission epicycle sub-lanes, & wake trails.
    let particles = build_particle_bodies(hud, &decks, &deck_index_by_id, t_sec, pulse_wave);

    // 5. Project cubic 3D Bezier `TransferConduit3D` (`TT10` inter-wavefront + `Super-LHC` feeders).
    let conduits = build_transfer_conduits(
        hud,
        &decks,
        &deck_index_by_id,
        &wf_levels,
        super_lhc.as_ref(),
        t_sec,
    );

    // 6. Project `P1` (`0 rad`) & `P5` (`π rad`) `CollisionShockwave3D` chambers.
    let shockwaves = build_collision_shockwaves(hud, &decks, super_lhc.as_ref(), pulse_wave);

    // Aggregate active particle summary metrics directly from `hud.particles`.
    let mut active_count = 0usize;
    let mut fissioned_count = 0usize;
    let mut comp_sum = 0.0f32;
    for p in &hud.particles {
        if p.fissioned {
            fissioned_count += 1;
        } else {
            active_count += 1;
            if p.composite.is_finite() {
                comp_sum += p.composite;
            }
        }
    }
    let mean_active_composite = if active_count > 0 {
        (comp_sum / (active_count as f32)).clamp(0.0, 1.0)
    } else {
        0.0
    };

    SceneSnapshot {
        run_id: hud.run_id,
        task: hud.task.clone(),
        reaction: hud.reaction.clone(),
        phase: hud.phase,
        current_ring: hud.current_ring,
        last_seq: hud.last_seq,
        elapsed_ms,
        total_orbits: hud.total_orbits,
        total_tokens: hud.total_tokens,
        mean_active_composite,
        active_particle_count: active_count,
        fissioned_parent_count: fissioned_count,
        coulomb_ignitions: hud.coulomb_ignitions,
        cross_crate_backtracks: hud.cross_crate_backtracks,
        s3_permits: hud.s3_permits,
        s3_max_permits: hud.s3_max_permits,
        s3_ema_failure: hud.s3_ema_failure,
        wavefront_planner_source: hud.wavefront_planner_source.clone(),
        decks,
        super_lhc,
        particles,
        conduits,
        shockwaves,
    }
}

fn infer_deck_ring(hud: &HudState, pkg_name: &str, is_multi_crate: bool) -> RingKind {
    if !is_multi_crate {
        return hud.current_ring;
    }
    hud.particles
        .iter()
        .filter(|p| p.package_name.as_deref() == Some(pkg_name) && !p.fissioned)
        .map(|p| p.ring)
        .max()
        .unwrap_or(RingKind::Linac)
}

fn build_octant_stations(hud: &HudState, center: Vec3, outer_r: f32) -> Vec<OctantStation3D> {
    let station_specs: [(&str, &str, f32, Option<Octant>); 8] = [
        ("P1", "ATLAS DET", 0.0, Some(Octant::Detector)),
        ("P2", "TI-2 INJ", FRAC_PI_4, Some(Octant::Quadrupole)),
        (
            "P3",
            "COLLIMATOR",
            2.0 * FRAC_PI_4,
            Some(Octant::Collimator),
        ),
        ("P4", "RF CAVITY", 3.0 * FRAC_PI_4, Some(Octant::RfCavity)),
        ("P5", "CMS DET", PI, Some(Octant::Detector)),
        (
            "P6",
            "BEAM DUMP",
            5.0 * FRAC_PI_4,
            Some(Octant::BeamDumpCheck),
        ),
        (
            "P7",
            "COLLIMATOR",
            6.0 * FRAC_PI_4,
            Some(Octant::Collimator),
        ),
        ("P8", "TI-8 INJ", 7.0 * FRAC_PI_4, Some(Octant::Quadrupole)),
    ];

    let active_octants: [Option<Octant>; 3] = [
        hud.active_neutral.as_ref().map(|a| a.octant),
        hud.active_matter.as_ref().map(|a| a.octant),
        hud.active_antimatter.as_ref().map(|a| a.octant),
    ];

    station_specs
        .into_iter()
        .map(|(code, label, theta, oct_opt)| {
            let r = outer_r + 1.1;
            let pos = Vec3::new(
                center.x + r * theta.cos(),
                center.y,
                center.z + r * theta.sin(),
            );
            let active = oct_opt.is_some_and(|o| active_octants.contains(&Some(o)));
            OctantStation3D {
                code: code.to_string(),
                label: label.to_string(),
                theta_rad: theta,
                position: pos,
                active,
            }
        })
        .collect()
}

fn build_particle_bodies(
    hud: &HudState,
    decks: &[BunchDeck3D],
    deck_index_by_id: &BTreeMap<String, usize>,
    t_sec: f32,
    pulse_wave: f32,
) -> Vec<ParticleBody3D> {
    if hud.particles.is_empty() || decks.is_empty() {
        return Vec::new();
    }

    // Group indices by `(deck_idx, polarity)` so sibling particles in the same beam spread evenly.
    let mut group_slots: BTreeMap<(usize, u8), Vec<usize>> = BTreeMap::new();
    for (idx, row) in hud.particles.iter().enumerate() {
        let deck_idx = resolve_particle_deck_idx(row, deck_index_by_id);
        let pol_key = match row.polarity {
            Polarity::Neutral => 0,
            Polarity::Matter => 1,
            Polarity::Antimatter => 2,
        };
        group_slots
            .entry((deck_idx, pol_key))
            .or_default()
            .push(idx);
    }

    // Map Stage-2 fissioned parent rows (`fissioned == true`) so children tether to them (`D14`).
    let mut fission_parents: Vec<(usize, &HudParticleRow)> = Vec::new();
    for (idx, row) in hud.particles.iter().enumerate() {
        if row.fissioned {
            fission_parents.push((idx, row));
        }
    }

    // First compute base anchor positions for every particle (so fissioned parent anchors are known).
    struct RawPlacement {
        deck_idx: usize,
        orbit_radius: f32,
        theta_rad: f32,
        omega: f32,
        y_offset: f32,
        epicycle_lane_offset: f32,
        parent_row_idx: Option<usize>,
    }

    let mut placements: Vec<RawPlacement> = Vec::with_capacity(hud.particles.len());
    let mut child_ordinal_per_parent: BTreeMap<usize, usize> = BTreeMap::new();

    for (idx, row) in hud.particles.iter().enumerate() {
        let deck_idx = resolve_particle_deck_idx(row, deck_index_by_id);
        let pol_key = match row.polarity {
            Polarity::Neutral => 0,
            Polarity::Matter => 1,
            Polarity::Antimatter => 2,
        };
        let siblings = &group_slots[&(deck_idx, pol_key)];
        let slot_pos = siblings.iter().position(|&i| i == idx).unwrap_or(0);
        let slot_len = siblings.len().max(1);

        // Detect Stage-2 fission parent match (`parent` -> `parent::child`).
        let parent_match = if !row.fissioned {
            fission_parents.iter().find(|&&(p_idx, p_row)| {
                let p_deck = resolve_particle_deck_idx(p_row, deck_index_by_id);
                p_deck == deck_idx
                    && p_row.polarity == row.polarity
                    && row
                        .module_name
                        .strip_prefix(p_row.module_name.as_str())
                        .is_some_and(|rest| rest.starts_with("::"))
                    && p_idx != idx
            })
        } else {
            None
        };

        let (epicycle_lane_offset, y_offset, parent_row_idx) =
            if let Some(&(p_idx, _)) = parent_match {
                let ord = *child_ordinal_per_parent
                    .entry(p_idx)
                    .and_modify(|c| *c += 1)
                    .or_insert(0);
                // Alternate inner/outer epicycle sub-lanes (`+1.15`, `-1.15`, `+2.10`, `-2.10`).
                let sign = if ord.is_multiple_of(2) { 1.0 } else { -1.0 };
                let tier = ((ord / 2) + 1) as f32;
                (sign * 1.05 * tier, sign * 0.42, Some(p_idx))
            } else {
                let pol_y = match row.polarity {
                    Polarity::Neutral => 0.15,
                    Polarity::Matter => 0.22,
                    Polarity::Antimatter => -0.22,
                };
                (0.0, pol_y, None)
            };

        let base_r = ring_track_radius(row.ring);
        let orbit_radius = (base_r + epicycle_lane_offset).max(2.6);

        let base_speed = match row.ring {
            RingKind::Linac => 0.0,
            RingKind::Ps => 1.25,
            RingKind::Sps => 1.95,
            RingKind::Lhc => 2.65,
        };
        let energy_factor = 0.55 + 0.45 * row.composite.clamp(0.0, 1.0);
        let raw_omega = match row.polarity {
            Polarity::Neutral => 0.0,
            Polarity::Matter => -base_speed * energy_factor, // Clockwise (`ω < 0`)
            Polarity::Antimatter => base_speed * energy_factor, // Counter-clockwise (`ω > 0`)
        };

        let pol_phase_bias = match row.polarity {
            Polarity::Neutral => 0.75 * PI, // Stationed near P4 RF / Linac spine
            Polarity::Matter => 0.32,
            Polarity::Antimatter => PI - 0.32,
        };
        let phase_offset =
            (pol_phase_bias + (slot_pos as f32) * TAU / (slot_len as f32)).rem_euclid(TAU);

        let (theta_rad, omega) = if row.polarity == Polarity::Neutral {
            let spread = ((slot_pos as f32) - ((slot_len - 1) as f32) * 0.5) * 0.45;
            ((0.75 * PI + spread).rem_euclid(TAU), 0.0)
        } else if row.fissioned {
            // Fissioned parent anchor parks steadily at its Stage-2 freeze azimuth.
            (phase_offset, 0.0)
        } else if row.phase_locked {
            // Clamped to TI-2 / TI-8 extraction gate awaiting lagging peers.
            let gate = if row.polarity == Polarity::Matter {
                FRAC_PI_4
            } else {
                7.0 * FRAC_PI_4
            };
            let spread = (slot_pos as f32) * 0.14;
            ((gate + spread).rem_euclid(TAU), 0.0)
        } else if row.extracted {
            // Extracted beams park symmetrically flanking P1 (0 rad) & P5 (π rad) chambers.
            let chamber = if slot_pos.is_multiple_of(2) { 0.0 } else { PI };
            let flank = if row.polarity == Polarity::Matter {
                -0.18 - (slot_pos as f32) * 0.09
            } else {
                0.18 + (slot_pos as f32) * 0.09
            };
            ((chamber + flank).rem_euclid(TAU), 0.0)
        } else if row.octant == Octant::Detector
            && (hud
                .active_matter
                .as_ref()
                .is_some_and(|a| a.particle_id == row.id)
                || hud
                    .active_antimatter
                    .as_ref()
                    .is_some_and(|a| a.particle_id == row.id))
        {
            // Actively colliding inside P1 / P5 detector chamber!
            let chamber = if slot_pos.is_multiple_of(2) { 0.0 } else { PI };
            let offset = if row.polarity == Polarity::Matter {
                -0.05
            } else {
                0.05
            };
            ((chamber + offset).rem_euclid(TAU), 0.0)
        } else {
            (
                (phase_offset + raw_omega * t_sec).rem_euclid(TAU),
                raw_omega,
            )
        };

        placements.push(RawPlacement {
            deck_idx,
            orbit_radius,
            theta_rad,
            omega,
            y_offset,
            epicycle_lane_offset,
            parent_row_idx,
        });
    }

    let world_positions: Vec<Vec3> = placements
        .iter()
        .map(|pl| {
            let c = decks[pl.deck_idx].center;
            Vec3::new(
                c.x + pl.orbit_radius * pl.theta_rad.cos(),
                c.y + pl.y_offset,
                c.z + pl.orbit_radius * pl.theta_rad.sin(),
            )
        })
        .collect();

    let mut out = Vec::with_capacity(hud.particles.len());
    for (idx, row) in hud.particles.iter().enumerate() {
        let pl = &placements[idx];
        let deck = &decks[pl.deck_idx];
        let palette = element_visual_palette(row.element_tier);
        let pos = world_positions[idx];

        let (parent_id, parent_anchor_pos) = if let Some(p_idx) = pl.parent_row_idx {
            (Some(hud.particles[p_idx].id), Some(world_positions[p_idx]))
        } else {
            (None, None)
        };

        let coulomb_flare = if row.coulomb_active {
            Some(CoulombFlare3D {
                inner_radius: 1.45 + 0.35 * pulse_wave,
                outer_radius: 2.55 + 0.85 * pulse_wave,
                intensity: 0.75 + 0.25 * pulse_wave,
                color_hex: palette.hex.clone(),
            })
        } else {
            None
        };

        // Compute 6-point curved orbital wake behind moving particles (or subtle arc on extracted beams).
        let mut trail = Vec::new();
        if row.polarity != Polarity::Neutral && !row.fissioned && !row.apoptosed {
            let dir = if row.polarity == Polarity::Matter {
                1.0f32 // Wake trails behind clockwise motion (`+theta`)
            } else {
                -1.0f32 // Wake trails behind counter-clockwise motion (`-theta`)
            };
            let arc_span = if pl.omega.abs() > 0.01 { 0.42 } else { 0.22 };
            for step in 1..=6 {
                let frac = (step as f32) / 6.0;
                let th = pl.theta_rad + dir * arc_span * frac;
                trail.push(Vec3::new(
                    deck.center.x + pl.orbit_radius * th.cos(),
                    deck.center.y + pl.y_offset,
                    deck.center.z + pl.orbit_radius * th.sin(),
                ));
            }
        }

        let body_radius = if row.fissioned {
            0.82
        } else if row.polarity == Polarity::Neutral {
            0.78
        } else {
            0.88 + 0.42 * row.morphogens.mass.clamp(0.0, 1.0)
        };

        let opacity = if row.fissioned {
            0.40
        } else if row.apoptosed {
            0.25
        } else {
            1.0
        };

        out.push(ParticleBody3D {
            id: row.id,
            deck_id: deck.deck_id.clone(),
            package_name: row.package_name.clone(),
            module_name: row.module_name.clone(),
            polarity: row.polarity,
            ring: row.ring,
            octant: row.octant,
            station_badge: row.station_badge.clone(),
            orbit: row.orbit,
            composite: row.composite,
            kinetic: row.energy.kinetic,
            focus: row.energy.focus,
            luminosity: row.energy.luminosity,
            coherence: row.energy.coherence,
            mass: row.morphogens.mass,
            churn: row.morphogens.churn,
            inflammation: row.morphogens.inflammation,
            loc: row.loc,
            owned_paths: row
                .owned_paths
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
            last_diagnostic: row.last_diagnostic.clone(),
            element_tier: row.element_tier,
            element_symbol: palette.symbol,
            color_hex: palette.hex,
            glow_hex: palette.glow_hex,
            color_rgb: palette.rgb,
            position: pos,
            orbit_radius: pl.orbit_radius,
            theta_rad: pl.theta_rad,
            omega_rad_per_sec: pl.omega,
            body_radius,
            opacity,
            phase_locked: row.phase_locked,
            quarantined: row.quarantined,
            extracted: row.extracted,
            apoptosed: row.apoptosed,
            is_fissioned_anchor: row.fissioned,
            parent_id,
            parent_anchor_pos,
            epicycle_lane_offset: pl.epicycle_lane_offset,
            coulomb_flare,
            trail,
        });
    }
    out
}

fn resolve_particle_deck_idx(
    row: &HudParticleRow,
    deck_index_by_id: &BTreeMap<String, usize>,
) -> usize {
    if let Some(pkg) = &row.package_name
        && let Some(&idx) = deck_index_by_id.get(pkg)
    {
        return idx;
    }
    0
}

fn build_transfer_conduits(
    hud: &HudState,
    decks: &[BunchDeck3D],
    deck_index_by_id: &BTreeMap<String, usize>,
    wf_levels: &[Vec<String>],
    super_lhc: Option<&SuperLhcTorus>,
    t_sec: f32,
) -> Vec<TransferConduit3D> {
    let mut conduits = Vec::new();
    if decks.len() <= 1 {
        return conduits;
    }

    // Collect directed `(from_pkg, to_pkg)` edges from `hud.wavefront_edges`, or connect adjacent wavefronts.
    let mut edges: Vec<(String, String)> = hud.wavefront_edges.clone();
    if edges.is_empty() && wf_levels.len() > 1 {
        for w in 0..(wf_levels.len() - 1) {
            for up in &wf_levels[w] {
                for down in &wf_levels[w + 1] {
                    edges.push((up.clone(), down.clone()));
                }
            }
        }
    }

    for (edge_idx, (up_pkg, down_pkg)) in edges.iter().enumerate() {
        let (Some(&up_i), Some(&down_i)) =
            (deck_index_by_id.get(up_pkg), deck_index_by_id.get(down_pkg))
        else {
            continue;
        };
        let up_deck = &decks[up_i];
        let down_deck = &decks[down_i];

        // Depart from upstream `SPS` extraction rim facing toward downstream deck, inject into downstream `Linac` rim!
        let dx = down_deck.center.x - up_deck.center.x;
        let dz = down_deck.center.z - up_deck.center.z;
        let bearing = if dx.abs() + dz.abs() > 0.5 {
            dz.atan2(dx)
        } else {
            FRAC_PI_4 + (edge_idx as f32) * 0.65
        };

        let r_sps = ring_track_radius(RingKind::Sps);
        let r_linac = ring_track_radius(RingKind::Linac);
        let p0 = Vec3::new(
            up_deck.center.x + r_sps * bearing.cos(),
            up_deck.center.y,
            up_deck.center.z + r_sps * bearing.sin(),
        );
        let inject_angle = bearing + PI;
        let p3 = Vec3::new(
            down_deck.center.x + r_linac * inject_angle.cos(),
            down_deck.center.y,
            down_deck.center.z + r_linac * inject_angle.sin(),
        );
        let dy = (p0.y - p3.y).abs().max(6.0);
        let c1 = Vec3::new(
            p0.x + 3.5 * bearing.cos(),
            p0.y - 0.42 * dy,
            p0.z + 3.5 * bearing.sin(),
        );
        let c2 = Vec3::new(
            p3.x + 2.5 * inject_angle.cos(),
            p3.y + 0.42 * dy,
            p3.z + 2.5 * inject_angle.sin(),
        );

        let is_backtrack = hud.cross_crate_backtracks > 0
            && hud.feed.iter().any(|f| {
                f.summary.contains("Cross-crate S4 backtrack")
                    && f.summary.contains(down_pkg)
                    && f.summary.contains(up_pkg)
            });

        let active = hud.phase == HudRunPhase::Extracted
            || hud.active_wavefront_idx >= down_deck.wavefront_idx;
        let completed = hud.phase == HudRunPhase::Extracted
            || hud.active_wavefront_idx > down_deck.wavefront_idx
            || down_deck.completed;

        let raw_p = (t_sec * 0.72 + (edge_idx as f32) * 0.31).rem_euclid(1.0);
        let pulse_progress = if is_backtrack && hud.phase == HudRunPhase::Circulating {
            1.0 - raw_p
        } else {
            raw_p
        };
        let pulse_position = Vec3::cubic_bezier(p0, c1, c2, p3, pulse_progress);

        conduits.push(TransferConduit3D {
            conduit_id: format!("tt10:{up_pkg}->{down_pkg}"),
            from_deck: up_pkg.clone(),
            to_deck: down_pkg.clone(),
            control_points: [p0, c1, c2, p3],
            pulse_progress,
            pulse_position,
            active,
            completed,
            is_backtrack,
            to_super_lhc: false,
        });
    }

    // Connect each deck's outer `LHC` extraction port down into `SuperLhcTorus` `P1`/`P5` chambers!
    if let Some(slhc) = super_lhc {
        for (idx, deck) in decks.iter().enumerate() {
            let chamber_theta = if idx.is_multiple_of(2) { 0.0 } else { PI };
            let depart_theta = chamber_theta + ((idx as f32) - 1.0) * 0.22;
            let p0 = Vec3::new(
                deck.center.x + deck.outer_radius * depart_theta.cos(),
                deck.center.y,
                deck.center.z + deck.outer_radius * depart_theta.sin(),
            );
            let p3 = Vec3::new(
                slhc.center.x + slhc.radius * chamber_theta.cos(),
                slhc.center.y,
                slhc.center.z + slhc.radius * chamber_theta.sin(),
            );
            let dy = (p0.y - p3.y).abs().max(8.0);
            let c1 = Vec3::new(
                p0.x + 6.0 * depart_theta.cos(),
                p0.y - 0.45 * dy,
                p0.z + 6.0 * depart_theta.sin(),
            );
            let c2 = Vec3::new(p3.x * 0.88, p3.y + 0.45 * dy, p3.z * 0.88);
            let pulse_progress = (t_sec * 0.60 + (idx as f32) * 0.27).rem_euclid(1.0);
            let pulse_position = Vec3::cubic_bezier(p0, c1, c2, p3, pulse_progress);

            conduits.push(TransferConduit3D {
                conduit_id: format!(
                    "super_lhc:{}->P{}",
                    deck.deck_id,
                    if idx.is_multiple_of(2) { 1 } else { 5 }
                ),
                from_deck: deck.deck_id.clone(),
                to_deck: "super_lhc".to_string(),
                control_points: [p0, c1, c2, p3],
                pulse_progress,
                pulse_position,
                active: slhc.active,
                completed: slhc.extracted,
                is_backtrack: false,
                to_super_lhc: true,
            });
        }
    }

    conduits
}

fn build_collision_shockwaves(
    hud: &HudState,
    decks: &[BunchDeck3D],
    super_lhc: Option<&SuperLhcTorus>,
    pulse_wave: f32,
) -> Vec<CollisionShockwave3D> {
    let Some(clean) = hud.last_collision_passed else {
        return Vec::new();
    };

    let (deck_id, base_center, ring_r) = if let Some(slhc) = super_lhc
        && (slhc.active || slhc.extracted)
    {
        ("super_lhc".to_string(), slhc.center, slhc.radius)
    } else if let Some(deck) = decks
        .iter()
        .find(|d| d.wavefront_idx == hud.active_wavefront_idx)
        .or_else(|| decks.first())
    {
        let r = ring_track_radius(deck.active_ring.max(RingKind::Sps));
        (deck.deck_id.clone(), deck.center, r)
    } else {
        return Vec::new();
    };

    let color_hex = if clean {
        "#10b981".to_string() // Emerald-gold clean annihilation
    } else {
        "#ef4444".to_string() // Crimson collision fracture
    };

    [("P1", 0.0f32), ("P5", PI)]
        .into_iter()
        .map(|(code, theta)| {
            let center = Vec3::new(
                base_center.x + ring_r * theta.cos(),
                base_center.y,
                base_center.z + ring_r * theta.sin(),
            );
            CollisionShockwave3D {
                chamber_code: code.to_string(),
                deck_id: deck_id.clone(),
                center,
                theta_rad: theta,
                clean_annihilation: clean,
                passed_tests: hud.collision_passed_tests,
                total_tests: hud.collision_total_tests,
                inner_radius: 1.5 + 0.55 * pulse_wave,
                outer_radius: 3.4 + 1.35 * pulse_wave,
                intensity: 0.72 + 0.28 * pulse_wave,
                color_hex: color_hex.clone(),
            }
        })
        .collect()
}

// ============================================================================
// Pure-Rust Dark-Space 3D Camera-Projected SVG Exporter (`render_scene_svg`)
// ============================================================================

#[derive(Debug)]
struct SvgDepthItem {
    depth: f32,
    order: usize,
    markup: String,
}

/// Projects [`SceneSnapshot`] through [`CameraPose`] using back-to-front Painter's depth sorting
/// and emits a self-contained dark-space `.svg` collider observatory frame (`D6` / `D20`).
pub fn render_scene_svg(scene: &SceneSnapshot, camera: &CameraPose) -> String {
    let w = camera.viewport_width.max(320);
    let h = camera.viewport_height.max(240);
    let mut svg = String::with_capacity(48_000);

    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">"#
    );

    // 1. Gradients & soft neon glow filter definitions (100% `resvg` & browser compatible).
    let _ = writeln!(
        svg,
        r##"  <defs>
    <radialGradient id="bg-nebula" cx="50%" cy="46%" r="68%">
      <stop offset="0%" stop-color="#0b132b"/>
      <stop offset="52%" stop-color="#060a17"/>
      <stop offset="100%" stop-color="#02040a"/>
    </radialGradient>
    <radialGradient id="core-flare" cx="50%" cy="46%" r="36%">
      <stop offset="0%" stop-color="#38bdf8" stop-opacity="0.13"/>
      <stop offset="55%" stop-color="#6366f1" stop-opacity="0.04"/>
      <stop offset="100%" stop-color="#02040a" stop-opacity="0.0"/>
    </radialGradient>
    <linearGradient id="hud-glass" x1="0%" y1="0%" x2="0%" y2="100%">
      <stop offset="0%" stop-color="#0f172a" stop-opacity="0.90"/>
      <stop offset="100%" stop-color="#090d1a" stop-opacity="0.92"/>
    </linearGradient>
    <filter id="neon-bloom" x="-40%" y="-40%" width="180%" height="180%">
      <feGaussianBlur stdDeviation="3.2" result="blur"/>
      <feMerge>
        <feMergeNode in="blur"/>
        <feMergeNode in="SourceGraphic"/>
      </feMerge>
    </filter>
  </defs>
  <rect width="{w}" height="{h}" fill="url(#bg-nebula)"/>
  <rect width="{w}" height="{h}" fill="url(#core-flare)"/>"##
    );

    // Subtle background starfield / Cherenkov dust specks (deterministic LCG).
    let mut seed = 0x4841_4452_4f4e_2026u64;
    for i in 0usize..56 {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let sx = ((seed >> 16) % u64::from(w)) as f32;
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let sy = 64.0 + (((seed >> 16) % u64::from(h.saturating_sub(128).max(1))) as f32);
        let r = if i.is_multiple_of(7) { 1.45 } else { 0.85 };
        let op = if i.is_multiple_of(5) { 0.34 } else { 0.16 };
        let col = if i.is_multiple_of(9) {
            "#38bdf8"
        } else {
            "#cbd5e1"
        };
        let _ = writeln!(
            svg,
            r#"  <circle cx="{sx:.1}" cy="{sy:.1}" r="{r:.2}" fill="{col}" fill-opacity="{op:.2}"/>"#
        );
    }

    // Central vertical coaxial synchrotron laser spine (`x = 0, z = 0`).
    let mut min_axis_y = 6.0f32;
    let mut max_axis_y = -6.0f32;
    for d in &scene.decks {
        min_axis_y = min_axis_y.max(d.center.y + 7.0);
        max_axis_y = max_axis_y.min(d.center.y - 7.0);
    }
    if let Some(slhc) = &scene.super_lhc {
        max_axis_y = max_axis_y.min(slhc.center.y - 5.0);
    }
    if let (Some(top_pt), Some(bot_pt)) = (
        camera.project_point(Vec3::new(0.0, min_axis_y, 0.0)),
        camera.project_point(Vec3::new(0.0, max_axis_y, 0.0)),
    ) {
        let _ = writeln!(
            svg,
            r##"  <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="#38bdf8" stroke-width="1.4" stroke-opacity="0.22" stroke-dasharray="5 5"/>"##,
            top_pt.x, top_pt.y, bot_pt.x, bot_pt.y
        );
    }

    // 2. Collect 3D depth-sorted primitives.
    let mut items: Vec<SvgDepthItem> = Vec::with_capacity(512);
    let mut order = 0usize;

    // 2a. Grand outer `SuperLhcTorus` (rendered as segmented 3D dual-rim plasma torus).
    if let Some(slhc) = &scene.super_lhc {
        let base_col = if slhc.extracted {
            "#10b981"
        } else if slhc.active {
            "#f59e0b"
        } else {
            "#334155"
        };
        let glow_op = if slhc.extracted || slhc.active {
            0.34
        } else {
            0.12
        };
        let core_op = if slhc.extracted || slhc.active {
            0.92
        } else {
            0.40
        };
        push_3d_circle_segments(
            &mut items,
            &mut order,
            camera,
            slhc.center,
            slhc.radius,
            72,
            base_col,
            3.4,
            core_op,
            Some((9.5, glow_op)),
            None,
        );
        push_3d_circle_segments(
            &mut items,
            &mut order,
            camera,
            slhc.center,
            slhc.radius - 1.8,
            64,
            "#38bdf8",
            1.1,
            if slhc.active { 0.48 } else { 0.18 },
            None,
            Some("4 4"),
        );
        if let Some(lbl_pt) = camera.project_point(Vec3::new(
            slhc.center.x,
            slhc.center.y,
            slhc.center.z + slhc.radius + 3.2,
        )) {
            let tag = if slhc.extracted {
                format!(
                    "★ SUPER-LHC EXTRACTED ({}/{})",
                    slhc.passed_tests, slhc.total_tests
                )
            } else if slhc.active {
                "⚡ SUPER-LHC COLLIDER ACTIVE".to_string()
            } else {
                "○ SUPER-LHC RING".to_string()
            };
            let mut m = String::new();
            let _ = write!(
                m,
                r##"  <g transform="translate({:.1},{:.1})"><rect x="-118" y="-11" width="236" height="22" rx="6" fill="#090f1f" fill-opacity="0.88" stroke="{base_col}" stroke-width="1.2" stroke-opacity="0.75"/><text x="0" y="4" text-anchor="middle" fill="{base_col}" font-family="monospace" font-size="11" font-weight="bold">{}</text></g>"##,
                lbl_pt.x,
                lbl_pt.y,
                xml_escape(&tag)
            );
            items.push(SvgDepthItem {
                depth: lbl_pt.depth - 0.2,
                order: next_order(&mut order),
                markup: m,
            });
        }
    }

    // 2b. `BunchDeck3D` coaxial ring tracks, radial octant spokes, stations, and deck title plates.
    for deck in &scene.decks {
        // Subtle radial octant spiderweb spokes on deck plane.
        for st in &deck.stations {
            let inner = Vec3::new(
                deck.center.x + RING_RADII[0] * 0.72 * st.theta_rad.cos(),
                deck.center.y,
                deck.center.z + RING_RADII[0] * 0.72 * st.theta_rad.sin(),
            );
            if let (Some(p0), Some(p1)) = (
                camera.project_point(inner),
                camera.project_point(st.position),
            ) {
                let mut m = String::new();
                let _ = write!(
                    m,
                    r##"  <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="#1e293b" stroke-width="1.0" stroke-opacity="0.55"/>"##,
                    p0.x, p0.y, p1.x, p1.y
                );
                items.push(SvgDepthItem {
                    depth: 0.5 * (p0.depth + p1.depth) + 0.5,
                    order: next_order(&mut order),
                    markup: m,
                });
            }

            // Octant beacon node (`P1`..`P8`):
            if let Some(sp) = camera.project_point(st.position) {
                let (col, r_px, op) = if st.code == "P1" || st.code == "P5" {
                    ("#10b981", (3.2 * sp.scale * 0.055).clamp(2.4, 5.2), 0.90)
                } else if st.code == "P4" {
                    ("#f59e0b", (3.0 * sp.scale * 0.055).clamp(2.2, 4.8), 0.88)
                } else if st.active {
                    ("#38bdf8", 3.5, 0.95)
                } else {
                    ("#475569", 2.1, 0.65)
                };
                let mut m = String::new();
                let _ = write!(
                    m,
                    r##"  <circle cx="{:.1}" cy="{:.1}" r="{:.2}" fill="{col}" fill-opacity="{op:.2}"/><text x="{:.1}" y="{:.1}" fill="{col}" fill-opacity="0.82" font-family="monospace" font-size="9.5">{}</text>"##,
                    sp.x,
                    sp.y,
                    r_px,
                    sp.x + 5.0,
                    sp.y + 3.0,
                    xml_escape(&st.code)
                );
                items.push(SvgDepthItem {
                    depth: sp.depth,
                    order: next_order(&mut order),
                    markup: m,
                });
            }
        }

        // Four concentric ring tracks (`Linac`, `PS`, `SPS`, `LHC`):
        for rt in &deck.rings {
            let (col, width, core_op, glow) = match (rt.ring, rt.active, rt.completed) {
                (RingKind::Lhc, true, _) => ("#f59e0b", 2.5, 0.95, Some((7.0, 0.28))),
                (RingKind::Lhc, false, true) => ("#10b981", 2.2, 0.82, Some((6.0, 0.22))),
                (RingKind::Sps, true, _) => ("#38bdf8", 2.3, 0.92, Some((6.5, 0.26))),
                (RingKind::Ps, true, _) => ("#38bdf8", 2.1, 0.90, Some((5.5, 0.24))),
                (RingKind::Linac, true, _) => ("#e2e8f0", 2.0, 0.88, Some((5.0, 0.22))),
                (_, false, true) => ("#0ea5e9", 1.5, 0.56, Some((4.0, 0.12))),
                _ => ("#334155", 1.2, 0.42, None),
            };
            let dash = if rt.ring == RingKind::Linac {
                Some("4 3")
            } else {
                None
            };
            push_3d_circle_segments(
                &mut items,
                &mut order,
                camera,
                deck.center,
                rt.radius,
                48,
                col,
                width,
                core_op,
                glow,
                dash,
            );
        }

        // Deck center core & floating crate nameplate:
        if let Some(cp) = camera.project_point(deck.center) {
            let deck_col = if deck.completed { "#10b981" } else { "#38bdf8" };
            let title = if deck.package_name == "primary" {
                format!("WF{} · PRIMARY BUNCH", deck.wavefront_idx)
            } else if let Some(sc) = deck.bm25_score.filter(|s| *s > 0.0) {
                format!(
                    "WF{} · {} [{}] · bm25:{sc:.1}",
                    deck.wavefront_idx, deck.package_name, deck.target_kind
                )
            } else {
                format!(
                    "WF{} · {} [{}]",
                    deck.wavefront_idx, deck.package_name, deck.target_kind
                )
            };
            let pill_w = ((title.chars().count() as f32) * 6.5 + 22.0).max(126.0);
            let half_w = 0.5 * pill_w;
            let mut m = String::new();
            let _ = write!(
                m,
                r##"  <circle cx="{:.1}" cy="{:.1}" r="3.5" fill="{deck_col}" fill-opacity="0.90"/><circle cx="{:.1}" cy="{:.1}" r="8.0" fill="none" stroke="{deck_col}" stroke-width="1.0" stroke-opacity="0.35"/><g transform="translate({:.1},{:.1})"><rect x="-{half_w:.1}" y="-28" width="{pill_w:.1}" height="18" rx="5" fill="#070d1d" fill-opacity="0.88" stroke="{deck_col}" stroke-width="1.0" stroke-opacity="0.68"/><text x="0" y="-15" text-anchor="middle" fill="#e2e8f0" font-family="monospace" font-size="10.5" font-weight="bold">{}</text></g>"##,
                cp.x,
                cp.y,
                cp.x,
                cp.y,
                cp.x,
                cp.y,
                xml_escape(&title)
            );
            items.push(SvgDepthItem {
                depth: cp.depth - 0.15,
                order: next_order(&mut order),
                markup: m,
            });
        }
    }

    // 2c. Cubic 3D Bezier `TransferConduit3D` (`TT10` splines & travelling plasma pulse orbs).
    for cond in &scene.conduits {
        let [p0, c1, c2, p3] = cond.control_points;
        let col = if cond.is_backtrack {
            "#f43f5e"
        } else if cond.to_super_lhc {
            if cond.completed { "#10b981" } else { "#f59e0b" }
        } else if cond.completed {
            "#38bdf8"
        } else {
            "#6366f1"
        };
        let segs = 24usize;
        let mut prev_world = p0;
        for s in 1..=segs {
            let t = (s as f32) / (segs as f32);
            let cur_world = Vec3::cubic_bezier(p0, c1, c2, p3, t);
            if let (Some(a), Some(b)) = (
                camera.project_point(prev_world),
                camera.project_point(cur_world),
            ) {
                let op = if cond.active || cond.completed {
                    0.78
                } else {
                    0.28
                };
                let mut m = String::new();
                if cond.active || cond.completed {
                    let _ = write!(
                        m,
                        r#"  <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{col}" stroke-width="5.2" stroke-opacity="0.16" stroke-linecap="round"/>"#,
                        a.x, a.y, b.x, b.y
                    );
                }
                let _ = write!(
                    m,
                    r#"  <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{col}" stroke-width="1.9" stroke-opacity="{op:.2}" stroke-linecap="round"/>"#,
                    a.x, a.y, b.x, b.y
                );
                items.push(SvgDepthItem {
                    depth: 0.5 * (a.depth + b.depth),
                    order: next_order(&mut order),
                    markup: m,
                });
            }
            prev_world = cur_world;
        }

        if (cond.active || cond.completed)
            && let Some(pp) = camera.project_point(cond.pulse_position)
        {
            let r = (1.15 * pp.scale * 0.08).clamp(2.8, 6.2);
            let mut m = String::new();
            let _ = write!(
                m,
                r##"  <circle cx="{:.1}" cy="{:.1}" r="{:.2}" fill="{col}" fill-opacity="0.28"/><circle cx="{:.1}" cy="{:.1}" r="{:.2}" fill="#ffffff" stroke="{col}" stroke-width="1.6"/>"##,
                pp.x,
                pp.y,
                r * 2.2,
                pp.x,
                pp.y,
                r
            );
            items.push(SvgDepthItem {
                depth: pp.depth - 0.1,
                order: next_order(&mut order),
                markup: m,
            });
        }
    }

    // 2d. `P1`/`P5` `CollisionShockwave3D` Cherenkov burst rings.
    for sw in &scene.shockwaves {
        push_3d_circle_segments(
            &mut items,
            &mut order,
            camera,
            sw.center,
            sw.outer_radius,
            28,
            &sw.color_hex,
            2.2,
            0.75 * sw.intensity,
            Some((6.5, 0.22 * sw.intensity)),
            None,
        );
        if let Some(cp) = camera.project_point(sw.center) {
            let core_col = if sw.clean_annihilation {
                "#fbbf24"
            } else {
                "#ef4444"
            };
            let mut m = String::new();
            let _ = write!(
                m,
                r##"  <circle cx="{:.1}" cy="{:.1}" r="11.0" fill="{}" fill-opacity="0.20"/><circle cx="{:.1}" cy="{:.1}" r="4.6" fill="#ffffff" stroke="{core_col}" stroke-width="2.0"/>"##,
                cp.x, cp.y, sw.color_hex, cp.x, cp.y
            );
            // 6 starburst Cherenkov rays:
            for k in 0..6 {
                let ang = (k as f32) * PI / 3.0 + 0.26;
                let r1 = 6.0f32;
                let r2 = if sw.clean_annihilation { 15.5 } else { 19.0 };
                let _ = write!(
                    m,
                    r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{core_col}" stroke-width="1.4" stroke-opacity="0.78" stroke-linecap="round"/>"#,
                    cp.x + r1 * ang.cos(),
                    cp.y + r1 * ang.sin(),
                    cp.x + r2 * ang.cos(),
                    cp.y + r2 * ang.sin()
                );
            }
            items.push(SvgDepthItem {
                depth: cp.depth - 0.25,
                order: next_order(&mut order),
                markup: m,
            });
        }
    }

    // 2e. `ParticleBody3D` Stage-2 provenance tethers, wake trails, Coulomb flares, glowing cores & callouts.
    for body in &scene.particles {
        // Stage-2 provenance tether arc (`parent_anchor -> child`):
        if let Some(parent_pos) = body.parent_anchor_pos
            && let (Some(pa), Some(ch)) = (
                camera.project_point(parent_pos),
                camera.project_point(body.position),
            )
        {
            let mid_x = 0.5 * (pa.x + ch.x);
            let mid_y = 0.5 * (pa.y + ch.y) - 12.0;
            let mut m = String::new();
            let _ = write!(
                m,
                r#"  <path d="M {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1}" fill="none" stroke="{}" stroke-width="1.5" stroke-opacity="0.62" stroke-dasharray="3 3"/>"#,
                pa.x, pa.y, mid_x, mid_y, ch.x, ch.y, body.color_hex
            );
            items.push(SvgDepthItem {
                depth: 0.5 * (pa.depth + ch.depth) + 0.05,
                order: next_order(&mut order),
                markup: m,
            });
        }

        // Curved orbital wake trail:
        if !body.trail.is_empty() {
            let mut prev = body.position;
            for (ti, &tp) in body.trail.iter().enumerate() {
                if let (Some(a), Some(b)) = (camera.project_point(prev), camera.project_point(tp)) {
                    let frac = 1.0 - (ti as f32) / ((body.trail.len() + 1) as f32);
                    let pol_col = match body.polarity {
                        Polarity::Matter => &body.color_hex,
                        Polarity::Antimatter => "#f472b6",
                        Polarity::Neutral => "#e2e8f0",
                    };
                    let mut m = String::new();
                    let _ = write!(
                        m,
                        r#"  <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{pol_col}" stroke-width="{:.2}" stroke-opacity="{:.2}" stroke-linecap="round"/>"#,
                        a.x,
                        a.y,
                        b.x,
                        b.y,
                        (3.2 * frac).max(0.9),
                        0.58 * frac * body.opacity
                    );
                    items.push(SvgDepthItem {
                        depth: 0.5 * (a.depth + b.depth) + 0.08,
                        order: next_order(&mut order),
                        markup: m,
                    });
                }
                prev = tp;
            }
        }

        // Particle core + polarity halo + Coulomb flare + concise badge:
        if let Some(pp) = camera.project_point(body.position) {
            let r_px = (body.body_radius * pp.scale * 0.095).clamp(4.2, 11.5);
            let pol_ring_col = match body.polarity {
                Polarity::Matter => "#38bdf8",
                Polarity::Antimatter => "#f472b6",
                Polarity::Neutral => "#cbd5e1",
            };
            let pol_glyph = match body.polarity {
                Polarity::Matter => "↻",
                Polarity::Antimatter => "↺",
                Polarity::Neutral => "○",
            };
            let mut m = String::new();

            if let Some(cf) = &body.coulomb_flare {
                let cf_r = r_px * cf.outer_radius;
                let _ = write!(
                    m,
                    r##"  <circle cx="{:.1}" cy="{:.1}" r="{:.2}" fill="none" stroke="#fbbf24" stroke-width="2.0" stroke-opacity="{:.2}" stroke-dasharray="4 2"/>"##,
                    pp.x, pp.y, cf_r, cf.intensity
                );
            }

            // Outer bloom + polarity ring + elemental core + white specular highlight:
            let _ = write!(
                m,
                r##"  <g opacity="{:.2}"><circle cx="{:.1}" cy="{:.1}" r="{:.2}" fill="{}" fill-opacity="0.24" filter="url(#neon-bloom)"/><circle cx="{:.1}" cy="{:.1}" r="{:.2}" fill="none" stroke="{pol_ring_col}" stroke-width="1.4" stroke-opacity="0.88"/><circle cx="{:.1}" cy="{:.1}" r="{:.2}" fill="{}"/><circle cx="{:.1}" cy="{:.1}" r="{:.2}" fill="#ffffff" fill-opacity="0.82"/></g>"##,
                body.opacity,
                pp.x,
                pp.y,
                r_px * 2.3,
                body.color_hex,
                pp.x,
                pp.y,
                r_px * 1.42,
                pp.x,
                pp.y,
                r_px,
                body.color_hex,
                pp.x - r_px * 0.28,
                pp.y - r_px * 0.28,
                (r_px * 0.34).max(1.2)
            );

            // Compact module label tag for non-apoptosed particles:
            if !body.apoptosed {
                let short_mod = truncate_str(&body.module_name, 14);
                let coulomb_bolt = if body.coulomb_flare.is_some() {
                    "⚡"
                } else {
                    ""
                };
                let label = format!(
                    "{pol_glyph} {}{coulomb_bolt} {} {:.2}",
                    body.element_symbol, short_mod, body.composite
                );
                let y_shift = if body.polarity == Polarity::Antimatter {
                    r_px + 13.5
                } else {
                    -(r_px + 7.5)
                };
                let _ = write!(
                    m,
                    r##"<text x="{:.1}" y="{:.1}" text-anchor="middle" fill="#e2e8f0" fill-opacity="{:.2}" font-family="monospace" font-size="9.5">{}</text>"##,
                    pp.x,
                    pp.y + y_shift,
                    (body.opacity + 0.15).min(0.96),
                    xml_escape(&label)
                );
            }

            items.push(SvgDepthItem {
                depth: pp.depth - 0.12,
                order: next_order(&mut order),
                markup: m,
            });
        }
    }

    // Painter's sort: largest depth (furthest from eye) first; tie-break deterministically by `order`.
    items.sort_by(|a, b| {
        b.depth
            .total_cmp(&a.depth)
            .then_with(|| a.order.cmp(&b.order))
    });
    for item in items {
        let _ = writeln!(svg, "{}", item.markup);
    }

    // 3. Top & Bottom Sci-Fi Glass Telemetry HUD Overlays.
    render_hud_chrome_svg(&mut svg, scene, w, h);

    let _ = writeln!(svg, "</svg>");
    svg
}

#[allow(clippy::too_many_arguments)]
fn push_3d_circle_segments(
    items: &mut Vec<SvgDepthItem>,
    order: &mut usize,
    camera: &CameraPose,
    center: Vec3,
    radius: f32,
    segments: usize,
    color: &str,
    stroke_width: f32,
    stroke_opacity: f32,
    glow: Option<(f32, f32)>,
    dash: Option<&str>,
) {
    let segs = segments.max(12);
    let mut prev = Vec3::new(center.x + radius, center.y, center.z);
    let dash_attr = dash
        .map(|d| format!(r#" stroke-dasharray="{d}""#))
        .unwrap_or_default();

    for i in 1..=segs {
        let th = (i as f32) * TAU / (segs as f32);
        let cur = Vec3::new(
            center.x + radius * th.cos(),
            center.y,
            center.z + radius * th.sin(),
        );
        if let (Some(a), Some(b)) = (camera.project_point(prev), camera.project_point(cur)) {
            let mut m = String::new();
            if let Some((gw, gop)) = glow {
                let _ = write!(
                    m,
                    r#"  <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{color}" stroke-width="{gw:.1}" stroke-opacity="{gop:.2}" stroke-linecap="round"/>"#,
                    a.x, a.y, b.x, b.y
                );
            }
            let _ = write!(
                m,
                r#"  <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{color}" stroke-width="{stroke_width:.2}" stroke-opacity="{stroke_opacity:.2}" stroke-linecap="round"{dash_attr}/>"#,
                a.x, a.y, b.x, b.y
            );
            items.push(SvgDepthItem {
                depth: 0.5 * (a.depth + b.depth),
                order: next_order(order),
                markup: m,
            });
        }
        prev = cur;
    }
}

fn render_hud_chrome_svg(svg: &mut String, scene: &SceneSnapshot, w: u32, h: u32) {
    let phase_col = match scene.phase {
        HudRunPhase::Extracted => "#10b981",
        HudRunPhase::Circulating => "#38bdf8",
        HudRunPhase::BeamDumped => "#ef4444",
        HudRunPhase::Waiting => "#94a3b8",
    };
    let short_run = scene
        .run_id
        .map(|id| id.to_string()[..8].to_string())
        .unwrap_or_else(|| "pending".to_string());
    let rxn = scene.reaction.as_deref().unwrap_or("triple_alpha");
    let clean_task = truncate_str(&scene.task.replace(['\n', '\r'], " "), 74);

    // Top bar:
    let _ = writeln!(
        svg,
        r##"  <rect x="16" y="14" width="{}" height="52" rx="10" fill="url(#hud-glass)" stroke="#1e293b" stroke-width="1.2"/>
  <text x="34" y="36" fill="#f8fafc" font-family="monospace" font-size="14" font-weight="bold">⚛ HADRON-RS 3D SYNCHROTRON OBSERVATORY</text>
  <rect x="372" y="22" width="112" height="20" rx="5" fill="{phase_col}" fill-opacity="0.18" stroke="{phase_col}" stroke-width="1.1"/>
  <text x="428" y="36" text-anchor="middle" fill="{phase_col}" font-family="monospace" font-size="11" font-weight="bold">{}</text>
  <text x="502" y="36" fill="#94a3b8" font-family="monospace" font-size="11.5">run:<tspan fill="#e2e8f0">{}</tspan> · rxn:<tspan fill="#f59e0b">{}</tspan> · ring:<tspan fill="#38bdf8">{}</tspan> · seq:<tspan fill="#e2e8f0">#{}</tspan> · orbits:<tspan fill="#e2e8f0">{}</tspan> · tokens:<tspan fill="#e2e8f0">{}</tspan> · E_comp:<tspan fill="{phase_col}" font-weight="bold">{:.3}</tspan></text>
  <text x="34" y="55" fill="#94a3b8" font-family="monospace" font-size="11">Task: <tspan fill="#cbd5e1">{}</tspan></text>"##,
        w.saturating_sub(32),
        scene.phase.label(),
        xml_escape(&short_run),
        xml_escape(rxn),
        scene.current_ring.as_str().to_ascii_uppercase(),
        scene.last_seq,
        scene.total_orbits,
        scene.total_tokens,
        scene.mean_active_composite,
        xml_escape(&clean_task)
    );

    // Bottom bar:
    let fy = h.saturating_sub(50);
    let collision_text = if let Some(sw) = scene.shockwaves.first() {
        if sw.clean_annihilation {
            format!("Collisions: CLEAN ({}/{})", sw.passed_tests, sw.total_tests)
        } else {
            format!(
                "Collisions: FAILED ({}/{})",
                sw.passed_tests, sw.total_tests
            )
        }
    } else {
        "Collisions: STANDBY".to_string()
    };
    let planner_tag = scene
        .wavefront_planner_source
        .as_deref()
        .map(|s| format!(" · wf:{s}"))
        .unwrap_or_default();

    let _ = writeln!(
        svg,
        r##"  <rect x="16" y="{fy}" width="{}" height="36" rx="9" fill="url(#hud-glass)" stroke="#1e293b" stroke-width="1.2"/>
  <text x="34" y="{}" fill="#94a3b8" font-family="monospace" font-size="11"><tspan fill="#e2e8f0">H</tspan>(Z=1) <tspan fill="#38bdf8">He</tspan>(Z=2) <tspan fill="#f59e0b">C</tspan>(Z=6) <tspan fill="#f97316">Ne</tspan>(Z=10) <tspan fill="#a855f7">Ar</tspan>(Z=18) │ <tspan fill="#38bdf8">↻ Matter</tspan> · <tspan fill="#f472b6">↺ Antimatter</tspan> · <tspan fill="#fbbf24">⚡ Coulomb:{}</tspan> │ Decks:{} · Active:{} (Fiss:{}){} │ S3:{}/{} (EMA {:.2}) │ <tspan fill="{phase_col}">{}</tspan></text>"##,
        w.saturating_sub(32),
        fy + 22,
        scene.coulomb_ignitions,
        scene.decks.len(),
        scene.active_particle_count,
        scene.fissioned_parent_count,
        xml_escape(&planner_tag),
        scene.s3_permits,
        scene.s3_max_permits,
        scene.s3_ema_failure,
        xml_escape(&collision_text)
    );
}

fn next_order(order: &mut usize) -> usize {
    let cur = *order;
    *order += 1;
    cur
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flight::FlightRecordEnvelope;
    use crate::model::{EnergyVector, HadronEvent, MorphogenState};
    use crate::wavefront::CrateTargetKind;
    use chrono::Utc;
    use std::path::PathBuf;

    #[test]
    fn multi_deck_kinematics_counter_rotation_fission_coulomb_and_deterministic_svg_projection() {
        let run_id = Uuid::from_u128(0x9d90_97a4_fbbb_44d9_b4fe_07b4_ac5b_1700);
        let b_core = Uuid::from_u128(1);
        let b_cli = Uuid::from_u128(2);
        let b_mcp = Uuid::from_u128(3);

        let p_parent = Uuid::from_u128(10);
        let p_child_a = Uuid::from_u128(11);
        let p_child_b = Uuid::from_u128(12);
        let p_ant = Uuid::from_u128(13);
        let p_cli = Uuid::from_u128(20);
        let p_mcp = Uuid::from_u128(30);
        let ts = Utc::now();

        let events = vec![
            HadronEvent::RunStarted {
                run_id,
                task: "Build 3D Observatory & multi-crate <leaderboard>".into(),
                target_ring: RingKind::Lhc,
                workspace_path: None,
                reaction: Some("oxygen".into()),
            },
            HadronEvent::SuperBunchPlanned {
                run_id,
                wavefronts: vec![
                    vec!["hadron-core".into()],
                    vec!["hadron-cli".into(), "hadron-mcp".into()],
                ],
                edges: vec![
                    ("hadron-core".into(), "hadron-cli".into()),
                    ("hadron-core".into(), "hadron-mcp".into()),
                ],
                package_scores: BTreeMap::from([
                    ("hadron-core".into(), 7.5),
                    ("hadron-cli".into(), 12.2),
                    ("hadron-mcp".into(), 11.9),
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
                bunch_id: b_cli,
                package_name: "hadron-cli".into(),
                target_kind: CrateTargetKind::BinOnly {
                    bin_names: vec!["hadron".into()],
                },
                wavefront_idx: 1,
                total_wavefronts: 2,
            },
            HadronEvent::BunchWavefrontAssigned {
                run_id,
                bunch_id: b_mcp,
                package_name: "hadron-mcp".into(),
                target_kind: CrateTargetKind::BinOnly {
                    bin_names: vec!["hadron-mcp".into()],
                },
                wavefront_idx: 1,
                total_wavefronts: 2,
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id: b_core,
                particle_id: p_parent,
                module_name: "telemetry".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("crates/hadron-core/src/telemetry.rs")],
                initial_energy: Some(EnergyVector {
                    kinetic: 1.0,
                    focus: 0.95,
                    luminosity: 0.8,
                    coherence: 0.9,
                }),
                initial_morphogens: Some(MorphogenState::default()),
                initial_loc: Some((180, 180)),
            },
            HadronEvent::ParticleFission {
                run_id,
                parent_id: p_parent,
                children: vec![p_child_a, p_child_b],
                mass: 0.91,
                unlocked_subtree: None,
                max_file_loc: 180,
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id: b_core,
                particle_id: p_child_a,
                module_name: "telemetry::ring".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Sps,
                owned_paths: vec![PathBuf::from("crates/hadron-core/src/telemetry/ring.rs")],
                initial_energy: Some(EnergyVector {
                    kinetic: 1.0,
                    focus: 1.0,
                    luminosity: 0.9,
                    coherence: 0.95,
                }),
                initial_morphogens: Some(MorphogenState::default()),
                initial_loc: Some((90, 90)),
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id: b_core,
                particle_id: p_child_b,
                module_name: "telemetry::metrics".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Sps,
                owned_paths: vec![PathBuf::from("crates/hadron-core/src/telemetry/metrics.rs")],
                initial_energy: Some(EnergyVector {
                    kinetic: 1.0,
                    focus: 1.0,
                    luminosity: 0.9,
                    coherence: 0.95,
                }),
                initial_morphogens: Some(MorphogenState::default()),
                initial_loc: Some((85, 85)),
            },
            HadronEvent::CoulombBarrierIgnited {
                run_id,
                bunch_id: b_core,
                particle_id: p_child_a,
                module_name: "telemetry::ring".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Sps,
                orbit: 2,
                from_tier: ElementTier::Helium,
                to_tier: ElementTier::Carbon,
                model_id: "gemini-4-carbon".into(),
                trigger: "s2_limit_cycle".into(),
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id: b_core,
                particle_id: p_ant,
                module_name: "telemetry".into(),
                polarity: Polarity::Antimatter,
                ring: RingKind::Sps,
                owned_paths: vec![PathBuf::from(
                    "crates/hadron-core/tests/telemetry_adversarial.rs",
                )],
                initial_energy: Some(EnergyVector {
                    kinetic: 1.0,
                    focus: 1.0,
                    luminosity: 1.0,
                    coherence: 0.95,
                }),
                initial_morphogens: Some(MorphogenState::default()),
                initial_loc: Some((210, 210)),
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id: b_cli,
                particle_id: p_cli,
                module_name: "leaderboard_cmd".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("crates/hadron-cli/src/leaderboard_cmd.rs")],
                initial_energy: None,
                initial_morphogens: None,
                initial_loc: None,
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id: b_mcp,
                particle_id: p_mcp,
                module_name: "leaderboard_tool".into(),
                polarity: Polarity::Antimatter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from(
                    "crates/hadron-mcp/tests/leaderboard_tool_adversarial.rs",
                )],
                initial_energy: None,
                initial_morphogens: None,
                initial_loc: None,
            },
            HadronEvent::DetectorCompleted {
                run_id,
                bunch_id: Some(b_core),
                ring: RingKind::Sps,
                passed: true,
                passed_tests: 24,
                total_tests: 24,
                failed_tests: 0,
                timed_out: false,
                top_failure: None,
            },
        ];

        let mut hud = HudState::new();
        for (i, ev) in events.into_iter().enumerate() {
            hud.apply_envelope(&FlightRecordEnvelope {
                seq: (i + 1) as u64,
                timestamp: ts,
                run_id,
                event: ev,
            });
        }

        let snap_t0 = project_hud_scene(&hud, 1_000);
        let snap_t1 = project_hud_scene(&hud, 1_500);

        // 1. Stepped coaxial multi-deck coordinates:
        assert_eq!(snap_t0.decks.len(), 3);
        assert_eq!(snap_t0.decks[0].center, Vec3::new(0.0, 0.0, 0.0));
        assert!(snap_t0.decks[1].center.y < snap_t0.decks[0].center.y);
        assert_eq!(snap_t0.decks[1].center.y, snap_t0.decks[2].center.y);
        assert!(snap_t0.decks[1].center.x < 0.0 && snap_t0.decks[2].center.x > 0.0);
        assert!(snap_t0.super_lhc.is_some());
        assert!(snap_t0.super_lhc.as_ref().unwrap().center.y < snap_t0.decks[1].center.y);

        // 2. Counter-rotating angular velocities (`Matter` ω < 0, `Antimatter` ω > 0):
        let child_a = snap_t0
            .particles
            .iter()
            .find(|p| p.id == p_child_a)
            .unwrap();
        let ant = snap_t0.particles.iter().find(|p| p.id == p_ant).unwrap();
        let parent = snap_t0.particles.iter().find(|p| p.id == p_parent).unwrap();
        assert!(child_a.omega_rad_per_sec < 0.0);
        assert!(ant.omega_rad_per_sec > 0.0);
        assert_ne!(
            child_a.theta_rad,
            snap_t1
                .particles
                .iter()
                .find(|p| p.id == p_child_a)
                .unwrap()
                .theta_rad
        );

        // 3. Stage-2 fission anchor & epicycle provenance tether + D18 Carbon Coulomb flare:
        assert!(parent.is_fissioned_anchor);
        assert_eq!(child_a.parent_id, Some(p_parent));
        assert!(child_a.parent_anchor_pos.is_some());
        assert!(child_a.epicycle_lane_offset.abs() > 0.5);
        assert_eq!(child_a.element_symbol, "C");
        assert_eq!(child_a.color_hex, "#f59e0b");
        assert!(child_a.coulomb_flare.is_some());

        // 4. `TT10` + `Super-LHC` Bezier conduits and `P1`/`P5` shockwaves:
        assert_eq!(snap_t0.conduits.len(), 5); // 2 TT10 + 3 Super-LHC feeders
        assert_eq!(snap_t0.shockwaves.len(), 2);
        assert!(snap_t0.shockwaves.iter().all(|s| s.clean_annihilation));

        // 5. Byte-for-byte deterministic camera matrix & SVG export (with XML escaping):
        let cam = CameraPose::auto_frame(&snap_t0);
        let vp = cam.view_projection_matrix();
        assert!(vp.iter().all(|v| v.is_finite()));

        let svg_a = render_scene_svg(&snap_t0, &cam);
        let svg_b = render_scene_svg(&snap_t0, &cam);
        assert_eq!(svg_a, svg_b);
        assert!(svg_a.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg_a.trim_end().ends_with("</svg>"));
        assert!(svg_a.contains("HADRON-RS 3D SYNCHROTRON OBSERVATORY"));
        assert!(svg_a.contains("&lt;leaderboard&gt;"));
        assert!(svg_a.contains("SUPER-LHC"));
    }

    #[test]
    fn replays_live_recorded_flight_logs_into_finite_3d_scenes_and_valid_svg() {
        use crate::flight::FlightTailReader;
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let runs_dir = repo_root.join(".hadron/runs");
        if !runs_dir.is_dir() {
            return;
        }
        let mut checked = 0usize;
        if let Ok(entries) = std::fs::read_dir(&runs_dir) {
            for entry in entries.flatten() {
                let events_path = entry.path().join("events.jsonl");
                if !events_path.is_file() {
                    continue;
                }
                let mut reader = FlightTailReader::new(events_path);
                let Ok(envelopes) = reader.poll_next_batch() else {
                    continue;
                };
                if envelopes.is_empty() {
                    continue;
                }
                let mut hud = HudState::new();
                for env in &envelopes {
                    hud.apply_envelope(env);
                }
                let snap = project_hud_scene(&hud, 4_200);
                for p in &snap.particles {
                    assert!(
                        p.position.x.is_finite()
                            && p.position.y.is_finite()
                            && p.position.z.is_finite()
                    );
                }
                let cam = CameraPose::auto_frame(&snap);
                let svg = render_scene_svg(&snap, &cam);
                assert!(svg.starts_with("<svg ") && svg.trim_end().ends_with("</svg>"));
                checked += 1;
            }
        }
        if checked > 0 {
            assert!(checked >= 1);
        }
    }
}
