use crate::config::MorphogenConfig;
use crate::model::{MorphogenState, Particle};
use petgraph::Direction;
use petgraph::graph::{DiGraph, NodeIndex};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default)]
pub struct OrbitMorphogenImpulse {
    pub pub_api_changed: bool,
    pub had_trauma: bool,
    pub healed: bool,
    pub loc: usize,
    pub branch_nodes: usize,
    pub orbit_tokens: u32,
    pub delta_energy: f32,
}

#[derive(Debug, Clone, Default)]
pub struct MorphogenTickReport {
    /// Particles whose `mass >= mitosis_mass_threshold` (`0.85`), triggering Particle Fission.
    pub mitosis_candidates: Vec<Uuid>,
}

/// Executes one discrete stigmergic reaction-diffusion tick over the Bunch dependency DAG `G = (V, E)`.
pub fn tick_morphogens(
    particles: &mut [Particle],
    dependency_edges: &[(Uuid, Uuid)],
    impulses: &HashMap<Uuid, OrbitMorphogenImpulse>,
    cfg: &MorphogenConfig,
) -> MorphogenTickReport {
    if particles.is_empty() {
        return MorphogenTickReport::default();
    }

    let mut graph: DiGraph<Uuid, ()> = DiGraph::new();
    let mut node_map: HashMap<Uuid, NodeIndex> = HashMap::with_capacity(particles.len());
    let mut prev_state: HashMap<Uuid, MorphogenState> = HashMap::with_capacity(particles.len());

    for p in particles.iter() {
        let idx = graph.add_node(p.id);
        node_map.insert(p.id, idx);
        prev_state.insert(p.id, p.morphogens);
    }

    for &(upstream, downstream) in dependency_edges {
        if let (Some(&u_idx), Some(&d_idx)) = (node_map.get(&upstream), node_map.get(&downstream)) {
            graph.update_edge(u_idx, d_idx, ());
        }
    }

    let mut report = MorphogenTickReport::default();

    for p in particles.iter_mut() {
        let cur = prev_state[&p.id];
        let node_idx = node_map[&p.id];
        let imp = impulses.get(&p.id).copied().unwrap_or_default();

        // 1. Churn: upstream signature instability diffuses 1-hop downstream (Incoming edges v -> u).
        let upstream_churn_diff: f32 = graph
            .neighbors_directed(node_idx, Direction::Incoming)
            .map(|v_idx| prev_state[&graph[v_idx]].churn - cur.churn)
            .sum();
        let churn_src = if imp.pub_api_changed {
            cfg.churn_impulse
        } else {
            0.0
        };
        let next_churn = ((1.0 - cfg.churn_decay) * cur.churn
            + cfg.churn_diffusion * upstream_churn_diff
            + churn_src)
            .clamp(0.0, 1.0);

        // 2. Inflammation: error/rejection heat diffusing across undirected neighbors.
        let mut neighbor_ids: Vec<Uuid> = graph
            .neighbors_undirected(node_idx)
            .map(|n_idx| graph[n_idx])
            .collect();
        neighbor_ids.sort();
        neighbor_ids.dedup();
        let inflam_diff: f32 = neighbor_ids
            .iter()
            .filter(|&&nid| nid != p.id)
            .map(|nid| prev_state[nid].inflammation - cur.inflammation)
            .sum();
        let inflam_src = if imp.healed {
            -cfg.inflammation_heal_relief
        } else if imp.had_trauma {
            cfg.inflammation_error_impulse
        } else {
            0.0
        };
        let next_inflam = ((1.0 - cfg.inflammation_decay) * cur.inflammation
            + cfg.inflammation_diffusion * inflam_diff
            + inflam_src)
            .clamp(0.0, 1.0);

        // 3. Mass: local AST complexity & LOC pressure (triggers Mitosis when >= 0.85).
        let next_mass = if imp.loc > 0 || imp.branch_nodes > 0 {
            ((imp.loc as f32 / 600.0) * 0.5 + (imp.branch_nodes as f32 / 80.0) * 0.5)
                .clamp(0.0, 1.0)
        } else {
            cur.mass
        };
        if next_mass >= cfg.mitosis_mass_threshold {
            report.mitosis_candidates.push(p.id);
        }

        // 4. ATP Pressure: token spend relative to dE gain diffusing across bunch peers.
        let peer_count = prev_state.len().saturating_sub(1);
        let atp_diff: f32 = if peer_count > 0 {
            prev_state
                .iter()
                .filter(|&(&id, _)| id != p.id)
                .map(|(_, st)| st.atp_pressure - cur.atp_pressure)
                .sum::<f32>()
                / (peer_count as f32)
        } else {
            0.0
        };
        let atp_src = (imp.orbit_tokens as f32 / 8000.0) - (2.0 * imp.delta_energy.max(0.0));
        let next_atp =
            ((1.0 - cfg.atp_decay) * cur.atp_pressure + cfg.atp_diffusion * atp_diff + atp_src)
                .clamp(0.0, 1.0);

        p.morphogens = MorphogenState {
            churn: next_churn,
            inflammation: next_inflam,
            mass: next_mass,
            atp_pressure: next_atp,
        };
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Polarity, RingKind};

    #[test]
    fn upstream_churn_diffuses_downstream_and_high_mass_triggers_mitosis() {
        let bunch = Uuid::new_v4();
        let run = Uuid::new_v4();
        let p_up = Particle::new(bunch, run, Polarity::Matter, "core", vec![], RingKind::Ps);
        let p_down = Particle::new(bunch, run, Polarity::Matter, "api", vec![], RingKind::Ps);
        let up_id = p_up.id;
        let down_id = p_down.id;

        let mut particles = vec![p_up, p_down];
        let edges = vec![(up_id, down_id)];
        let cfg = MorphogenConfig::default();

        // Tick 1: upstream changes public API and grows huge (LOC=700, branches=90 -> mass >= 0.85)
        let mut imp1 = HashMap::new();
        imp1.insert(
            up_id,
            OrbitMorphogenImpulse {
                pub_api_changed: true,
                loc: 700,
                branch_nodes: 90,
                ..Default::default()
            },
        );
        let rep1 = tick_morphogens(&mut particles, &edges, &imp1, &cfg);
        assert!(rep1.mitosis_candidates.contains(&up_id));
        assert!(particles[0].morphogens.churn >= 0.59);
        assert_eq!(particles[1].morphogens.churn, 0.0);

        // Tick 2: churn diffuses 1-hop downstream into `p_down`!
        let rep2 = tick_morphogens(&mut particles, &edges, &HashMap::new(), &cfg);
        assert!(
            particles[1].morphogens.churn > 0.10,
            "expected downstream churn > 0.10, got {}",
            particles[1].morphogens.churn
        );
        assert!(rep2.mitosis_candidates.contains(&up_id));
    }
}
