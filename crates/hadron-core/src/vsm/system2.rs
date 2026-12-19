use crate::model::{Particle, ParticleStatus, RingKind};
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CycleCheckOutcome {
    Clean,
    OscillationDetected { repeated_hash: u64 },
}

/// VSM System 2: Checks whether `new_hash` already appeared inside the bounded AST-hash ring buffer,
/// then records `new_hash` (capacity `window`).
pub fn record_ast_hash_and_check_cycle(
    particle: &mut Particle,
    new_hash: u64,
    window: usize,
) -> CycleCheckOutcome {
    if new_hash == 0 {
        return CycleCheckOutcome::Clean;
    }
    let repeated = particle.recent_ast_hashes.contains(&new_hash);
    if particle.recent_ast_hashes.len() >= window.max(2) {
        particle.recent_ast_hashes.pop_front();
    }
    particle.recent_ast_hashes.push_back(new_hash);

    if repeated {
        CycleCheckOutcome::OscillationDetected {
            repeated_hash: new_hash,
        }
    } else {
        CycleCheckOutcome::Clean
    }
}

#[derive(Debug, Clone)]
struct OrderedParticle {
    energy: f32,
    id: Uuid,
}

impl PartialEq for OrderedParticle {
    fn eq(&self, other: &Self) -> bool {
        self.energy.to_bits() == other.energy.to_bits() && self.id == other.id
    }
}

impl Eq for OrderedParticle {}

impl PartialOrd for OrderedParticle {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OrderedParticle {
    fn cmp(&self, other: &Self) -> Ordering {
        self.energy
            .total_cmp(&other.energy)
            .then_with(|| self.id.cmp(&other.id))
    }
}

#[derive(Debug, Clone)]
pub struct BunchSchedule {
    /// Particle IDs ordered lowest-composite-energy first (`BinaryHeap<Reverse<...>>`).
    pub ordered_ready: Vec<Uuid>,
    /// Particles temporarily held at a synchrotron phase-lock barrier (`max(E) - min(E) > limit`).
    pub phase_locked: Vec<Uuid>,
    pub spread: f32,
}

/// Synchrotron Bunch Scheduler: prioritizes lagging (lowest-energy) particles via a min-heap
/// and phase-locks leading particles when bunch energy spread exceeds `phase_lock_spread_limit`.
pub fn schedule_bunch_particles(
    particles: &mut [Particle],
    ring: RingKind,
    phase_lock_spread_limit: f32,
) -> BunchSchedule {
    let active_indices: Vec<usize> = particles
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            matches!(
                p.status,
                ParticleStatus::Circulating { .. }
                    | ParticleStatus::Quarantined { .. }
                    | ParticleStatus::PhaseLocked { .. }
            )
        })
        .map(|(i, _)| i)
        .collect();

    if active_indices.is_empty() {
        return BunchSchedule {
            ordered_ready: Vec::new(),
            phase_locked: Vec::new(),
            spread: 0.0,
        };
    }

    let energies: Vec<f32> = active_indices
        .iter()
        .map(|&i| particles[i].energy.composite(ring))
        .collect();
    let min_e = energies.iter().copied().fold(f32::INFINITY, f32::min);
    let max_e = energies.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mean_e = energies.iter().sum::<f32>() / (energies.len() as f32);
    let spread = (max_e - min_e).max(0.0);

    let mut heap: BinaryHeap<Reverse<OrderedParticle>> = BinaryHeap::new();
    let mut phase_locked = Vec::new();

    for &idx in &active_indices {
        let p = &mut particles[idx];
        let e = p.energy.composite(ring);

        if spread > phase_lock_spread_limit && e > mean_e {
            p.status = ParticleStatus::PhaseLocked { ring };
            phase_locked.push(p.id);
        } else {
            if matches!(p.status, ParticleStatus::PhaseLocked { .. }) {
                p.status = ParticleStatus::Circulating {
                    ring,
                    octant: crate::model::Octant::RfCavity,
                };
            }
            heap.push(Reverse(OrderedParticle {
                energy: e,
                id: p.id,
            }));
        }
    }

    let mut ordered_ready = Vec::with_capacity(heap.len());
    while let Some(Reverse(item)) = heap.pop() {
        ordered_ready.push(item.id);
    }

    BunchSchedule {
        ordered_ready,
        phase_locked,
        spread,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EnergyVector, Polarity};

    #[test]
    fn detects_two_cycle_flip_flop_and_schedules_lowest_energy_first() {
        let bunch = Uuid::new_v4();
        let run = Uuid::new_v4();
        let mut p1 = Particle::new(bunch, run, Polarity::Matter, "m1", vec![], RingKind::Ps);
        let mut p2 = Particle::new(bunch, run, Polarity::Matter, "m2", vec![], RingKind::Ps);

        assert_eq!(
            record_ast_hash_and_check_cycle(&mut p1, 0xAAAA, 8),
            CycleCheckOutcome::Clean
        );
        assert_eq!(
            record_ast_hash_and_check_cycle(&mut p1, 0xBBBB, 8),
            CycleCheckOutcome::Clean
        );
        assert_eq!(
            record_ast_hash_and_check_cycle(&mut p1, 0xAAAA, 8),
            CycleCheckOutcome::OscillationDetected {
                repeated_hash: 0xAAAA
            }
        );

        // Give p1 high energy (0.90) and p2 low energy (0.20) -> spread > 0.25 -> p1 phase-locked, p2 scheduled!
        p1.energy = EnergyVector {
            kinetic: 1.0,
            focus: 1.0,
            luminosity: 0.8,
            coherence: 0.5,
        };
        p2.energy = EnergyVector {
            kinetic: 0.3,
            focus: 0.2,
            luminosity: 0.0,
            coherence: 0.0,
        };
        let id1 = p1.id;
        let id2 = p2.id;
        let mut list = vec![p1, p2];
        let sched = schedule_bunch_particles(&mut list, RingKind::Ps, 0.25);
        assert_eq!(sched.ordered_ready, vec![id2]);
        assert_eq!(sched.phase_locked, vec![id1]);
    }
}
