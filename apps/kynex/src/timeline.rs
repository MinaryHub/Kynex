//! What each robot and machine did, moment by moment, while a program ran:
//! the Gantt chart a cell is judged by. From it, how much of the time each
//! machine was cutting, how much the robot worked and waited, and how many
//! parts an hour the cell makes.
//!
//! Sampled each tick of the simulation's clock: a lane's span goes on while
//! its activity stays the same, and a new one starts when it changes.

use serde_json::{json, Value};

/// One thing a lane is doing now: its key, its name, its group (`robot`
/// or `machine`), and its activity.
pub struct Now {
    pub key: String,
    pub name: String,
    pub group: &'static str,
    pub activity: &'static str,
    /// How many cycles it has finished, all told: two cycles straight after
    /// one another are two, not one twice as long.
    pub cycles: u64,
}

#[derive(Debug, Clone, PartialEq)]
struct Span {
    from: f64,
    to: f64,
    activity: &'static str,
}

#[derive(Debug, Clone)]
struct Lane {
    key: String,
    name: String,
    group: &'static str,
    spans: Vec<Span>,
    /// Cycles as last told, and those finished since the record began.
    cycles: u64,
    made: u64,
    archived_totals: Vec<(&'static str, f64)>,
}

/// What a lane does that is not told of.
const IDLE: &str = "idle";

impl Lane {
    /// It does `activity` at `time`, `anew` if it is not the same going on:
    /// another cycle of it.
    fn does(&mut self, start: f64, time: f64, activity: &'static str, anew: bool) {
        match self.spans.last_mut() {
            Some(last) if last.activity == activity && !anew => last.to = time,
            // Changed again at the moment it began: that is what it is.
            Some(last) if last.from >= time => {
                last.activity = activity;
                last.to = time;
            }
            Some(last) => {
                last.to = time;
                self.spans.push(Span {
                    from: time,
                    to: time,
                    activity,
                });
                if self.spans.len() > MAX_LANE_SPANS {
                    let drop_n = MAX_LANE_SPANS / 2;
                    for old in self.spans.drain(..drop_n) {
                        let d = old.to - old.from;
                        match self
                            .archived_totals
                            .iter_mut()
                            .find(|(a, _)| *a == old.activity)
                        {
                            Some((_, t)) => *t += d,
                            None => self.archived_totals.push((old.activity, d)),
                        }
                    }
                }
            }
            None => self.spans.push(Span {
                from: start,
                to: time,
                activity,
            }),
        }
    }
}

/// Maximum recent spans kept per lane in JSON broadcasts; older spans fold
/// into `archived_totals` so long 300x runs never grow unbounded in memory
/// while KPI totals remain exact.
const MAX_LANE_SPANS: usize = 4096;

/// The record of a run, from when it started.
#[derive(Debug, Default)]
pub struct Timeline {
    start: f64,
    now: f64,
    lanes: Vec<Lane>,
    /// Whether the run has ended: nothing more is recorded.
    ended: bool,
}

impl Timeline {
    /// A record starting at `time`.
    pub fn new(time: f64) -> Self {
        Self {
            start: time,
            now: time,
            lanes: Vec::new(),
            ended: false,
        }
    }

    /// Records no more: the run has ended, its last state recorded.
    pub fn end(&mut self) {
        self.ended = true;
    }

    pub fn ended(&self) -> bool {
        self.ended
    }

    /// What every lane is doing at `time`. One not told of is idle: a robot
    /// has a program only while it carries something.
    pub fn sample(&mut self, time: f64, now: Vec<Now>) {
        if self.ended || time < self.now {
            return;
        }
        let first = self.lanes.is_empty();
        let mut seen = vec![false; self.lanes.len()];
        for (k, n) in now.into_iter().enumerate() {
            // Told of in the same order each time, mostly.
            let at = if self.lanes.get(k).is_some_and(|l| l.key == n.key) {
                Some(k)
            } else {
                self.lanes.iter().position(|l| l.key == n.key)
            };
            let i = at.unwrap_or_else(|| {
                self.lanes.push(Lane {
                    key: n.key,
                    name: n.name,
                    group: n.group,
                    // First seen when the others were, it was doing this
                    // since the start; later, it was idle until now.
                    spans: if first {
                        Vec::new()
                    } else {
                        vec![Span {
                            from: self.start,
                            to: time,
                            activity: IDLE,
                        }]
                    },
                    cycles: n.cycles,
                    made: 0,
                    archived_totals: Vec::new(),
                });
                seen.push(true);
                self.lanes.len() - 1
            });
            seen[i] = true;
            let lane = &mut self.lanes[i];
            // Another cycle done since — or the count begun again.
            let more = n.cycles.saturating_sub(lane.cycles);
            lane.made += more;
            lane.cycles = n.cycles;
            lane.does(self.start, time, n.activity, more > 0);
        }
        for (lane, _) in self.lanes.iter_mut().zip(seen).filter(|(_, seen)| !seen) {
            lane.does(self.start, time, IDLE, false);
        }
        self.now = time;
    }

    /// Seconds recorded.
    pub fn elapsed(&self) -> f64 {
        self.now - self.start
    }

    /// The spans kept, all lanes'.
    pub fn spans(&self) -> usize {
        self.lanes.iter().map(|l| l.spans.len()).sum()
    }

