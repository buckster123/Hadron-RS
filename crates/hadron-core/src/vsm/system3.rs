use crate::config::VsmConfig;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HomeostaticDirective {
    pub pid_output: f32,
    pub ema_failure: f32,
    pub active_permits: usize,
    pub diff_line_cap: usize,
    pub consecutive_green_waves: u32,
    pub temperature_delta: f32,
    pub request_tier_downshift: bool,
}

/// VSM System 3 Homeostat (`v0.3`): Bunch-size-invariant Asymmetric Wave-EMA + Orbit-1 `0.35x`
/// cold-start shock weight + 75% leaky sign-reset anti-windup + AIMD permit & `diff_cap` rebound.
#[derive(Debug, Clone)]
pub struct S3Homeostat {
    cfg: VsmConfig,
    ema_failure: f32,
    integral: f32,
    prev_error: f32,
    consecutive_green_waves: u32,
    wave_orbits_seen: usize,
    wave_hard_failures: u32,
    mild_stepped_this_wave: bool,
    active_permits: usize,
    diff_line_cap: usize,
    last_output: f32,
}

pub type System3PidController = S3Homeostat;

impl S3Homeostat {
    pub fn new(cfg: VsmConfig) -> Self {
        let active_permits = cfg.max_concurrent_permits.max(1);
        let diff_line_cap = cfg.initial_diff_line_cap.max(cfg.min_diff_line_cap);
        let setpoint = cfg.pid.target_failure_rate;
        Self {
            cfg,
            ema_failure: setpoint,
            integral: 0.0,
            prev_error: 0.0,
            consecutive_green_waves: 0,
            wave_orbits_seen: 0,
            wave_hard_failures: 0,
            mild_stepped_this_wave: false,
            active_permits,
            diff_line_cap,
            last_output: 0.0,
        }
    }

    pub fn current_state(&self) -> (f32, usize, usize) {
        (self.last_output, self.active_permits, self.diff_line_cap)
    }

    pub fn ema_failure(&self) -> f32 {
        self.ema_failure
    }

    pub fn consecutive_green_waves(&self) -> u32 {
        self.consecutive_green_waves
    }

    /// Resets per-wave counters at the start of a new bunch wave in `PS`.
    pub fn begin_wave(&mut self) {
        self.wave_orbits_seen = 0;
        self.wave_hard_failures = 0;
        self.mild_stepped_this_wave = false;
    }

    /// Observes a single completed particle orbit, normalized by `bunch_active_count` (`N`).
    ///
    /// `is_hard_failure` MUST be `true` ONLY when `kinetic == 0.0 || rf_envelope_err || s2_oscillation`
    /// (never for `kinetic == 1.0 && focus < min_focus` Clippy polish passes!).
    pub fn observe_orbit_wave(
        &mut self,
        orbit_number: u32,
        is_hard_failure: bool,
        bunch_active_count: usize,
        mean_atp_pressure: f32,
    ) -> HomeostaticDirective {
        let n_usize = bunch_active_count.max(1);
        let n = n_usize as f32;

        // Orbit-1 cold-start capture shock counts at 0.35x weight
        let sample = match (is_hard_failure, orbit_number) {
            (false, _) => 0.0,
            (true, 1) => 0.35,
            (true, _) => 1.0,
        };

        let alpha_wave = if sample > self.ema_failure {
            self.cfg.pid.alpha_up
        } else {
            self.cfg.pid.alpha_down
        };
        let alpha_step = 1.0 - (1.0 - alpha_wave).powf(1.0 / n);
        self.ema_failure += alpha_step * (sample - self.ema_failure);

        let error = self.ema_failure - self.cfg.pid.target_failure_rate;

        // Leaky anti-windup: dump 75% of positive integral debt as soon as error drops <= 0
        if error <= 0.0 && self.integral > 0.0 {
            self.integral *= 0.25;
        }
        self.integral = (0.50 * self.integral + (error / n)).clamp(-0.50, 0.50);

        let derivative = error - self.prev_error;
        self.prev_error = error;

        let u = self.cfg.pid.kp * error
            + self.cfg.pid.ki * self.integral
            + self.cfg.pid.kd * derivative;
        self.last_output = u;

        self.wave_orbits_seen += 1;
        if is_hard_failure {
            self.wave_hard_failures += 1;
            self.consecutive_green_waves = 0;
        }

        let max_permits = self.cfg.max_concurrent_permits.max(1);
        let max_diff_cap = self
            .cfg
            .initial_diff_line_cap
            .max(self.cfg.min_diff_line_cap);

        // AIMD Trauma Brake
        if u > self.cfg.pid.thrash_threshold && orbit_number >= 2 {
            // Severe Trauma on Orbit >= 2 -> clamp permits = 1, diff_cap = min_diff_line_cap (60)
            self.active_permits = 1;
            self.diff_line_cap = self.cfg.min_diff_line_cap;
        } else if !self.mild_stepped_this_wave
            && ((0.12 < u && u <= self.cfg.pid.thrash_threshold)
                || (is_hard_failure && orbit_number == 1))
        {
            // Mild Trauma -> step permits down gradually (4 -> 2), diff_cap * 3/4 (min 90)
            self.active_permits = if max_permits >= 4 {
                (self.active_permits / 2).max(2)
            } else {
                self.active_permits.saturating_sub(1).max(1)
            };
            self.diff_line_cap = ((self.diff_line_cap * 3) / 4).max(90.min(max_diff_cap));
            self.mild_stepped_this_wave = true;
        }

        // End-of-wave Fast Rebound check
        if self.wave_orbits_seen >= n_usize {
            let zero_hard_failures = self.wave_hard_failures == 0;
            if zero_hard_failures {
                self.consecutive_green_waves += 1;
            }
            if zero_hard_failures || u < -0.03 {
                let permit_step = if self.consecutive_green_waves >= 2 {
                    2
                } else {
                    1
                };
                self.active_permits = (self.active_permits + permit_step).min(max_permits);
                self.diff_line_cap = (self.diff_line_cap + 45).min(max_diff_cap);
            }
            self.wave_orbits_seen = 0;
            self.wave_hard_failures = 0;
            self.mild_stepped_this_wave = false;
        }

        let severe_thrashing = u > self.cfg.pid.thrash_threshold;
        let temperature_delta = if severe_thrashing { -0.10 } else { 0.0 };
        let request_tier_downshift = !severe_thrashing && mean_atp_pressure >= 0.75;

        HomeostaticDirective {
            pid_output: u,
            ema_failure: self.ema_failure,
            active_permits: self.active_permits,
            diff_line_cap: self.diff_line_cap,
            consecutive_green_waves: self.consecutive_green_waves,
            temperature_delta,
            request_tier_downshift,
        }
    }

