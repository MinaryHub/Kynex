//! When the next thing is due in the cell: a cycle's end, a part's arrival,
//! a breakdown, a belt's part come to its end.
//!
//! A simulation stepped by the clock alone sees what is due only at the
//! next step, and starts what follows from there: each cycle loses part of
//! a step, twice over — a 3 s cycle looked at every 0.2 s comes out at
//! 3.4 s —, and the faster it runs the coarser it is. So the cell is stepped
//! to the moment something is due ([`Cell::next_event`]), no further, what is
//! due is done there, and what that leads to at the same moment too
//! ([`Cell::advance`]). The figures are then those of the times set, at any
//! speed.
//!
//! What waits for something else — an AMR for another to go, a station for a
//! part — is looked at when that happens, not by the clock. Only what
//! cannot be said beforehand, a part breaking a sensor's beam, is looked at
//! every so often ([`SENSE_STEP`]).

use super::*;

/// Two moments this close are one, seconds: what the sums of times lose to
/// rounding, and no more.
pub(super) const EPS: f64 = 1e-9;

/// Two places this close are one, metres.
pub(super) const HAIR: f64 = 1e-6;

/// The shortest step taken toward something due, seconds; and the longest
/// one it grows to while what was to happen does not (see
/// [`Cell::advance`]).
const LEAST_STEP: f64 = 1e-7;
const LEAST_GROWN: f64 = 0.02;

/// How many times over the cell is looked at at one moment, at most: a
/// loop that takes no time must not hold the clock.
const MOST_PASSES: usize = 64;

/// How far apart the cell is looked at with a sensor in it, seconds: when a
/// part breaks its beam cannot be said beforehand.
const SENSE_STEP: f64 = 0.02;

/// How far apart it is looked at with nothing due sooner, seconds: often
/// enough for the series of what is in it, which is sampled as it is looked
/// at.
const CALM_STEP: f64 = 5.0;

impl Cell {
    /// Seconds until the next thing is due that can be said now; never
    /// past [`CALM_STEP`] (or, with a sensor, [`SENSE_STEP`]).
    pub fn next_event(&self, doc: &Document) -> f64 {
        let mut next = Next(if self.components.iter().any(|c| c.kind == Kind::Sensor) {
            SENSE_STEP
        } else {
            CALM_STEP
        });
        self.machine_events(&mut next);
        self.belt_events(doc, &mut next);
        self.rover_events(doc, &mut next);
        if self.flow_on {
            self.flow_events(&mut next);
        }
        next.0
    }

    /// Doors and chucks reaching their ends, cycles ending.
    fn machine_events(&self, next: &mut Next) {
        for c in &self.components {
            if c.mirror.is_some() {
                continue;
            }
            let Some(m) = self.machines.get(&c.object) else {
                continue;
            };
            if !m.held {
                let to = if m.opening { 1.0 } else { 0.0 };
                next.within((to - m.door).abs() * c.props.door);
            }
            let to = if m.clamped { 1.0 } else { 0.0 };
            next.within((to - m.chuck).abs() * c.props.chuck);
            if let Some(t) = m.machining {
                next.within(c.props.cycle - t);
            }
        }
    }

    /// Each belt's first part come to its end, its last clear of its start,
    /// and the next one fed onto it.
    fn belt_events(&self, doc: &Document, next: &mut Next) {
        if self.belts_held {
            return;
        }
        for belt in self.belts(doc) {
            if belt.props.feed > 0.0 {
                let since = self
                    .fed
                    .get(&belt.object)
                    .copied()
                    .unwrap_or(belt.props.feed);
                next.within(belt.props.feed - since);
            }
            if belt.props.speed <= 0.0 {
                continue;
            }
            // Front first, each no further than the one ahead lets it.
            let mut on: Vec<(f64, f64)> = self
                .parts
                .iter()
                .filter(|p| p.held.is_none() && matches!(p.flow, None | Some(flow::Place::Belt(_))))
                .filter_map(|p| belt.along_of(p).map(|x| (x, belt_gap(p.look, belt.length))))
                .collect();
            if on.is_empty() {
                continue;
            }
            on.sort_by(|a, b| b.0.total_cmp(&a.0));
            let end = belt.length / 2.0 - RAW.0;
            next.within((end - on[0].0) / belt.props.speed);
            // The last can come clear of the start only as far as those
            // ahead of it, close up, leave it room.
            let mut limit = end;
            for (_, gap) in &on[..on.len() - 1] {
                limit -= gap;
            }
            let (x, gap) = on[on.len() - 1];
            for start in [-belt.length / 2.0 + RAW.0, fleet::belt_drop(&belt)] {
                if start + gap <= limit {
                    next.within((start + gap - x) / belt.props.speed);
                }
            }
        }
    }

