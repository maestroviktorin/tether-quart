use crate::model::{State, TetheredSystem};

use anyhow::{Result, anyhow};

#[derive(Debug)]
pub struct Rkf45Solver {
    pub tol_abs: f64,
    pub tol_rel: f64,
    pub h_min: f64,
    pub h_max: f64,
}

impl Rkf45Solver {
    pub fn new(tol_abs: f64, tol_rel: f64, h_min: f64, h_max: f64) -> Self {
        Self {
            tol_abs,
            tol_rel,
            h_min,
            h_max,
        }
    }

    /// Returns: `(next_state: State, h_used: f64, h_next: f64)`.
    pub fn adaptive_step(
        &self,
        system: &TetheredSystem,
        state: &State,
        t: f64,
        h_current: f64,
    ) -> Result<(State, f64, f64)> {
        let mut h = h_current.clamp(self.h_min, self.h_max);

        loop {
            let k1 = system.right_hand_side(state, t)? * h;
            let k2 = system.right_hand_side(&(*state + k1 * 0.25), t + 0.25 * h)? * h;
            let k3 = system.right_hand_side(
                &(*state + k1 * (3.0 / 32.0) + k2 * (9.0 / 32.0)),
                t + (3.0 / 8.0) * h,
            )? * h;
            let k4 = system.right_hand_side(
                &(*state + k1 * (1932.0 / 2197.0) - k2 * (7200.0 / 2197.0)
                    + k3 * (7296.0 / 2197.0)),
                t + (12.0 / 13.0) * h,
            )? * h;
            let k5 = system.right_hand_side(
                &(*state + k1 * (439.0 / 216.0) - k2 * 8.0 + k3 * (3680.0 / 513.0)
                    - k4 * (845.0 / 4104.0)),
                t + h,
            )? * h;
            let k6 = system.right_hand_side(
                &(*state - k1 * (8.0 / 27.0) + k2 * 2.0 - k3 * (3544.0 / 2565.0)
                    + k4 * (1859.0 / 4104.0)
                    - k5 * (11.0 / 40.0)),
                t + 0.5 * h,
            )? * h;

            let y_next =
                *state + k1 * (25.0 / 216.0) + k3 * (1408.0 / 2565.0) + k4 * (2197.0 / 4104.0)
                    - k5 * 0.2;
            let z_next =
                *state + k1 * (16.0 / 135.0) + k3 * (6656.0 / 12825.0) + k4 * (28561.0 / 56430.0)
                    - k5 * (9.0 / 50.0)
                    + k6 * (2.0 / 55.0);

            let calc_error = |val_z: f64, val_y: f64, val_init: f64| {
                let tol = self.tol_abs + self.tol_rel * val_init.abs();
                (val_z - val_y).abs() / tol
            };

            let e = calc_error(z_next.v, y_next.v, state.v)
                .max(calc_error(z_next.l, y_next.l, state.l))
                .max(calc_error(z_next.omega, y_next.omega, state.omega))
                .max(calc_error(z_next.theta, y_next.theta, state.theta));

            let s = (if e > 0.0 {
                0.84 * (1.0 / e).powf(0.25)
            } else {
                1.5
            })
            .clamp(0.1, 1.5);

            let h_next = (s * h).clamp(self.h_min, self.h_max);

            if e <= 1.0 {
                return Ok((z_next, h, h_next));
            }

            h = h_next;
            if h < self.h_min {
                return Err(anyhow!(
                    "Integration step h={:?} must be greater than {:?}.",
                    h,
                    self.h_min
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::settings::SettingsComponent;
    use crate::model::SystemParameters;

    #[test]
    fn mathcad_baseline_verification() {
        let cfg = SettingsComponent::default().config;
        cfg.validate()
            .expect("Default Mathcad config must be valid");

        let params = SystemParameters {
            m: cfg.m,
            f0: cfg.f0,
            phi: cfg.phi,
            l_k: cfg.l_k,
            k_l: cfg.k_l,
            k_v: cfg.k_v,
            t1: cfg.t1,
            t2: cfg.t2,
            t3: cfg.t3,
        };
        let system = TetheredSystem::new(params);
        let mut state = State::new(cfg.init_v, cfg.init_l, cfg.init_omega, cfg.init_theta);

        // Verify initial right-hand side against Mathcad region 046:
        // [0.32700513225182104; 0.02; 0.89570562201075432; 0.1]
        let rhs0 = system.right_hand_side(&state, 0.0).unwrap();
        assert!(
            (rhs0.v - 0.32700513225182104).abs() < 1e-12,
            "dv/dt mismatch: {}",
            rhs0.v
        );
        assert!((rhs0.l - 0.02).abs() < 1e-12, "dl/dt mismatch: {}", rhs0.l);
        assert!(
            (rhs0.omega - 0.89570562201075432).abs() < 1e-12,
            "domega/dt mismatch: {}",
            rhs0.omega
        );
        assert!(
            (rhs0.theta - 0.1).abs() < 1e-12,
            "dtheta/dt mismatch: {}",
            rhs0.theta
        );

        let solver = Rkf45Solver::new(cfg.tol_abs, cfg.tol_rel, cfg.h_min, cfg.h_max);
        let mut t = 0.0;
        let mut h = 0.01;
        let mut steps = 0usize;
        let mut min_v = state.v;
        let mut min_v_t = 0.0;
        let mut next_checkpoint = 150.0;

        while t < 1500.0 {
            let (next_state, h_used, h_next) = solver
                .adaptive_step(&system, &state, t, h)
                .expect("Integration step should succeed");
            state = next_state;
            t += h_used;
            h = h_next;
            steps += 1;
            if state.v < min_v {
                min_v = state.v;
                min_v_t = t;
            }
            if t >= next_checkpoint {
                println!(
                    "t={:.2}s: l={:.4}m, v={:.6}m/s, omega={:.6}rad/s, theta={:.4}rad, T={:.4}N",
                    t,
                    state.l,
                    state.v,
                    state.omega,
                    state.theta,
                    system.tether_tension(&state)
                );
                next_checkpoint = if next_checkpoint < 800.0 {
                    800.0
                } else if next_checkpoint < 950.0 {
                    950.0
                } else if next_checkpoint < 1500.0 {
                    1500.0
                } else {
                    f64::INFINITY
                };
            }
        }

        let final_tension = system.tether_tension(&state);
        println!(
            "Mathcad verification finished in {} steps at t={:.2}s: l={:.4}m, v={:.6}m/s, omega={:.6}rad/s, theta={:.4}rad, T={:.4}N, min_v={:.6}m/s (at t={:.2}s)",
            steps, t, state.l, state.v, state.omega, state.theta, final_tension, min_v, min_v_t
        );
        assert!(
            (state.l - 500.0).abs() < 5.0,
            "Expected tether length near 500m, got {:.4}m",
            state.l
        );
    }
}
