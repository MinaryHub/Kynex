//! What a run's figures are made of: how much was in the flow and for how
//! long, how long the parts took and at what, how full each buffer stood,
//! and what it all drew.
//!
//! They are sums over time, added to as the seconds go by
//! ([`Cell::accrue`]), of the state as it was over them. A count looked at
//! now and then, or once at the end, says what happened to be; its mean over
//! the time says how it was — and by Little's law must be the rate parts
//! come out at times the time they take.

use super::*;

/// How much wider each step of a [`Spread`] is than the one before.
const WIDER: f64 = 1.01;

/// The most bars a [`Spread`] is drawn with.
const BARS: usize = 24;

/// How much further the most is than where ninety-nine in a hundred are, for
/// the bars to leave out the last of them.
const FAR: f64 = 1.5;

/// Won a kilowatt-hour and kilograms of CO₂ a kilowatt-hour, unless the
/// project says: about what industry pays, and what the Korean grid gives
/// off.
pub const TARIFF: f64 = 180.0;
pub const CARBON: f64 = 0.42;

/// How a great many times are spread: counted by size, each step of it a
/// hundredth wider than the one before, so that any share of them is told to
/// within half a hundredth however many there are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spread {
    counts: BTreeMap<i32, u64>,
    pub n: u64,
    pub sum: f64,
    pub least: f64,
    pub most: f64,
}

impl Spread {
    pub fn add(&mut self, x: f64) {
        let x = x.max(0.0);
        let step = (x.max(1e-3).ln() / WIDER.ln()).floor() as i32;
        *self.counts.entry(step).or_default() += 1;
        self.least = if self.n == 0 { x } else { self.least.min(x) };
        self.most = self.most.max(x);
        self.n += 1;
        self.sum += x;
    }

    pub fn mean(&self) -> Option<f64> {
        (self.n > 0).then(|| self.sum / self.n as f64)
    }

    /// The middle of step `k`, never past the least and the most there were.
    fn middle(&self, k: i32) -> f64 {
        WIDER.powf(k as f64 + 0.5).clamp(self.least, self.most)
    }

    /// The time a share `q` of them took no more than.
    pub fn quantile(&self, q: f64) -> Option<f64> {
        let want = (q.clamp(0.0, 1.0) * self.n as f64).ceil().max(1.0) as u64;
        let mut seen = 0;
        self.counts.iter().find_map(|(k, n)| {
            seen += n;
            (seen >= want).then(|| self.middle(*k))
        })
    }

    /// As bars from the least on, each as wide: where each begins, how many
    /// fall in it, and how many are past the last. No narrower than what is
    /// counted by. They end at the most there was — but where a few in a
    /// hundred took far longer than all the rest, before those, or the rest
    /// would be a bar or two at one end.
    pub fn bars(&self) -> Value {
        if self.n == 0 {
            return Value::Null;
        }
        let most = match self.quantile(0.99) {
            Some(q) if self.most - self.least > FAR * (q - self.least) && q > self.least => q,
            _ => self.most,
        };
        let range = most - self.least;
        let wide = 2.0 * (WIDER - 1.0) * most;
        let bars = ((range / wide).floor() as usize).clamp(1, BARS);
        let each = range / bars as f64;
        let mut counts = vec![0u64; bars];
        let mut over = 0;
        for (k, n) in &self.counts {
            if self.middle(*k) > most {
                over += n;
                continue;
            }
            let i = if each > 0.0 {
                (((self.middle(*k) - self.least) / each) as usize).min(bars - 1)
            } else {
                0
            };
            counts[i] += n;
        }
        json!({ "from": self.least, "each": each, "counts": counts, "over": over })
    }
}

/// How long a part has been worked on, and how long on its way: the rest of
/// its time it waited.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spent {
    pub worked: f64,
    pub carried: f64,
}

/// What stood at a piece of the flow, since the flow started: part-seconds,
/// the most at once, and the seconds it had no more room.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Held {
    pub time: f64,
    /// Of those, the part-seconds of what is done there and only waits to
    /// be taken on: by an AMR, a person or a robot, or for room ahead.
    pub leaving: f64,
    pub most: u32,
    pub full: f64,
}