    /// Each AMR, person or turntable at the end of the leg it is on.
    fn rover_events(&self, doc: &Document, next: &mut Next) {
        let mut places = None;
        for c in &self.components {
            let Some(r) = self.rovers.get(&c.object).filter(|r| !r.legs.is_empty()) else {
                continue;
            };
            match r.legs[0] {
                Leg::Turn(to) => next.within(turn_between(r.yaw, to).abs() / turn_rate(c)),
                Leg::Walk(to) => {
                    next.within(to.truncate().distance(r.at.truncate()) / c.props.speed.max(0.01))
                }
                Leg::Via(stop) => {
                    // Held by another: on its way once that one goes.
                    if self.holds.get(&stop).is_some_and(|a| *a != c.object) {
                        continue;
                    }
                    let places = places.get_or_insert_with(|| self.stop_places(doc));
                    let way = fleet::Way::of(c, r, &self.holds, places);
                    next.within(way.leg_in);
                    if way.asks.is_some() {
                        next.within(way.ask_in);
                    }
                }
            }
            if c.kind == Kind::Amr && c.props.battery > 0.0 {
                let e = self.energy.get(&c.object).copied().unwrap_or(1.0);
                next.within(e * c.props.battery * 60.0);
            }
        }
        for amr in &self.charging {
            let Some(c) = self.components.iter().find(|c| c.object == *amr) else {
                continue;
            };
            let e = self.energy.get(amr).copied().unwrap_or(1.0);
            next.within((fleet::CHARGED - e) * c.props.charge.max(0.01) * 60.0);
        }
    }

    /// The process flow's: its calendar, sources, stations, parts on their
    /// way, and those loading and unloading.
    fn flow_events(&self, next: &mut Next) {
        let now = self.last_tick.unwrap_or(0.0);
        let clock = self.flow_clock();
        if let Some(until) = self.flow_until {
            next.within(until - clock);
        }
        if !self.warmed {
            next.within(self.flow_cfg.warmup - clock);
        }
        next.within(self.flow_cfg.turns_in(clock));
        for c in &self.components {
            if c.kind == Kind::Operator && c.props.shift_from != c.props.shift_to {
                let hour = clock / 3600.0;
                for at in [c.props.shift_from, c.props.shift_to] {
                    next.within((at - hour).rem_euclid(24.0) * 3600.0);
                }
            }
        }
        // What is on its way gets there while the rest is at rest; seen
        // once work goes on.
        if self.flow_cfg.resting(clock) {
            return;
        }
        for orders in self.orders.values() {
            for o in orders.iter().filter(|o| o.released < o.qty) {
                next.within(o.at - clock);
            }
        }
        for p in &self.parts {
            if let Some(flow::Place::Moving { end, .. }) = &p.flow {
                next.within(end - now);
            }
        }
        for c in &self.components {
            let Some(s) = self.stations.get(&c.object) else {
                continue;
            };
            match c.kind {
                Kind::Source if c.props.feed > 0.0 => next.within(s.wait - s.fed),
                Kind::Station => {
                    if let Some(until) = s.down_until {
                        next.within(until - now);
                        continue;
                    }
                    if let Some((end, _)) = &s.working {
                        next.within(end - now);
                        if let Some(until) = s.setup_until {
                            next.within(until - now);
                        }
                        if let Some(left) = s.fail_in {
                            next.within(left);
                        }
                    } else if let Some(until) = s.pm_until {
                        next.within(until - now);
                    }
                }
                _ => {}
            }
        }
        for j in &self.jobs {
            match j.phase {
                fleet::Phase::Loading(until) | fleet::Phase::Unloading(until) => {
                    next.within(until - now);
                }
                // A load gathered no longer than its time.
                fleet::Phase::Waiting if j.by == 1 && j.amr.is_none() => {
                    for c in &self.components {
                        if c.kind == Kind::Amr && c.props.capacity > 1 && c.props.gather > 0.0 {
                            next.within(j.since + c.props.gather - now);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Moves the cell on to `to` on the simulation's clock, stopping at each
    /// thing due on the way. Returns whether anything moved or ran, and
    /// whether anything happened.
    pub fn advance(&mut self, doc: &Document, to: f64) -> (bool, bool) {
        let mut at = self.last_tick.unwrap_or(to).min(to);
        let (mut moving, mut happened) = (false, false);
        // Begun when it was asked, not at the next step.
        if std::mem::take(&mut self.fresh) && self.last_tick.is_some() {
            happened |= self.settle(doc);
        }
        loop {
            let least = self.least.clamp(LEAST_STEP, LEAST_GROWN);
            let step = self.next_event(doc).max(least);
            let t = if at + step >= to - EPS { to } else { at + step };
            let dt = self.last_tick.map_or(0.0, |last| (t - last).max(0.0));
            self.last_tick = Some(t);
            let (m, mut h) = self.step(doc, dt);
            moving |= m;
            h |= self.settle(doc);
            happened |= h;
            // Due at once, it was said, and nothing happened: a little
            // further on each time, so that the clock goes on whatever is
            // wrong.
            self.least = if h || step > least {
                LEAST_STEP
            } else {
                least * 4.0
            };
            at = t;
            if at >= to {
                return (moving, happened);
            }
        }
    }

    /// Does what is due now, and all it leads to at the same moment: until
    /// nothing more happens. Returns whether anything did.
    pub fn settle(&mut self, doc: &Document) -> bool {
        let mut any = false;
        for _ in 0..MOST_PASSES {
            if !self.step(doc, 0.0).1 {
                break;
            }
            any = true;
        }
        self.changed |= any;
        any
    }
}

/// How fast component `c` turns on the spot, radians a second.
pub(super) fn turn_rate(c: &Component) -> f64 {
    match c.kind {
        Kind::Positioner => c.props.speed.max(1e-6),
        // A person turns round in a second.
        Kind::Operator => 3.0,
        _ => AMR_TURN,
    }
}

/// The least time until something due, of all it is told of.
struct Next(f64);

impl Next {
    /// Something due in `seconds`: past or now, it is not waited for.
    fn within(&mut self, seconds: f64) {
        if seconds > EPS && seconds < self.0 {
            self.0 = seconds;
        }
    }
}

#[cfg(test)]
mod tests;
