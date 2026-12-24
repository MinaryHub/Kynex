//! What moves by the simulation's clock, moved together: the robots'
//! programs, the cell, and the robots carrying a process flow's parts. The
//! same in the viewer and in a scenario's run, so that a line watched and
//! the same line compared come out alike.
//!
//! The clock goes from one thing due to the next (see `cell::events`): a
//! move ending, a gripper closed, a cycle done. There, all that one thing
//! leads to at the same moment is done before the clock goes on: a cycle
//! ends, the robot that waited for it sets out, the door it opens begins to
//! open.

use std::time::Instant;

use kreate_scene::Document;

use crate::carry::{Carry, Check};
use crate::cell::Cell;
use crate::pose::Posing;
use crate::run::Runner;
use crate::timeline::Now;

/// How many times over all is looked at at one moment, at most: a program
/// that takes no time must not hold the clock.
const MOST_ROUNDS: usize = 32;

/// All that moves by the clock.
pub struct Engine<'a> {
    pub scene: &'a Document,
    pub cell: &'a mut Cell,
    pub posing: &'a mut Posing,
    pub runners: &'a mut Vec<Runner>,
    pub carry: &'a mut Carry,
}

/// What a step moved: whether the viewers have anything to look at, and the
/// robots posed anew.
#[derive(Debug, Default)]
pub struct Moved {
    pub touched: bool,
    pub robots: Vec<u64>,
}

impl Engine<'_> {
    /// Where the clock, at `at`, is to stop next: at the next thing due, or
    /// at `to` if that is sooner.
    pub fn next(&self, at: f64, to: f64) -> f64 {
        let due = self
            .runners
            .iter()
            .map(|r| r.due_in(at))
            .fold(self.cell.next_event(self.scene), f64::min)
            .min(self.carry.due_in(at));
        // Too near the end to be a step of its own: the end.
        if at + due >= to - 1e-9 {
            to
        } else {
            at + due
        }
    }

    /// Whether a program has yet to begin: it does so now, at the moment it
    /// was started, not at the next thing due.
    pub fn begins(&self) -> bool {
        self.runners.iter().any(Runner::begins)
    }

    /// Moves everything on to `t` on the simulation's clock, and does all
    /// that is due there. `now` is the real time, `busy` says which robots
    /// are not free to carry, and `check` looks along a carrying robot's
    /// way (see [`Carry::step`]).
    pub fn step(
        &mut self,
        t: f64,
        now: Instant,
        busy: &dyn Fn(u64) -> bool,
        check: &mut Check<'_>,
    ) -> Moved {
        let mut moved = Moved {
            touched: self.cell.tick(self.scene, t, now),
            ..Moved::default()
        };
        for _ in 0..MOST_ROUNDS {
            let mut acted = false;
            for r in self.runners.iter_mut() {
                let before = r.progress();
                if r.tick(t, now, self.posing, self.cell, self.scene) {
                    moved.touched = true;
                    if !moved.robots.contains(&r.root) {
                        moved.robots.push(r.root);
                    }
                }
                acted |= r.progress() != before;
            }
            acted |= self.carry.step(
                self.scene,
                t,
                self.cell,
                self.posing,
                self.runners,
                busy,
                check,
            );
            if !acted {
                break;
            }
            moved.touched = true;
            self.cell.settle(self.scene);
        }
        moved
    }

    /// What every robot and machine is doing now, for the timeline.
    pub fn activities(&self) -> Vec<Now> {
        activities(self.scene, self.runners, self.cell)
    }
}

/// What every robot running a program and every machine is doing now, for
/// the timeline.
pub fn activities(scene: &Document, runners: &[Runner], cell: &Cell) -> Vec<Now> {
    let mut lanes: Vec<Now> = runners
        .iter()
        .map(|r| Now {
            key: r.root.to_string(),
            name: crate::collide::label(scene, r.root),
            group: "robot",
            activity: r.activity(),
            cycles: 0,
        })
        .collect();
    lanes.extend(
        cell.activities(scene)
            .into_iter()
            .map(|(uid, name, activity)| Now {
                key: uid.to_string(),
                name,
                group: "machine",
                activity,
                cycles: cell.cycles_done(uid),
            }),
    );
    lanes
}