impl Cell {
    /// Counts `dt` seconds just gone by, to what everything was doing over
    /// them. Before anything moves on: as it was, not as it came to be.
    pub(super) fn accrue(&mut self, dt: f64) {
        if dt <= 0.0 || !self.flow_on {
            return;
        }
        let resting = self.flow_cfg.resting(self.flow_clock() - dt / 2.0);
        self.power_accrue(dt, resting);
        self.parts_accrue(dt, resting);
        self.flow_accrue(dt, resting);
        self.flow_stats.ran += dt;
    }

    /// The parts': where each was, and how much stood at each piece.
    fn parts_accrue(&mut self, dt: f64, resting: bool) {
        let worked: std::collections::HashSet<u64> = self
            .stations
            .values()
            .filter(|s| !resting && s.down_until.is_none())
            .filter_map(|s| s.working.as_ref())
            .flat_map(|(_, parts)| parts.iter().copied())
            .collect();
        let mut at: BTreeMap<u64, u32> = BTreeMap::new();
        let mut taken: BTreeMap<u64, u32> = BTreeMap::new();
        let mut wip = 0u32;
        for p in &mut self.parts {
            let Some(place) = &p.flow else { continue };
            wip += 1;
            match place {
                flow::Place::At(o) | flow::Place::Waiting { at: o, .. } => {
                    *at.entry(*o).or_default() += 1;
                    if matches!(place, flow::Place::Waiting { .. }) {
                        *taken.entry(*o).or_default() += 1;
                    }
                    if worked.contains(&p.uid) {
                        p.spent.worked += dt;
                    }
                }
                flow::Place::Belt(o) => {
                    *at.entry(*o).or_default() += 1;
                    p.spent.carried += dt;
                }
                flow::Place::Moving { .. } | flow::Place::Riding { .. } => {
                    p.spent.carried += dt;
                }
            }
        }
        self.flow_stats.wip_time += wip as f64 * dt;
        self.flow_stats.wip_most = self.flow_stats.wip_most.max(wip);
        for c in &self.components {
            if !c.kind.flow() {
                continue;
            }
            let n = at.get(&c.object).copied().unwrap_or(0);
            let room = match c.kind {
                Kind::Buffer | Kind::Source => c.props.capacity,
                _ => u32::MAX,
            };
            let station = self.stations.get(&c.object);
            let queue = station.map_or(0, |s| s.queue.len()) as u32;
            let full = n >= room
                || (c.kind == Kind::Station
                    && (queue >= c.props.capacity.max(1)
                        || self.holds_of(c).is_some_and(|holds| n >= holds)));
            // What a buffer keeps is not done there: that is what it is for.
            let done = match c.kind {
                Kind::Station => station.map_or(0, |s| s.out.len()) as u32,
                _ => 0,
            };
            if n == 0 && !full {
                continue;
            }
            let held = self.flow_stats.held.entry(c.object).or_default();
            held.time += n as f64 * dt;
            held.leaving += (done + taken.get(&c.object).copied().unwrap_or(0)) as f64 * dt;
            held.most = held.most.max(n);
            if full {
                held.full += dt;
            }
        }
    }

    /// The power each piece drew: its own at work, what it stands by at
    /// else.
    fn power_accrue(&mut self, dt: f64, resting: bool) {
        for c in &self.components {
            if c.props.power <= 0.0 && c.props.standby <= 0.0 {
                continue;
            }
            let at_work = match c.kind {
                Kind::Station => {
                    !resting
                        && self
                            .stations
                            .get(&c.object)
                            .is_some_and(|s| s.working.is_some() && s.down_until.is_none())
                }
                Kind::Cnc | Kind::Molder => self
                    .machines
                    .get(&c.object)
                    .is_some_and(|m| m.machining.is_some()),
                Kind::Conveyor => !self.belts_held && !resting,
                Kind::Amr | Kind::Positioner => self
                    .rovers
                    .get(&c.object)
                    .is_some_and(|r| !r.legs.is_empty()),
                _ => false,
            };
            let kw = if at_work {
                c.props.power
            } else {
                c.props.standby
            };
            *self.flow_stats.kwh.entry(c.object).or_default() += kw * dt / 3600.0;
        }
    }

