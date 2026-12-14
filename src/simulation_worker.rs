use std::sync::mpsc::{Receiver, Sender};

use crate::{
    app::{SimulationCmd, SimulationEvent, SimulationUpdate},
    model::{State, TetheredSystem},
    rkf45::Rkf45Solver,
};

pub fn spawn_worker(rx_cmd: Receiver<SimulationCmd>, tx_event: Sender<SimulationEvent>) {
    std::thread::spawn(move || {
        let mut active_sim: Option<(TetheredSystem, State, Rkf45Solver, f64, f64)> = None; // t: f64, h: f64
        let mut paused = false;

        loop {
            if let Ok(cmd) = rx_cmd.try_recv() {
                match cmd {
                    SimulationCmd::Start(params, init_state, solver) => {
                        let system = TetheredSystem::new(params);
                        active_sim = Some((system, init_state, solver, 0.0, 0.01));

                        paused = false;
                    }
                    SimulationCmd::Pause => paused = true,
                    SimulationCmd::Resume => paused = false,
                    SimulationCmd::Reset => active_sim = None,
                }
            }

            if let Some((ref system, ref mut state, ref solver, ref mut t, ref mut h)) = active_sim
            {
                if !paused {
                    match solver.adaptive_step(system, state, *t, *h) {
                        Ok((next_state, h_used, h_next)) => {
                            if next_state.v < -0.05 {
                                let _ = tx_event.send(SimulationEvent::Error(format!(
                                    "Simulation aborted at t = {:.3} s: dl/dt became negative ({:.6} m/s < 0).",
                                    *t + h_used,
                                    next_state.v
                                )));
                                active_sim = None;
                                continue;
                            }

                            *state = next_state;
                            *t += h_used;
                            *h = h_next;

                            let tension = system.tether_tension(state);
                            let thrust = system.thrust_force(*t);

                            let _ = tx_event.send(SimulationEvent::Update(SimulationUpdate {
                                t: *t,
                                state: *state,
                                tension,
                                thrust,
                                h_used,
                            }));
                        }
                        Err(err) => {
                            let _ = tx_event.send(SimulationEvent::Error(format!(
                                "Simulation aborted at t = {:.3} s: {}",
                                *t, err
                            )));
                            active_sim = None;
                        }
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    });
}