    /// Cycles the machines have finished since the record began.
    pub fn parts_made(&self) -> u64 {
        self.lanes.iter().map(|l| l.made).sum()
    }

    /// Each lane's seconds per activity.
    fn totals(lane: &Lane) -> Vec<(&'static str, f64)> {
        let mut out = lane.archived_totals.clone();
        for s in &lane.spans {
            let d = s.to - s.from;
            match out.iter_mut().find(|(a, _)| *a == s.activity) {
                Some((_, t)) => *t += d,
                None => out.push((s.activity, d)),
            }
        }
        out
    }

    /// What the `timeline` event says.
    pub fn to_json(&self) -> Value {
        let elapsed = self.elapsed();
        let share = |t: f64| if elapsed > 0.0 { t / elapsed } else { 0.0 };
        let made = self.parts_made();
        json!({
            "start": self.start,
            "now": self.now,
            "elapsed": elapsed,
            "parts": made,
            "per_hour": if elapsed > 0.0 { made as f64 / elapsed * 3600.0 } else { 0.0 },
            "lanes": self.lanes.iter().map(|l| {
                let totals = Self::totals(l);
                json!({
                    "key": l.key,
                    "name": l.name,
                    "group": l.group,
                    "cycles": l.made,
                    "spans": l.spans.iter().map(|s| json!([s.from - self.start, s.to - self.start, s.activity])).collect::<Vec<_>>(),
                    "totals": totals.iter().map(|(a, t)| (a.to_string(), json!(t))).collect::<serde_json::Map<_, _>>(),
                    "shares": totals.iter().map(|(a, t)| (a.to_string(), json!(share(*t)))).collect::<serde_json::Map<_, _>>(),
                })
            }).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now(key: &str, group: &'static str, activity: &'static str, cycles: u64) -> Now {
        Now {
            key: key.into(),
            name: key.into(),
            group,
            activity,
            cycles,
        }
    }

    #[test]
    fn a_robot_not_told_of_is_idle() {
        let mut t = Timeline::new(0.0);
        let cnc = || now("cnc", "machine", "cut", 0);
        let robot = || now("robot", "robot", "move", 0);
        t.sample(0.0, vec![cnc()]);
        // Carries from 10 to 14 s, rests, carries again from 34 to 40 s.
        t.sample(10.0, vec![robot(), cnc()]);
        t.sample(14.0, vec![cnc()]);
        t.sample(34.0, vec![robot(), cnc()]);
        t.sample(40.0, vec![cnc()]);
        let v = t.to_json();
        let lane = v["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["key"] == "robot")
            .unwrap();
        assert_eq!(lane["totals"]["move"], 10.0);
        assert_eq!(lane["totals"]["idle"], 30.0);
        assert_eq!(lane["shares"]["move"], 0.25);
    }

    #[test]
    fn spans_follow_what_each_lane_does() {
        let mut t = Timeline::new(10.0);
        for (at, cnc, cycles, robot) in [
            (10.0, "idle", 4, "move"),
            (12.0, "cut", 4, "wait"),
            (20.0, "cut", 4, "wait"),
            (22.0, "idle", 5, "move"),
            (30.0, "cut", 5, "wait"),
        ] {
            t.sample(
                at,
                vec![
                    now("cnc", "machine", cnc, cycles),
                    now("robot", "robot", robot, 0),
                ],
            );
        }
        let j = t.to_json();
        assert_eq!(j["elapsed"], 20.0);
        let cnc = &j["lanes"][0];
        assert_eq!(cnc["spans"][1], json!([2.0, 12.0, "cut"]));
        // Cut from 12 to 22, and again from 30: one finished. The four
        // before the record began are not counted.
        assert_eq!(j["parts"], 1);
        assert!((cnc["shares"]["cut"].as_f64().unwrap() - 0.5).abs() < 1e-9);
        assert!((j["per_hour"].as_f64().unwrap() - 180.0).abs() < 1e-9);
        let robot = &j["lanes"][1];
        assert!((robot["totals"]["wait"].as_f64().unwrap() - 10.0).abs() < 1e-9);
    }

    #[test]
    fn cycles_straight_after_one_another_are_each_their_own() {
        let mut t = Timeline::new(0.0);
        for (at, cycles) in [(0.0, 0), (10.0, 1), (20.0, 2), (25.0, 2)] {
            t.sample(at, vec![now("cnc", "machine", "cut", cycles)]);
        }
        let j = t.to_json();
        assert_eq!(j["parts"], 2);
        assert_eq!(
            j["lanes"][0]["spans"],
            json!([[0.0, 10.0, "cut"], [10.0, 20.0, "cut"], [20.0, 25.0, "cut"]])
        );
        // Told twice at one moment, the last said is what it does from then.
        t.sample(30.0, vec![now("cnc", "machine", "blocked", 3)]);
        t.sample(30.0, vec![now("cnc", "machine", "idle", 3)]);
        t.sample(31.0, vec![now("cnc", "machine", "idle", 3)]);
        let spans = t.to_json()["lanes"][0]["spans"].clone();
        assert_eq!(spans.as_array().unwrap().len(), 4);
        assert_eq!(spans[3], json!([30.0, 31.0, "idle"]));
    }
}