    /// The parts' time in the flow: its spread, and what it went to.
    pub(super) fn leads_json(&self) -> Value {
        let st = &self.flow_stats;
        let leads = &st.leads;
        if leads.n == 0 {
            return Value::Null;
        }
        let of = |x: f64| x / leads.n as f64;
        let (worked, carried) = (of(st.worked), of(st.carried));
        let mean = of(leads.sum);
        json!({
            "p50": leads.quantile(0.5),
            "p90": leads.quantile(0.9),
            "p95": leads.quantile(0.95),
            "bars": leads.bars(),
            // Of the mean time: worked on, on its way, and waiting.
            "worked": worked,
            "carried": carried,
            "waited": (mean - worked - carried).max(0.0),
            // The share of its time a part was worked on.
            "efficiency": if mean > 0.0 { (worked / mean).min(1.0) } else { 0.0 },
        })
    }

    /// What stood at each piece of the flow over the run.
    pub(super) fn held_json(&self) -> Value {
        let ran = self.flow_stats.ran;
        if ran <= 0.0 {
            return json!([]);
        }
        self.components
            .iter()
            .filter(|c| {
                c.kind.flow() && !matches!(c.kind, Kind::Sink)
                    || self.flow_stats.held.contains_key(&c.object)
            })
            .map(|c| {
                let held = self
                    .flow_stats
                    .held
                    .get(&c.object)
                    .copied()
                    .unwrap_or_default();
                json!({
                    "object": c.object.to_string(),
                    "name": c.name,
                    "kind": c.kind.tag(),
                    "mean": held.time / ran,
                    "leaving": held.leaving / ran,
                    "most": held.most,
                    // A belt has room by its length, not by number.
                    "capacity": if c.kind == Kind::Conveyor { 0 } else { c.props.capacity },
                    "full": held.full / ran,
                })
            })
            .collect()
    }

    /// The power drawn: all told, for each part out, what it cost and gave
    /// off, and by which piece. Null while nothing says what it draws.
    pub fn power_json(&self) -> Value {
        let st = &self.flow_stats;
        if st.kwh.is_empty() {
            return Value::Null;
        }
        let total: f64 = st.kwh.values().sum();
        let each = |x: f64| (st.leads.n > 0).then(|| x / st.leads.n as f64);
        let (tariff, carbon) = self.flow_cfg.power_rates();
        let mut by: Vec<(&Component, f64)> = self
            .components
            .iter()
            .filter_map(|c| Some((c, *st.kwh.get(&c.object)?)))
            .collect();
        by.sort_by(|a, b| b.1.total_cmp(&a.1));
        json!({
            "kwh": total,
            "mean_kw": if st.ran > 0.0 { total / (st.ran / 3600.0) } else { 0.0 },
            "per_part": each(total),
            "cost": total * tariff,
            "carbon": total * carbon,
            "carbon_per_part": each(total * carbon),
            "tariff": tariff,
            "factor": carbon,
            "by": by
                .iter()
                .map(|(c, kwh)| {
                    json!({ "object": c.object.to_string(), "name": c.name, "kwh": kwh })
                })
                .collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_of_a_spread_are_told_to_half_a_hundredth() {
        let mut s = Spread::default();
        for k in 1..=10_000 {
            s.add(k as f64 / 10.0);
        }
        for (q, is) in [(0.5, 500.0), (0.9, 900.0), (0.95, 950.0), (1.0, 1000.0)] {
            let got = s.quantile(q).unwrap();
            assert!((got / is - 1.0).abs() < 0.0051, "{q}: {got}");
        }
        assert!((s.mean().unwrap() - 500.05).abs() < 1e-6);
        // Bars even, and every one counted.
        let bars = s.bars();
        let counts: Vec<u64> = bars["counts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_u64().unwrap())
            .collect();
        assert_eq!(counts.iter().sum::<u64>(), 10_000);
        assert!(counts.len() > 10);
        // All one time: that time, in one bar.
        let mut one = Spread::default();
        (0..5).for_each(|_| one.add(12.34));
        assert_eq!(one.quantile(0.5), Some(12.34));
        assert_eq!(one.bars()["counts"], json!([5]));
        assert_eq!(Spread::default().quantile(0.5), None);
    }
}
