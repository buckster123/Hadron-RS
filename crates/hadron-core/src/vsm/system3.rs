use crate::config::VsmConfig;
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HomeostaticDirective {
    pub pid_output: f32,
    pub active_permits: usize,
    pub diff_line_cap: usize,
    pub temperature_delta: f32,
    pub request_tier_downshift: bool,
}

/// VSM System 3: Pure-Rust discrete PID homeostatic controller modulating concurrency permits,
/// RF Cavity diff-line budgets, sampling temperature, and optional tier conservation.
#[derive(Debug, Clone)]
pub struct System3PidController {
    cfg: VsmConfig,
    recent_failures: VecDeque<bool>,
    integral_error: f32,
    prev_error: f32,
    active_permits: usize,
    diff_line_cap: usize,
    last_output: f32,
}

impl System3PidController {
    pub fn new(cfg: VsmConfig) -> Self {
        let active_permits = cfg.max_concurrent_permits.max(1);
        let diff_line_cap = cfg.initial_diff_line_cap.max(cfg.min_diff_line_cap);
        Self {
            cfg,
            recent_failures: VecDeque::with_capacity(8),
            integral_error: 0.0,
            prev_error: 0.0,
            active_permits,
            diff_line_cap,
            last_output: 0.0,
        }
    }

    pub fn current_state(&self) -> (f32, usize, usize) {
        (self.last_output, self.active_permits, self.diff_line_cap)
    }

    /// Updates PID state after an orbit (`orbit_failed == true` if Collimator or Detector rejected the orbit).
    pub fn observe_orbit(
        &mut self,
        orbit_failed: bool,
        mean_atp_pressure: f32,
    ) -> HomeostaticDirective {
        if self.recent_failures.len() >= 8 {
            self.recent_failures.pop_front();
        }
        self.recent_failures.push_back(orbit_failed);

        let failure_rate = self.recent_failures.iter().filter(|&&f| f).count() as f32
            / (self.recent_failures.len() as f32);

        let err = failure_rate - self.cfg.pid.target_failure_rate;
        self.integral_error = (self.integral_error + err).clamp(-2.0, 2.0);
        let deriv = err - self.prev_error;
        self.prev_error = err;

        let u =
            self.cfg.pid.kp * err + self.cfg.pid.ki * self.integral_error + self.cfg.pid.kd * deriv;
        self.last_output = u;

        let thrashing = u > self.cfg.pid.thrash_threshold;
        if thrashing {
            self.active_permits = self.active_permits.saturating_sub(1).max(1);
            self.diff_line_cap = (self.diff_line_cap / 2).max(self.cfg.min_diff_line_cap);
        } else if u < -0.10 {
            self.active_permits = (self.active_permits + 1).min(self.cfg.max_concurrent_permits);
            self.diff_line_cap = (self.diff_line_cap + 30).min(self.cfg.initial_diff_line_cap);
        }

        let temperature_delta = if thrashing { -0.10 } else { 0.0 };
        let request_tier_downshift = !thrashing && mean_atp_pressure >= 0.75;

        HomeostaticDirective {
            pid_output: u,
            active_permits: self.active_permits,
            diff_line_cap: self.diff_line_cap,
            temperature_delta,
            request_tier_downshift,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_failure_rate_throttles_permits_and_halves_diff_budget() {
        let cfg = VsmConfig::default();
        let mut pid = System3PidController::new(cfg.clone());

        let mut dir = pid.observe_orbit(true, 0.2);
        for _ in 0..3 {
            dir = pid.observe_orbit(true, 0.2);
        }
        assert!(dir.pid_output > cfg.pid.thrash_threshold);
        assert!(dir.active_permits < cfg.max_concurrent_permits);
        assert!(dir.diff_line_cap < cfg.initial_diff_line_cap);
        assert!(!dir.request_tier_downshift);
    }
}