    /// Single-particle convenience wrapper (`orbit_number = 2`, `bunch_active_count = 1`).
    pub fn observe_orbit(
        &mut self,
        is_hard_failure: bool,
        mean_atp_pressure: f32,
    ) -> HomeostaticDirective {
        self.observe_orbit_wave(2, is_hard_failure, 1, mean_atp_pressure)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orbit1_mild_shock_steps_4_to_2_and_two_green_waves_rebound_back_to_4() {
        let cfg = VsmConfig::default(); // max_permits = 4, initial_diff_cap = 150
        let mut s3 = S3Homeostat::new(cfg);

        // Wave 1 (Orbit 1, N=4): all 4 particles fail cold-start compilation -> mild step 4 -> 2!
        let mut d = s3.observe_orbit_wave(1, true, 4, 0.1);
        for _ in 0..3 {
            d = s3.observe_orbit_wave(1, true, 4, 0.1);
        }
        assert_eq!(
            d.active_permits, 2,
            "Orbit-1 shock should step 4 -> 2, not clamp to 1"
        );
        assert!(d.diff_line_cap >= 90);

        // Wave 2 (Orbit 2, N=4): all 4 compile (`kinetic = 1.0`, even with Clippy polish `is_hard_failure = false`) -> rebound 2 -> 3!
        for _ in 0..4 {
            d = s3.observe_orbit_wave(2, false, 4, 0.1);
        }
        assert_eq!(d.active_permits, 3);
        assert_eq!(d.consecutive_green_waves, 1);

        // Wave 3 (Orbit 3, N=4): zero hard failures again -> consecutive_green_waves = 2 -> full rebound to 4 & diff_cap = 150!
        for _ in 0..4 {
            d = s3.observe_orbit_wave(3, false, 4, 0.1);
        }
        assert_eq!(d.active_permits, 4);
        assert_eq!(d.diff_line_cap, 150);
    }

    #[test]
    fn severe_persistent_orbit2_trauma_clamps_permits_to_one_and_halves_diff_budget() {
        let cfg = VsmConfig::default();
        let mut s3 = S3Homeostat::new(cfg.clone());

        let mut dir = s3.observe_orbit_wave(2, true, 2, 0.2);
        for _ in 0..3 {
            dir = s3.observe_orbit_wave(2, true, 2, 0.2);
        }
        assert!(dir.pid_output > cfg.pid.thrash_threshold);
        assert_eq!(dir.active_permits, 1);
        assert_eq!(dir.diff_line_cap, cfg.min_diff_line_cap);
    }
}
