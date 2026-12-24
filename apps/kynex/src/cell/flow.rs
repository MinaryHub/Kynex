//! A process flow, as Visual Components' process modelling has one: parts
//! come in at sources, wait and are worked on at stations, wait their turn
//! in buffers, and leave at sinks — each going on to the next its
//! component names (`Cell::flow_next`), the first of them with room,
//! taking turns, carried there at the sender's speed.
//!
//! A station takes `takes` parts a cycle (more than one: an assembly, the
//! first of them going on as the product) and makes `makes` (more than
//! one: a disassembly); it holds what it made until there is somewhere to
//! send it, and starts nothing meanwhile — blocked. With nothing to take
//! it is starved, idle. A sink counts what reaches it and how long each
//! part took from its source: its lead time.
//!
//! The flow runs on the simulation's clock while it is started; stopped,
//! it holds as it is; reset, its parts are gone.

use kreate_math::DQuat;

use super::chance::{self, For, Stream};
use super::events::EPS;
use super::*;

/// Where a part of a process flow is.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// At component `0` of the flow: waiting, worked on, or done.
    At(u64),
    /// On its way to `to`, from `from`, between those times.
    Moving {
        from: DVec3,
        to: u64,
        start: f64,
        end: f64,
    },
    /// At `at`, for an AMR to take it to `to` (see `fleet`).
    Waiting { at: u64, to: u64 },
    /// On AMR `amr`'s top plate, to `to`.
    Riding { amr: u64, to: u64 },
    /// On conveyor `0`'s belt, carried by it, to go on from its end.
    Belt(u64),
}

/// A component of the flow as it stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Station {
    /// Parts waiting to be worked on, in turn.
    pub queue: Vec<u64>,
    /// Being worked on, and when it is done.
    pub working: Option<(f64, Vec<u64>)>,
    /// How long the work in hand takes, all told: how far it has got is
    /// what is left of it against this (its end put off while it rests or
    /// is down, as what is left is not).
    pub length: f64,
    /// Done, waiting to go on (a buffer's and a source's parts too).
    pub out: Vec<u64>,
    /// A source's seconds since it last put a part in.
    pub fed: f64,
    /// Cycles done.
    pub made: u64,
    /// The next of its targets to try first.
    pub turn: usize,
    /// Parts sent along each of its links, by where they go: how far each
    /// has had its share.
    pub sent: BTreeMap<u64, u64>,
    /// The operator it has called, who works at it (see `fleet`).
    pub crew: Option<u64>,
    /// A source's wait for its next part, drawn as each comes.
    pub wait: f64,
    /// Seconds of work left before it next breaks down; broken down until
    /// then.
    pub fail_in: Option<f64>,
    pub down_until: Option<f64>,
    /// Seconds of work left before its next planned maintenance; under
    /// maintenance until then; seconds under it since the flow started.
    pub pm_in: Option<f64>,
    pub pm_until: Option<f64>,
    pub maint: f64,
    /// Since the flow started: seconds at work, broken down, ideal cycle
    /// time accumulated across products, and the parts made good and
    /// scrapped — its OEE.
    pub busy: f64,
    pub down: f64,
    pub blocked: f64,
    pub starved: f64,
    /// Of its seconds at work, those changing over.
    pub setting: f64,
    pub ideal_work: f64,
    pub current_ideal: f64,
    pub good: u64,
    pub bad: u64,
    /// The product it last worked on, for its change-over; end of active
    /// change-over setup (if any); seconds rested.
    pub last: Option<u8>,
    pub setup_until: Option<f64>,
    pub rested: f64,
}

/// What the sinks have seen since the flow started.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub from: Option<f64>,
    pub scrapped: u64,
    /// Each product's parts out and their lead times' sum.
    pub by_product: [(u64, f64); PRODUCTS.len()],
    /// Seconds from the start, parts in the flow and parts out so far,
    /// sampled as it runs.
    pub series: Vec<[f64; 3]>,
    pub sampled: f64,
    /// The parts out, by the time each took; and all their seconds worked
    /// on and on their way (see `figures`).
    pub leads: figures::Spread,
    pub worked: f64,
    pub carried: f64,
    /// Seconds it ran: stopped, they do not go on.
    pub ran: f64,
    /// Parts in the flow, summed over its seconds, and the most at once;
    /// and what stood at each piece of it.
    pub wip_time: f64,
    pub wip_most: u32,
    pub held: BTreeMap<u64, figures::Held>,
    /// What each piece drew, kilowatt-hours.
    pub kwh: BTreeMap<u64, f64>,
}

/// Room between parts set out on a component, metres.
const PITCH: f64 = 2.0 * RAW.0 + 0.01;

/// How far apart blocks ([`BLOCK`], [`BLOCKS`]) are set out on a table or
/// a shelf, metres: two put together side by side fit, as do five lanes of
/// them across a slide rack's shelf.
pub const BLOCK_PITCH: f64 = 0.18;

/// The seed a flow's random numbers start from unless one is given.
pub const SEED: u64 = 1;

/// The products a flow can carry, by number (26 SKUs: A–Z).
pub const PRODUCTS: [&str; 26] = [
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S",
    "T", "U", "V", "W", "X", "Y", "Z",
];

/// Each product's colour after A's (A keeps the parts' own), cycling cleanly
/// for SKU counts beyond the palette length.
pub const PRODUCT_COLOURS: [[f32; 3]; 12] = [
    [0.62, 0.64, 0.68],
    [0.25, 0.55, 0.95],
    [0.25, 0.78, 0.45],
    [0.62, 0.40, 0.90],
    [0.90, 0.35, 0.35],
    [0.20, 0.75, 0.75],
    [0.95, 0.58, 0.18],
    [0.88, 0.32, 0.68],
    [0.58, 0.82, 0.22],
    [0.92, 0.80, 0.22],
    [0.34, 0.42, 0.88],
    [0.92, 0.48, 0.42],
];

/// An order: so many parts of a product, released at a time into the
/// flow, wanted done by its due time (0: whenever); seconds from the
/// flow's start. And how far it has got.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Order {
    pub at: f64,
    pub product: u8,
    pub qty: u32,
    pub due: f64,
    pub released: u32,
    pub done: u32,
    pub finished: Option<f64>,
}

impl Order {
    pub fn to_json(&self) -> Value {
        json!([self.at, self.product, self.qty, self.due])
    }

    pub fn of(v: &Value) -> Option<Self> {
        let a = v.as_array()?;
        Some(Self {
            at: a.first()?.as_f64()?.max(0.0),
            product: (a.get(1)?.as_u64()? as usize).min(PRODUCTS.len() - 1) as u8,
            qty: a.get(2)?.as_u64()?.clamp(1, 100000) as u32,
            due: a.get(3).and_then(Value::as_f64).unwrap_or(0.0).max(0.0),
            ..Self::default()
        })
    }

    /// Orders written as CSV: a line each, `release (minutes), product
    /// (A–Z or 1–26), quantity, due (minutes, may be empty)`; a heading
    /// line, if there is one, passed over.
    pub fn parse(text: &str) -> Result<Vec<Order>, String> {
        let mut out = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let cells: Vec<&str> = line.split([',', '\t', ';']).map(str::trim).collect();
            if cells.iter().all(|c| c.is_empty()) {
                continue;
            }
            let at = cells[0].parse::<f64>();
            if at.is_err() && n == 0 {
                continue; // a heading
            }
            let bad = || {
                format!(
                    "주문표 {}번째 줄: 시각(분), 제품, 수량, 납기(분)이어야 합니다",
                    n + 1
                )
            };
            let at = at.map_err(|_| bad())?;
            let product = cells.get(1).ok_or_else(bad)?;
            let product = PRODUCTS
                .iter()
                .position(|p| p.eq_ignore_ascii_case(product))
                .or_else(|| product.parse::<usize>().ok().and_then(|k| k.checked_sub(1)))
                .filter(|k| *k < PRODUCTS.len())
                .ok_or_else(bad)? as u8;
            let qty = cells
                .get(2)
                .and_then(|q| q.parse::<u32>().ok())
                .filter(|q| *q > 0)
                .ok_or_else(bad)?;
            let due = match cells.get(3) {
                Some(d) if !d.is_empty() => d.parse::<f64>().map_err(|_| bad())?,
                _ => 0.0,
            };
            if out.len() >= 10000 {
                return Err("주문은 10000줄까지입니다".into());
            }
            out.push(Order {
                at: at.max(0.0) * 60.0,
                product,
                qty: qty.min(100000),
                due: due.max(0.0) * 60.0,
                ..Order::default()
            });
        }
        out.sort_by(|a, b| a.at.total_cmp(&b.at));
        Ok(out)
    }
}

/// Where the flow sets parts out, found for a scene at `version` with the
/// flow components `objects`.
#[derive(Debug)]
pub struct Docks {
    pub(super) version: u64,
    objects: Vec<u64>,
    pub(super) docks: BTreeMap<u64, (DVec3, DVec3, DVec3)>,
    shelves: BTreeMap<u64, Vec<DVec3>>,
    /// Inside the equipment each station stands for, where it has one:
    /// where its work in hand is shown, in the machine, not at its port.
    inside: BTreeMap<u64, DVec3>,
    /// The layout: where the flow's places and the robots stand, to the
    /// centimetre, as one number — the same while only doors and arms
    /// move.
    pub(super) layout: u64,
}

/// The flow's calendar and warm-up: work and rest in turn (minutes of
/// each; no rest, no calendar), and the time at the start left out of its
/// figures, seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settings {
    pub work: f64,
    pub rest: f64,
    pub warmup: f64,
    /// For the cost: hours a year the line runs, years its equipment is
    /// written off over, and what a part brings in above its material
    /// (won); 0, the usual.
    pub hours: f64,
    pub years: f64,
    pub margin: f64,
    /// What a kilowatt-hour costs (won) and gives off (kilograms of CO₂); 0,
    /// the usual (see `figures`).
    pub tariff: f64,
    pub carbon: f64,
    /// AMR fleet tuning: load/unload time (s, 0 = default LOAD 5 s), stop
    /// service radius (m, 0 = default NEAR 4 m), low-battery return share
    /// (0 = default LOW 0.2), and dispatch policy (0 = nearest, 1 = FIFO,
    /// 2 = highest battery).
    pub amr_load: f64,
    pub amr_near: f64,
    pub amr_low: f64,
    pub amr_dispatch: u32,
}

impl Settings {
    pub fn of(v: &Value) -> Self {
        let mut s = Self::default();
        s.update(v);
        s
    }

    /// Applies any fields present in `v`, preserving existing values for omitted keys.
    pub fn update(&mut self, v: &Value) {
        let set_f = |slot: &mut f64, k: &str, hi: f64| {
            if let Some(x) = v[k].as_f64().filter(|x| x.is_finite()) {
                *slot = x.clamp(0.0, hi);
            }
        };
        set_f(&mut self.work, "work", 1.0e6);
        set_f(&mut self.rest, "rest", 1.0e6);
        set_f(&mut self.warmup, "warmup", 1.0e6);
        set_f(&mut self.hours, "hours", 1.0e6);
        set_f(&mut self.years, "years", 1.0e6);
        set_f(&mut self.margin, "margin", 1.0e9);
        set_f(&mut self.tariff, "tariff", 1.0e6);
        set_f(&mut self.carbon, "carbon", 1.0e3);
        set_f(&mut self.amr_load, "amr_load", 600.0);
        set_f(&mut self.amr_near, "amr_near", 50.0);
        set_f(&mut self.amr_low, "amr_low", 0.95);
        if let Some(d) = v["amr_dispatch"].as_f64().filter(|x| x.is_finite()) {
            self.amr_dispatch = d.round().clamp(0.0, 2.0) as u32;
        }
    }

    pub fn to_json(self) -> Value {
        json!({
            "work": self.work,
            "rest": self.rest,
            "warmup": self.warmup,
            "hours": self.hours,
            "years": self.years,
            "margin": self.margin,
            "tariff": self.tariff,
            "carbon": self.carbon,
            "amr_load": self.amr_load,
            "amr_near": self.amr_near,
            "amr_low": self.amr_low,
            "amr_dispatch": self.amr_dispatch,
        })
    }

    /// AMR load/unload seconds: as configured, or the default [`fleet::LOAD`].
    pub fn amr_load_sec(self) -> f64 {
        if self.amr_load > 0.0 {
            self.amr_load
        } else {
            fleet::LOAD
        }
    }

    /// Max distance (metres) from a flow component to its AMR stop: as configured, or [`fleet::NEAR`].
    pub fn amr_near_m(self) -> f64 {
        if self.amr_near > 0.0 {
            self.amr_near
        } else {
            fleet::NEAR
        }
    }

    /// Low-battery charge share threshold: as configured, or [`fleet::LOW`].
    pub fn amr_low_share(self) -> f64 {
        if self.amr_low > 0.0 {
            self.amr_low
        } else {
            fleet::LOW
        }
    }

    /// Hours a year, years: as set, or 4000 and 5.
    pub fn horizon(self) -> (f64, f64) {
        (
            if self.hours > 0.0 { self.hours } else { 4000.0 },
            if self.years > 0.0 { self.years } else { 5.0 },
        )
    }

    /// Won and kilograms of CO₂ a kilowatt-hour: as set, or the usual.
    pub fn power_rates(self) -> (f64, f64) {
        let or = |x: f64, usual: f64| if x > 0.0 { x } else { usual };
        (
            or(self.tariff, figures::TARIFF),
            or(self.carbon, figures::CARBON),
        )
    }

    pub fn is_default(self) -> bool {
        self == Self::default()
    }

    /// Whether `t` seconds into the flow falls in a rest.
    pub fn resting(self, t: f64) -> bool {
        if self.rest <= 0.0 || self.work <= 0.0 {
            return false;
        }
        let period = (self.work + self.rest) * 60.0;
        t.rem_euclid(period) >= self.work * 60.0
    }

    /// Seconds from `t` into the flow until work turns to rest, or rest to
    /// work: never, with no calendar.
    pub fn turns_in(self, t: f64) -> f64 {
        if self.rest <= 0.0 || self.work <= 0.0 {
            return f64::INFINITY;
        }
        let (work, period) = (self.work * 60.0, (self.work + self.rest) * 60.0);
        let at = t.rem_euclid(period);
        if at < work {
            work - at
        } else {
            period - at
        }
    }
}

/// Each piece's dock: where a carrier stops at it, by the piece.
type DockPoints = BTreeMap<u64, (DVec3, DVec3, DVec3)>;
impl Cell {
    /// The stream of random numbers for `what` at component `object`.
    fn stream(&mut self, object: u64, what: For) -> &mut Stream {
        // Never seeded, as one just reset.
        let seed = if self.seed == 0 { SEED } else { self.seed };
        self.streams
            .entry((object, what))
            .or_insert_with(|| Stream::new(seed, object, what))
    }

    /// The work station `c` does before it next breaks down, seconds.
    fn next_failure(&mut self, c: &Component) -> f64 {
        let shape = if c.props.fail_shape > 0.0 {
            c.props.fail_shape
        } else {
            1.0
        };
        chance::weibull(self.stream(c.object, For::Fail), c.props.mtbf, shape)
    }

    /// How long station `c`'s next repair takes, seconds.
    fn next_repair(&mut self, c: &Component) -> f64 {
        let (mean, cv) = (c.props.mttr, c.props.mttr_cv);
        let dist = if cv > 0.0 {
            chance::LOGNORMAL
        } else {
            chance::EXPONENTIAL
        };
        chance::draw(self.stream(c.object, For::Repair), mean, dist, mean * cv)
    }

    /// Starts the flow's random numbers again from `seed`.
    pub fn seed_flow(&mut self, seed: u64) {
        self.seed = seed;
        self.streams.clear();
    }
}

impl Cell {
    /// Starts the flow, stops it where it is, or takes its parts away. A
    /// conveyor that feeds starts one as a source does; stopped, or taken
    /// back to its start, the belts stand too.
    pub fn flow(&mut self, action: &str) -> Result<(), String> {
        let now = self.last_tick.unwrap_or(0.0);
        match action {
            "start" => {
                let fed = |c: &Component| {
                    c.kind == Kind::Source || (c.kind == Kind::Conveyor && c.props.feed > 0.0)
                };
                if !self.components.iter().any(fed) {
                    return Err(
                        "이 프로젝트에는 공정 흐름이 없습니다. 라이브러리 '공정 흐름'에서 \
                                소재 공급·공정 스테이션·배출을 놓고 다음 공정으로 이으세요"
                            .into(),
                    );
                }
                self.flow_on = true;
                self.fresh = true;
                self.belts_held = false;
                self.flow_stats.from.get_or_insert(now);
                self.flow_start.get_or_insert(now);
            }
            "stop" => {
                self.flow_on = false;
                self.belts_held = true;
                self.flow_until = None;
            }
            "reset" => {
                self.flow_on = false;
                self.belts_held = true;
                self.flow_until = None;
                let gone: Vec<u64> = self
                    .parts
                    .iter()
                    .filter(|p| p.flow.is_some())
                    .map(|p| p.uid)
                    .collect();
                self.parts.retain(|p| p.flow.is_none());
                self.removed.extend(gone);
                self.stations.clear();
                self.bags.clear();
                self.jobs.clear();
                // The AMRs, people and turntables back where they were
                // placed, charged, holding no stop.
                self.sent_home
                    .extend(std::mem::take(&mut self.rovers).into_keys());
                self.holds.clear();
                self.blocked.clear();
                self.energy.clear();
                self.charging.clear();
                self.station_doors.clear();
                self.station_door_wanted.clear();
                self.seed_flow(SEED);
                self.warmed = false;
                for orders in self.orders.values_mut() {
                    for o in orders {
                        o.released = 0;
                        o.done = 0;
                        o.finished = None;
                    }
                }
                self.flow_start = None;
                self.flow_problem = None;
                self.flow_stats = Stats::default();
            }
            other => return Err(format!("unknown flow action {other:?}")),
        }
        self.changed = true;
        Ok(())
    }

    /// Whether the flow runs.
    pub fn flow_running(&self) -> bool {
        self.flow_on
    }

    /// Seconds since the flow first started, rests and all: its calendar's
    /// clock.
    pub(super) fn flow_clock(&self) -> f64 {
        let now = self.last_tick.unwrap_or(0.0);
        self.flow_start.map_or(0.0, |f| (now - f).max(0.0))
    }

    /// Sets the target duration (seconds from the current flow clock) after
    /// which the flow stops automatically.
    pub fn set_flow_until(&mut self, duration: f64) {
        self.flow_until = Some(self.flow_clock() + duration.clamp(1.0, 86400.0 * 30.0));
        self.roles_changed = true;
        self.changed = true;
    }

    /// Whether the warm-up has ended since this was last asked: the figures
    /// begin again from here.
    pub fn take_warmed(&mut self) -> bool {
        std::mem::take(&mut self.just_warmed)
    }

    /// A product for a part source `object` puts in, drawn by its mix
    /// (A alone if it has none) — from its bag, if it draws from one
    /// (`bag`, see `Props::policy`).
    fn product_of(&mut self, object: u64, bag: bool) -> u8 {
        let mix = self.mix.get(&object).cloned().unwrap_or_default();
        let total: f64 = mix.iter().sum();
        if total <= 0.0 {
            return 0;
        }
        if bag {
            if self.bags.get(&object).is_none_or(|b| b.is_empty()) {
                // As many of each as its share of the least, shuffled.
                let least = mix
                    .iter()
                    .copied()
                    .filter(|w| *w > 0.0)
                    .fold(f64::INFINITY, f64::min);
                let mut fill: Vec<u8> = mix
                    .iter()
                    .enumerate()
                    .flat_map(|(k, w)| {
                        std::iter::repeat_n(k as u8, (w / least).round().min(100.0) as usize)
                    })
                    .collect();
                let from = self.stream(object, For::Product);
                for i in (1..fill.len()).rev() {
                    let j = ((from.uniform() * (i + 1) as f64) as usize).min(i);
                    fill.swap(i, j);
                }
                self.bags.insert(object, fill);
            }
            if let Some(p) = self.bags.get_mut(&object).and_then(|b| b.pop()) {
                return p;
            }
        }
        let mut x = self.stream(object, For::Product).uniform() * total;
        for (k, w) in mix.iter().enumerate() {
            if x < *w {
                return k as u8;
            }
            x -= w;
        }
        (mix.len() - 1) as u8
    }

    /// Station `c`'s mean time for product `product`: its own for it, or
    /// else its one time.
    fn cycle_of(&self, c: &Component, product: u8) -> f64 {
        self.cycles
            .get(&c.object)
            .and_then(|t| t.get(product as usize))
            .copied()
            .filter(|t| *t > 0.0)
            .unwrap_or(c.props.cycle)
    }

    /// Whether the cell has a process flow to run: a source.
    pub fn has_flow(&self) -> bool {
        self.components.iter().any(|c| c.kind == Kind::Source)
    }

    /// Sets where the parts of component `object` go next.
    pub fn set_flow_next(&mut self, object: u64, next: Vec<u64>) -> Result<(), String> {
        let c = self
            .components
            .iter()
            .find(|c| c.object == object && c.kind.flow())
            .ok_or("공정 흐름(공급·공정·버퍼·배출)의 역할이 아닙니다")?;
        // Links to what is no longer in the cell — equipment deleted — go:
        // they would refuse every change to this piece's links.
        let next: Vec<u64> = next
            .into_iter()
            .filter(|n| self.components.iter().any(|t| t.object == *n))
            .collect();
        if c.kind == Kind::Sink && !next.is_empty() {
            return Err("배출에서는 부품이 나가지 않습니다".into());
        }
        for n in &next {
            let ok = self
                .components
                .iter()
                .any(|t| t.object == *n && t.kind.flow() && t.kind != Kind::Source);
            if !ok || *n == object {
                return Err("다음 공정은 다른 공정·버퍼·배출이어야 합니다".into());
            }
        }
        // A link gone takes its carrier with it.
        self.carriers
            .retain(|(from, to), _| *from != object || next.contains(to));
        self.shares
            .retain(|(from, to), _| *from != object || next.contains(to));
        self.flow_next.insert(object, next);
        self.carriers_from_senders();
        self.rederive_hubs();
        self.roles_changed = true;
        self.changed = true;
        Ok(())
    }

    /// Source `object`'s recipe: the stations its parts go through, in
    /// order, sent to each by a stocker (a buffer that dispatches). None
    /// clears it.
    pub fn set_recipe(&mut self, object: u64, steps: Vec<u64>) -> Result<(), String> {
        if !self
            .components
            .iter()
            .any(|c| c.object == object && c.kind == Kind::Source)
        {
            return Err("레시피는 소재 공급에 정합니다".into());
        }
        if steps.iter().any(|n| {
            !self
                .components
                .iter()
                .any(|c| c.object == *n && c.kind == Kind::Station)
        }) {
            return Err("레시피의 단계는 공정 스테이션이어야 합니다".into());
        }
        if steps.is_empty() {
            self.recipes.remove(&object);
        } else {
            self.recipes.insert(object, steps);
        }
        self.roles_changed = true;
        self.changed = true;
        Ok(())
    }

    /// Where part `uid` goes from stocker `c` by its recipe: the station of
    /// its next step, if `c` dispatches and the recipe is not done.
    fn recipe_step(&self, c: &Component, uid: u64) -> Option<u64> {
        if c.kind != Kind::Buffer || c.props.dispatch == 0 {
            return None;
        }
        let p = &self.parts[self.part_index(uid)?];
        self.recipes.get(&p.origin)?.get(p.step as usize).copied()
    }

    /// Where on component `c` parts are set out: the middle of the top of
    /// it and all below it, and its own X and Y along the floor.
    pub(super) fn dock(doc: &Document, c: &Component) -> Option<(DVec3, DVec3, DVec3)> {
        let id = id_of(doc, c.object)?;
        let world = doc.world_transform(id);
        let along = world.matrix3.x_axis.normalize_or_zero();
        let across = world.matrix3.y_axis.normalize_or_zero();
        let all = doc
            .objects()
            .filter(|(o, _)| *o == id || is_below(doc, *o, id))
            .filter_map(|(o, _)| bounds(doc, o))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        let top = match all {
            Some((lo, hi)) => DVec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, hi.z),
            None => world.translation,
        };
        // A machine a part goes into — a lathe's chuck, a press's mould —:
        // the part there, not on its roof.
        let held = ["chuck", "mould"]
            .into_iter()
            .find_map(|w| part_named(doc, id, w))
            .and_then(|h| bounds(doc, h))
            .map(|(lo, hi)| DVec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, hi.z));
        Some((held.unwrap_or(top), along, across))
    }

    /// Each component's dock and each rack's shelf tops, for the scene at
    /// its version: the objects below each flow component found in one
    /// pass over the scene, not one for each.
    fn docks_of(
        &mut self,
        doc: &Document,
        flow: &[Component],
    ) -> (DockPoints, BTreeMap<u64, Vec<DVec3>>) {
        // The pieces, and the equipment each stands for.
        let key: Vec<u64> = flow
            .iter()
            .flat_map(|c| [c.object, self.hosts.get(&c.object).copied().unwrap_or(0)])
            .collect();
        if let Some(seen) = &self.docks_seen {
            if seen.version == doc.version() && seen.objects == key {
                return (seen.docks.clone(), seen.shelves.clone());
            }
        }
        // Each flow component by its scene object.
        let ids: BTreeMap<ObjectId, (u64, bool)> = flow
            .iter()
            .filter_map(|c| Some((id_of(doc, c.object)?, (c.object, c.kind == Kind::Buffer))))
            .collect();
        let mut all: BTreeMap<u64, (DVec3, DVec3)> = BTreeMap::new();
        let mut shelves: BTreeMap<u64, Vec<DVec3>> = BTreeMap::new();
        for (o, x) in doc.objects() {
            if ids.is_empty() {
                break;
            }
            let shelf = x.name.starts_with("shelf");
            let mut b = None;
            // It and each object above it that is a flow component's.
            let mut at = Some(o);
            for depth in 0..64 {
                let Some(a) = at else { break };
                if let Some(&(object, buffer)) = ids.get(&a) {
                    let Some(bb) = b.get_or_insert_with(|| bounds(doc, o)) else {
                        break;
                    };
                    all.entry(object)
                        .and_modify(|e| *e = (e.0.min(bb.0), e.1.max(bb.1)))
                        .or_insert(*bb);
                    if shelf && buffer && depth > 0 {
                        let (lo, hi) = *bb;
                        shelves.entry(object).or_default().push(DVec3::new(
                            (lo.x + hi.x) / 2.0,
                            (lo.y + hi.y) / 2.0,
                            hi.z,
                        ));
                    }
                }
                at = doc.object(a).and_then(|x| x.parent);
            }
        }
        for tops in shelves.values_mut() {
            tops.sort_by(|a, b| a.z.total_cmp(&b.z));
        }
        let docks: BTreeMap<u64, (DVec3, DVec3, DVec3)> = ids
            .iter()
            .map(|(id, (object, _))| {
                let world = doc.world_transform(*id);
                let along = world.matrix3.x_axis.normalize_or_zero();
                let across = world.matrix3.y_axis.normalize_or_zero();
                let top = match all.get(object) {
                    Some((lo, hi)) => DVec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, hi.z),
                    None => world.translation,
                };
                // Into a machine's chuck or mould, as `dock` has it.
                let held = ["chuck", "mould"]
                    .into_iter()
                    .find_map(|w| part_named(doc, *id, w))
                    .and_then(|h| bounds(doc, h))
                    .map(|(lo, hi)| DVec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, hi.z));
                (*object, (held.unwrap_or(top), along, across))
            })
            .collect();
        // In the middle of each station's equipment, a little off its
        // floor: a chamber's height, or half the machine's if it is low.
        let mut inside = BTreeMap::new();
        for c in flow.iter().filter(|c| c.kind == Kind::Station) {
            let Some(host) = self.hosts.get(&c.object).and_then(|h| id_of(doc, *h)) else {
                continue;
            };
            let Some((lo, hi)) = doc
                .objects()
                .filter(|(o, _)| *o == host || is_below(doc, *o, host))
                .filter_map(|(o, _)| bounds(doc, o))
                .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
            else {
                continue;
            };
            let up = ((hi.z - lo.z) * 0.5).min(0.9);
            inside.insert(
                c.object,
                DVec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, lo.z + up),
            );
        }
        let layout = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            let cm = |v: DVec3| {
                [
                    (v.x * 100.0).round() as i64,
                    (v.y * 100.0).round() as i64,
                    (v.z * 100.0).round() as i64,
                ]
            };
            for (o, d) in &docks {
                (o, cm(d.0)).hash(&mut h);
            }
            for r in kynex_model::robots(doc) {
                if let Some(id) = id_of(doc, r.root) {
                    (r.root, cm(doc.world_transform(id).translation)).hash(&mut h);
                }
            }
            h.finish()
        };
        self.docks_seen = Some(Docks {
            version: doc.version(),
            objects: key,
            docks: docks.clone(),
            shelves: shelves.clone(),
            inside,
            layout,
        });
        (docks, shelves)
    }

    /// Parts on their way to each component: moving, waiting for or riding
    /// on a carrier.
    fn coming(&self) -> BTreeMap<u64, u32> {
        let mut coming = BTreeMap::new();
        for p in &self.parts {
            if let Some(
                Place::Moving { to, .. } | Place::Waiting { to, .. } | Place::Riding { to, .. },
            ) = &p.flow
            {
                *coming.entry(*to).or_insert(0) += 1;
            }
        }
        coming
    }

    /// Whether `object` is a machine with a door made a station.
    fn door_station(&self, object: u64) -> bool {
        self.door_stations
            .as_ref()
            .is_some_and(|(_, _, d)| d.contains(&object))
    }

    /// How many parts station `t` may hold at once, as set: for a machine
    /// with a door, one unless set; never fewer than it takes for a cycle;
    /// none, if it has no such limit (only as many as may wait).
    pub(super) fn holds_of(&self, t: &Component) -> Option<u32> {
        if t.kind != Kind::Station {
            return None;
        }
        match (t.props.holds, self.door_station(t.object)) {
            (0, false) => None,
            (0, true) => Some(self.takes_of(t)),
            (n, _) => Some(n.max(self.takes_of(t))),
        }
    }

    /// The flow pieces whose links go into `object`, in order.
    pub(super) fn inputs(&self, object: u64) -> Vec<u64> {
        self.flow_next
            .iter()
            .filter(|(from, next)| **from != object && next.contains(&object))
            .map(|(from, _)| *from)
            .collect()
    }

    /// How many parts station `t` takes a cycle: one from each link into
    /// it where it assembles what meets there (`Props::join`).
    fn takes_of(&self, t: &Component) -> u32 {
        if t.props.join == 1 {
            self.inputs(t.object).len().max(1) as u32
        } else {
            t.props.takes.max(1)
        }
    }

    /// Room at `t` for a part from `from`. A station that assembles one
    /// part from each link into it keeps room for each link apart: one
    /// way's parts never fill it while it waits for another's.
    fn room_from(&self, t: &Component, from: u64, coming: &BTreeMap<u64, u32>) -> u32 {
        if t.kind != Kind::Station || t.props.join != 1 {
            return self.room(t, coming);
        }
        let n = self.inputs(t.object).len().max(1) as u32;
        let empty = Station::default();
        let s = self.stations.get(&t.object).unwrap_or(&empty);
        let holds = self.holds_of(t);
        let came = |u: &u64| {
            self.part_index(*u)
                .is_some_and(|i| self.parts[i].came == from)
        };
        let mut mine = s.queue.iter().filter(|u| came(u)).count();
        if holds.is_some() {
            mine += s
                .working
                .iter()
                .flat_map(|(_, p)| p)
                .filter(|u| came(u))
                .count();
            mine += s.out.iter().filter(|u| came(u)).count();
        }
        mine += self
            .parts
            .iter()
            .filter(|p| p.came == from)
            .filter(|p| {
                matches!(&p.flow, Some(Place::Moving { to, .. } | Place::Waiting { to, .. } | Place::Riding { to, .. }) if *to == t.object)
            })
            .count();
        let each = match holds {
            Some(h) => (h / n).max(1),
            None => t.props.capacity.max(1),
        };
        each.saturating_sub(mine as u32)
    }

    /// Room for more at component `t`: what may still come to it, with
    /// `coming` on their way to each.
    fn room(&self, t: &Component, coming: &BTreeMap<u64, u32>) -> u32 {
        if t.kind == Kind::Sink {
            return u32::MAX;
        }
        let coming = coming.get(&t.object).copied().unwrap_or(0) as usize;
        let empty = Station::default();
        let s = self.stations.get(&t.object).unwrap_or(&empty);
        // A machine — a CNC, a molder, made a station — takes one part at a
        // time into its chuck or mould: none more while one is waiting, at
        // work or done there.
        let machine = self.door_station(t.object);
        let holds = self.holds_of(t);
        if t.kind == Kind::Station {
            if let Some(holds) = holds {
                // And those done, waiting there for the robot to take out.
                let taking = self
                    .jobs
                    .iter()
                    .filter(|j| j.from == t.object && !j.gripped)
                    .count();
                let inside = s.queue.len()
                    + s.working.iter().map(|(_, p)| p.len()).sum::<usize>()
                    + s.out.len()
                    + taking;
                let left = holds.saturating_sub((inside + coming) as u32);
                if machine {
                    return left;
                }
                return left.min(
                    t.props
                        .capacity
                        .saturating_sub((s.queue.len() + coming) as u32),
                );
            }
        }
        let held = match t.kind {
            Kind::Station => s.queue.len(),
            Kind::Buffer => s.queue.len() + s.out.len(),
            // One at a time onto a belt, its start clear.
            Kind::Conveyor => {
                return self
                    .belt_room
                    .get(&t.object)
                    .copied()
                    .unwrap_or(0)
                    .saturating_sub(coming as u32)
            }
            _ => return 0,
        };
        t.props.capacity.saturating_sub((held + coming) as u32)
    }

    /// Where part `uid` is in the list: kept in the order they were made,
    /// so found by halves; else looked for one by one.
    pub(super) fn part_index(&self, uid: u64) -> Option<usize> {
        match self.parts.binary_search_by_key(&uid, |p| p.uid) {
            Ok(i) => Some(i),
            Err(_) => self.parts.iter().position(|p| p.uid == uid),
        }
    }

    /// Counts the `dt` seconds just gone by to what each station was doing
    /// over them: at rest, broken down, at work, under maintenance, holding
    /// what it cannot send on, or with nothing to work on. What waits
    /// meanwhile — a cycle on a station broken down, everything at rest — has
    /// its end put off by as long.
    pub(super) fn flow_accrue(&mut self, dt: f64, resting: bool) {
        let from = self.last_tick.unwrap_or(0.0) - dt;
        let works: Vec<(u64, bool)> = self
            .components
            .iter()
            .filter(|c| matches!(c.kind, Kind::Station | Kind::Source))
            .map(|c| (c.object, c.kind == Kind::Station))
            .collect();
        for (object, station) in works {
            let s = self.stations.entry(object).or_default();
            if resting {
                s.rested += dt;
                for end in [
                    s.working.as_mut().map(|w| &mut w.0),
                    s.setup_until.as_mut(),
                    s.down_until.as_mut(),
                    s.pm_until.as_mut(),
                ]
                .into_iter()
                .flatten()
                {
                    *end += dt;
                }
            } else if !station {
                s.fed += dt;
            } else if s.down_until.is_some() {
                s.down += dt;
                if let Some((end, _)) = s.working.as_mut() {
                    *end += dt;
                }
                if let Some(end) = s.setup_until.as_mut() {
                    *end += dt;
                }
            } else if s.working.is_some() {
                s.busy += dt;
                if s.setup_until.is_some_and(|until| until > from + EPS) {
                    s.setting += dt;
                }
                for left in [s.pm_in.as_mut(), s.fail_in.as_mut()].into_iter().flatten() {
                    *left -= dt;
                }
            } else if s.pm_until.is_some() {
                s.maint += dt;
            } else if !s.out.is_empty() {
                s.blocked += dt;
            } else {
                s.starved += dt;
            }
        }
    }

    /// Moves the flow on by `dt` seconds. Returns whether it runs, and
    /// whether anything happened: a part in, worked, moved on or out.
    ///
    /// The seconds gone by were counted before anything moved (`accrue`), to
    /// what each station was doing over them; what is due now is done. Called with steps that end
    /// where something is due (see `events`), and again with none (`dt` 0)
    /// until nothing more happens, nothing waits for the next step to be
    /// seen: a part done, sent on and the next begun, all at one moment.
    pub(super) fn flow_step(&mut self, doc: &Document, dt: f64) -> (bool, bool) {
        if !self.flow_on {
            return (false, false);
        }
        if let Some(target) = self.flow_until {
            if self.flow_clock() >= target - EPS {
                self.flow_on = false;
                self.belts_held = true;
                self.flow_until = None;
                self.roles_changed = true;
                self.changed = true;
                return (false, true);
            }
        }
        let now = self.last_tick.unwrap_or(0.0);
        let mut happened = false;
        // A station's door — a machine's, made a station — opens while a
        // robot comes to load it or take from it, and shuts once it has.
        let robot_at: Vec<u64> = self
            .jobs
            .iter()
            .filter(|j| j.by == 3 && j.amr.is_some())
            .flat_map(|j| [j.from, j.to])
            .collect();
        let all: Vec<u64> = self
            .components
            .iter()
            .filter(|c| c.kind == Kind::Station)
            .map(|c| c.object)
            .collect();
        let fresh = self
            .door_stations
            .as_ref()
            .is_some_and(|(_, s, _)| *s == all);
        if !fresh {
            let with_door = all
                .iter()
                .copied()
                .filter(|o| id_of(doc, *o).is_some_and(|id| !self.door_parts(doc, id).is_empty()))
                .collect();
            self.door_stations = Some((doc.version(), all, with_door));
        }
        let stations: Vec<(u64, bool)> = self
            .door_stations
            .as_ref()
            .map(|(_, _, d)| d.iter().map(|o| (*o, robot_at.contains(o))).collect())
            .unwrap_or_default();
        for (object, coming) in stations {
            if coming {
                self.station_door_wanted.insert(object, now);
            }
            // Open while one comes, and a little after it has gone — its arm
            // clear of the door's way —: shut between two robots one after
            // the other only to open again would flicker.
            let open = self
                .station_door_wanted
                .get(&object)
                .is_some_and(|t| now - t < 2.5);
            let was = self.station_doors.get(&object).copied().unwrap_or(0.0);
            // Over less than a second: open before the robot reaches in.
            let pace = dt / 0.8;
            let now_open = if open {
                (was + pace).min(1.0)
            } else {
                (was - pace).max(0.0)
            };
            if now_open != was {
                self.station_doors.insert(object, now_open);
                happened = true;
            }
        }
        // Warmed up: what came before is left out of its figures.
        if !self.warmed && self.flow_clock() >= self.flow_cfg.warmup - EPS {
            self.warmed = true;
            if self.flow_cfg.warmup > 0.0 {
                self.just_warmed = true;
                self.flow_stats = Stats {
                    from: Some(now),
                    ..Stats::default()
                };
                for s in self.stations.values_mut() {
                    s.busy = 0.0;
                    s.down = 0.0;
                    s.blocked = 0.0;
                    s.starved = 0.0;
                    s.setting = 0.0;
                    s.maint = 0.0;
                    s.rested = 0.0;
                    s.ideal_work = 0.0;
                    s.good = 0;
                    s.bad = 0;
                }
                happened = true;
            }
        }
        // At rest: nothing comes in, nothing is worked on; what is on its
        // way gets there; the clock of each cycle waits (`flow_accrue`).
        if self.flow_cfg.resting(self.flow_clock()) {
            let flow: Vec<Component> = self
                .components
                .iter()
                .filter(|c| c.kind.flow())
                .cloned()
                .collect();
            let (docks, _) = self.docks_of(doc, &flow);
            self.place_flow_parts(&docks, now);
            return (true, happened);
        }
        let flow: Vec<Component> = self
            .components
            .iter()
            .filter(|c| c.kind.flow())
            .cloned()
            .collect();
        let (docks, shelves) = self.docks_of(doc, &flow);
        let by_object: BTreeMap<u64, &Component> = flow.iter().map(|c| (c.object, c)).collect();
        // Each source's parts in the flow, for its kanban.
        let mut in_flow: BTreeMap<u64, u32> = BTreeMap::new();
        if flow
            .iter()
            .any(|c| c.kind == Kind::Source && c.props.kanban > 0)
        {
            for p in self.parts.iter().filter(|p| p.flow.is_some()) {
                *in_flow.entry(p.origin).or_insert(0) += 1;
            }
        }

        // Sources put parts in, while their way out has room.
        for c in flow.iter().filter(|c| c.kind == Kind::Source) {
            let Some(&(top, ..)) = docks.get(&c.object) else {
                continue;
            };
            // A kanban: no more in until one of its own has left.
            let mine = in_flow.get(&c.object).copied().unwrap_or(0);
            let pulled = c.props.kanban == 0 || mine < c.props.kanban;
            let room =
                (self.stations.get(&c.object).map_or(0, |s| s.out.len()) as u32) < c.props.capacity;
            // With orders: each released as its time comes, part by part.
            if self.orders.contains_key(&c.object) {
                let clock = self.flow_clock();
                let next = self.orders.get_mut(&c.object).and_then(|orders| {
                    orders
                        .iter_mut()
                        .enumerate()
                        .find(|(_, o)| o.at <= clock + EPS && o.released < o.qty)
                        .map(|(k, o)| (k, o.product))
                });
                if let (Some((k, product)), true, true) = (next, pulled, room) {
                    self.orders.get_mut(&c.object).unwrap()[k].released += 1;
                    self.add_part(top + DVec3::Z * RAW.1 / 2.0, false);
                    let uid = self.parts.last().expect("just added").uid;
                    let p = self.parts.last_mut().unwrap();
                    p.flow = Some(Place::At(c.object));
                    p.product = product;
                    p.origin = c.object;
                    p.look = c.props.look;
                    p.order = k as u32 + 1;
                    let s = self.stations.entry(c.object).or_default();
                    s.made += 1;
                    s.out.push(uid);
                    happened = true;
                }
                continue;
            }
            if c.props.feed <= 0.0 {
                continue;
            }
            let s = self.stations.entry(c.object).or_default();
            // The first at once, then one every feed, as drawn.
            let first = s.made == 0;
            if !pulled {
                // Held back, it waits no longer than its feed when let go.
                s.fed = s.fed.min(s.wait);
            }
            if s.fed >= s.wait - EPS && room && pulled {
                let wait = if first && s.wait == 0.0 { 0.0 } else { s.wait };
                let next = chance::draw(
                    self.stream(c.object, For::Feed),
                    c.props.feed,
                    c.props.dist,
                    c.props.spread,
                );
                let s = self.stations.entry(c.object).or_default();
                s.fed -= wait;
                s.wait = next;
                s.made += 1;
                let product = self.product_of(c.object, c.props.policy == 1);
                self.add_part(top + DVec3::Z * RAW.1 / 2.0, false);
                let uid = self.parts.last().expect("just added").uid;
                let p = self.parts.last_mut().unwrap();
                p.flow = Some(Place::At(c.object));
                p.product = product;
                p.origin = c.object;
                p.look = c.props.look;
                self.stations.entry(c.object).or_default().out.push(uid);
                happened = true;
            }
        }

        // Parts that have come where they were going.
        let arrived: Vec<(u64, u64)> = self
            .parts
            .iter()
            .filter_map(|p| match &p.flow {
                Some(Place::Moving { to, end, .. }) if now >= *end - EPS => Some((p.uid, *to)),
                _ => None,
            })
            .collect();
        for (uid, to) in arrived {
            happened = true;
            if let Some(i) = self.part_index(uid) {
                self.parts[i].rail = None;
                // It is there, not where it was last seen on its way: sent
                // on at once, it sets out from here.
                if let Some(&(top, ..)) = docks.get(&to) {
                    let half = self.parts[i].size().1 / 2.0;
                    self.parts[i].world.translation = top + DVec3::Z * half;
                }
            }
            let Some(&t) = by_object.get(&to) else {
                // Its target gone: the part goes too.
                if let Some(i) = self.part_index(uid) {
                    self.parts.remove(i);
                    self.removed.push(uid);
                }
                continue;
            };
            match t.kind {
                Kind::Sink => {
                    if let Some(i) = self.part_index(uid) {
                        let p = self.parts.remove(i);
                        self.removed.push(uid);
                        let lead = now - p.born;
                        let st = &mut self.flow_stats;
                        st.leads.add(lead);
                        st.worked += p.spent.worked;
                        st.carried += p.spent.carried;
                        let b = &mut st.by_product[(p.product as usize) % PRODUCTS.len()];
                        b.0 += 1;
                        b.1 += lead;
                        // Its order a part nearer done; done, when.
                        if p.order > 0 {
                            let clock = self.flow_clock();
                            if let Some(o) = self
                                .orders
                                .get_mut(&p.origin)
                                .and_then(|o| o.get_mut(p.order as usize - 1))
                            {
                                o.done += 1;
                                if o.done >= o.qty && o.finished.is_none() {
                                    o.finished = Some(clock);
                                }
                            }
                        }
                        self.stations.entry(to).or_default().made += 1;
                    }
                }
                Kind::Buffer => {
                    self.stations.entry(to).or_default().out.push(uid);
                    if let Some(i) = self.part_index(uid) {
                        self.parts[i].flow = Some(Place::At(to));
                    }
                }
                // Onto the belt at its start, standing, to be carried.
                Kind::Conveyor => {
                    let start = self
                        .belts(doc)
                        .into_iter()
                        .find(|b| b.object == to)
                        .map(|b| b.point(-b.length / 2.0 + RAW.0));
                    if let (Some(i), Some(start)) = (self.part_index(uid), start) {
                        let half = self.parts[i].size().1 / 2.0;
                        self.parts[i].world = DAffine3::from_translation(start + DVec3::Z * half);
                        self.parts[i].flow = Some(Place::Belt(to));
                    }
                }
                _ => {
                    self.stations.entry(to).or_default().queue.push(uid);
                    if let Some(i) = self.part_index(uid) {
                        self.parts[i].flow = Some(Place::At(to));
                    }
                }
            }
        }

        // Stations: broken down and repaired, a cycle done, the next begun.
        for c in flow.iter().filter(|c| c.kind == Kind::Station) {
            let s = self.stations.entry(c.object).or_default().clone();
            let mut s = s;
            if c.props.mtbf > 0.0 && s.fail_in.is_none() && s.down_until.is_none() {
                s.fail_in = Some(self.next_failure(c));
            }
            match s.down_until {
                // Broken down: the work waits, its end put off.
                Some(until) if now < until - EPS => {}
                Some(_) => {
                    s.down_until = None;
                    s.fail_in = Some(self.next_failure(c));
                    happened = true;
                }
                None => {
                    if s.working.is_some() && s.fail_in.is_some_and(|left| left <= EPS) {
                        s.fail_in = None;
                        let repair = self.next_repair(c);
                        s.down_until = Some(now + repair);
                        happened = true;
                    }
                }
            }
            if let Some((end, parts)) = s.working.clone().filter(|_| s.down_until.is_none()) {
                if now >= end - EPS {
                    s.working = None;
                    s.setup_until = None;
                    s.made += 1;
                    s.ideal_work += s.current_ideal;
                    // Its operator free again, where they stand.
                    s.crew = None;
                    happened = true;
                    // The first goes on as the product; the rest are in it.
                    // Scrap goes to the station's rework/reject route if set;
                    // otherwise it is discarded (and order parts are re-released).
                    let scrapped = c.props.scrap > 0.0
                        && self.stream(c.object, For::Scrap).uniform() < c.props.scrap;
                    let has_rework = self
                        .rework
                        .get(&c.object)
                        .is_some_and(|t| by_object.contains_key(t));
                    let mut made = Vec::new();
                    // Remember the primary part's identity before removal/disassembly.
                    let primary = parts.first().and_then(|u| self.part_index(*u)).map(|i| {
                        let p = &self.parts[i];
                        (p.product, p.origin, p.order, p.step, p.born, p.look)
                    });
                    // What the first is put together with, to show beside it.
                    let pair = parts
                        .get(1)
                        .and_then(|u| self.part_index(*u))
                        .map(|i| self.parts[i].product);
                    for (k, uid) in parts.iter().enumerate() {
                        let Some(i) = self.part_index(*uid) else {
                            continue;
                        };
                        if k == 0 && (!scrapped || has_rework) {
                            if pair.is_some() {
                                self.parts[i].pair = pair;
                            }
                            self.parts[i].finished = true;
                            self.parts[i].defective = scrapped;
                            // As this station makes it look, if it says.
                            if c.props.look > 0 {
                                self.parts[i].look = c.props.look;
                            }
                            made.push(*uid);
                        } else {
                            self.parts.remove(i);
                            self.removed.push(*uid);
                        }
                    }
                    if scrapped {
                        s.bad += 1;
                        self.flow_stats.scrapped += 1;
                        // A discarded order part (no rework route) is re-released
                        // so the order can finish.
                        if !has_rework {
                            if let Some((_, origin, order, _, _, _)) = primary {
                                if order > 0 {
                                    if let Some(o) = self
                                        .orders
                                        .get_mut(&origin)
                                        .and_then(|o| o.get_mut(order as usize - 1))
                                    {
                                        o.released = o.released.saturating_sub(1);
                                    }
                                }
                            }
                        }
                        self.stations.insert(c.object, s.clone());
                    } else {
                        s.good += 1;
                    }
                    // More than one out: the rest made here inherit the parent's
                    // product, origin, recipe step, and birth time.
                    let (product, origin, step, born, parent_look) = primary
                        .map(|(pr, orig, _, st, b, lk)| (pr, orig, st, b, lk))
                        .unwrap_or((0, 0, 0, now, 0));
                    for _ in (1..c.props.makes).filter(|_| !scrapped) {
                        let at = docks.get(&c.object).map_or(DVec3::ZERO, |d| d.0);
                        self.add_part(at + DVec3::Z * FINISHED.1 / 2.0, true);
                        let p = self.parts.last_mut().unwrap();
                        p.born = born;
                        p.product = product;
                        p.origin = origin;
                        p.step = step;
                        p.flow = Some(Place::At(c.object));
                        p.look = if c.props.look > 0 {
                            c.props.look
                        } else {
                            parent_look
                        };
                        made.push(p.uid);
                    }
                    s.out.extend(made);
                }
            }
            // Planned maintenance: due once it has worked so long, begun
            // when its cycle in hand is done, over after its time.
            if c.props.pm_every > 0.0 {
                match s.pm_until {
                    Some(until) if now < until - EPS => {}
                    Some(_) => {
                        s.pm_until = None;
                        s.pm_in = Some(c.props.pm_every);
                        happened = true;
                    }
                    None => {
                        let due = *s.pm_in.get_or_insert(c.props.pm_every);
                        if due <= EPS && s.working.is_none() && s.down_until.is_none() {
                            s.pm_in = None;
                            s.pm_until = Some(now + c.props.pm_time.max(0.0));
                            happened = true;
                        }
                    }
                }
            } else {
                s.pm_in = None;
                s.pm_until = None;
            }
            // The parts it would take: the first `takes` waiting; or, as an
            // assembly of the links into it, the first from each.
            let taking: Option<Vec<usize>> = if c.props.join == 1 {
                let came = |u: &u64| self.part_index(*u).map_or(0, |i| self.parts[i].came);
                let inputs = self.inputs(c.object);
                let mut at: Vec<usize> = Vec::new();
                for from in &inputs {
                    if let Some(k) = s.queue.iter().position(|u| came(u) == *from) {
                        at.push(k);
                    }
                }
                at.sort_unstable();
                (!inputs.is_empty() && at.len() == inputs.len()).then_some(at)
            } else {
                let takes = c.props.takes.max(1) as usize;
                (s.queue.len() >= takes).then(|| (0..takes).collect())
            };
            let ready = s.working.is_none()
                && s.down_until.is_none()
                && s.pm_until.is_none()
                && s.out.is_empty()
                && taking.is_some();
            // A station that needs a person works once one is at it: called
            // if none is, waited for while they walk.
            let manned = c.props.crew == 0
                || match s.crew {
                    Some(op) => self.rovers.get(&op).is_none_or(|r| r.legs.is_empty()),
                    None => {
                        if ready {
                            s.crew = self.call_operator(doc, c.object);
                            happened |= s.crew.is_some();
                        }
                        false
                    }
                };
            if ready && manned {
                let at = taking.unwrap_or_default();
                let parts: Vec<u64> = at.iter().map(|k| s.queue[*k]).collect();
                for k in at.iter().rev() {
                    s.queue.remove(*k);
                }
                // Its time for this product, and a change-over if it is
                // another than the last.
                let product = parts
                    .first()
                    .and_then(|u| self.part_index(*u))
                    .map_or(0, |i| self.parts[i].product);
                let mean = self.cycle_of(c, product);
                let mut cycle = chance::draw(
                    self.stream(c.object, For::Cycle),
                    mean,
                    c.props.dist,
                    c.props.spread,
                );
                let changing = s.last.is_some_and(|l| l != product) && c.props.setup > 0.0;
                if changing {
                    cycle += c.props.setup;
                    s.setup_until = Some(now + c.props.setup);
                } else {
                    s.setup_until = None;
                }
                s.last = Some(product);
                s.current_ideal = mean;
                s.working = Some((now + cycle, parts));
                s.length = cycle;
                happened = true;
            }
            self.stations.insert(c.object, s);
        }

        // Each belt of the flow: room for one more at its start; and the part
        // at its end, if it is the flow's, out to the conveyor's next.
        let had_room = std::mem::take(&mut self.belt_room);
        for b in self.belts(doc) {
            if !flow.iter().any(|c| c.object == b.object) {
                continue;
            }
            // Clear where a part is put on: at its start, or a little in
            // from it, by a robot (`fleet::belt_drop`).
            let start = (-b.length / 2.0 + RAW.0).max(super::fleet::belt_drop(&b));
            let on: Vec<(f64, f64)> = self
                .parts
                .iter()
                .filter(|p| p.held.is_none() && matches!(p.flow, None | Some(Place::Belt(_))))
                .filter_map(|p| b.along_of(p).map(|x| (x, belt_gap(p.look, b.length))))
                .collect();
            let clear = !on
                .iter()
                .any(|(x, g)| *x < start + *g - super::events::HAIR);
            let gap = on
                .iter()
                .map(|(_, g)| *g)
                .fold(2.0 * RAW.0 + 0.005, f64::max);
            let most = ((b.length - 2.0 * RAW.0) / gap).floor().max(1.0) as usize;
            self.belt_room
                .insert(b.object, u32::from(clear && on.len() < most));
            if let Some(i) = b.at_end(&self.parts) {
                if matches!(self.parts[i].flow, Some(Place::Belt(c)) if c == b.object) {
                    let uid = self.parts[i].uid;
                    let s = self.stations.entry(b.object).or_default();
                    if !s.out.contains(&uid) {
                        s.out.push(uid);
                        happened = true;
                    }
                }
            }
        }
        // A belt's start come clear: those waiting for it are looked at.
        happened |= self.belt_room != had_room;

        // What is done goes on, to the first of its next with room.
        let mut coming = self.coming();
        for c in flow.iter().filter(|c| c.kind != Kind::Sink) {
            let next: Vec<&Component> = self
                .flow_next
                .get(&c.object)
                .into_iter()
                .flatten()
                .filter_map(|n| by_object.get(n).copied())
                .collect();
            let stocker = c.kind == Kind::Buffer && c.props.dispatch == 1;
            let has_rework = self
                .rework
                .get(&c.object)
                .is_some_and(|t| by_object.contains_key(t));
            if next.is_empty() && !stocker && !has_rework {
                continue;
            }
            loop {
                let s = self.stations.entry(c.object).or_default();
                // A buffer last in first out gives its newest; a stocker
                // whichever of its parts has somewhere to go, the oldest
                // first — not all held up behind one whose tool is full.
                let order: Vec<usize> = if stocker {
                    (0..s.out.len()).collect()
                } else if c.kind == Kind::Buffer && c.props.policy == 1 {
                    s.out.len().checked_sub(1).into_iter().collect()
                } else {
                    (0..s.out.len().min(1)).collect()
                };
                let out = s.out.clone();
                let turn = s.turn;
                let mut chosen = None;
                for pick_at in order {
                    let uid = out[pick_at];
                    let defective = self
                        .part_index(uid)
                        .is_some_and(|i| self.parts[i].defective);
                    let rework_to = defective
                        .then(|| {
                            self.rework
                                .get(&c.object)
                                .and_then(|t| by_object.get(t).copied())
                        })
                        .flatten();
                    // Defective part with rework route goes there; else by
                    // stocker recipe; else along normal links.
                    let by_recipe = if rework_to.is_some() {
                        None
                    } else {
                        self.recipe_step(c, uid)
                    };
                    let next: Vec<&Component> = match (rework_to, by_recipe) {
                        (Some(t), _) => vec![t],
                        (None, Some(t)) => by_object.get(&t).copied().into_iter().collect(),
                        (None, None) => next.clone(),
                    };
                    if next.is_empty() {
                        continue;
                    }
                    let product = self.part_index(uid).map_or(0, |i| self.parts[i].product);
                    // A link that takes certain products takes no others.
                    let takes = |t: &Component| {
                        rework_to.is_some()
                            || by_recipe.is_some()
                            || self
                                .routes
                                .get(&(c.object, t.object))
                                .is_none_or(|p| p.contains(&product))
                    };
                    let open: Vec<usize> = (0..next.len())
                        .map(|k| (turn + k) % next.len())
                        .filter(|k| {
                            takes(next[*k]) && self.room_from(next[*k], c.object, &coming) > 0
                        })
                        .collect();
                    // By share: the link furthest behind its share, waited
                    // for while it has no room — the split held to, as a
                    // fraction of parts that must go that way would be.
                    let share = |t: u64| self.shares.get(&(c.object, t)).copied().unwrap_or(1.0);
                    let due = (c.props.rule == 3 && by_recipe.is_none())
                        .then(|| {
                            let sent = &self.stations.get(&c.object)?.sent;
                            (0..next.len())
                                .filter(|k| takes(next[*k]) && share(next[*k].object) > 0.0)
                                .min_by(|a, b| {
                                    let behind = |k: usize| {
                                        let t = next[k].object;
                                        (sent.get(&t).copied().unwrap_or(0) as f64 + 1.0) / share(t)
                                    };
                                    behind(*a).total_cmp(&behind(*b)).then(a.cmp(b))
                                })
                        })
                        .flatten();
                    let pick = match c.props.rule {
                        3 if by_recipe.is_none() => due.filter(|k| open.contains(k)),
                        // The one with the fewest waiting and coming.
                        1 => open
                            .iter()
                            .copied()
                            .max_by_key(|k| self.room(next[*k], &coming)),
                        // Any of them, as it falls.
                        2 if !open.is_empty() => {
                            let r = self.stream(c.object, For::Way).uniform();
                            Some(open[((r * open.len() as f64) as usize).min(open.len() - 1)])
                        }
                        _ => open.first().copied(),
                    };
                    if let Some(k) = pick {
                        chosen = Some((pick_at, uid, next[k], k, by_recipe.is_some()));
                        break;
                    }
                }
                let Some((pick_at, uid, target, k, by_recipe)) = chosen else {
                    break;
                };
                let s = self.stations.entry(c.object).or_default();
                s.out.remove(pick_at);
                if !by_recipe {
                    s.turn = k + 1;
                    *s.sent.entry(target.object).or_insert(0) += 1;
                }
                let Some(i) = self.part_index(uid) else {
                    continue;
                };
                self.parts[i].came = c.object;
                if by_recipe {
                    self.parts[i].step += 1;
                }
                happened = true;
                *coming.entry(target.object).or_insert(0) += 1;
                // By AMR, by hand or by robot, as the link says: it waits
                // here for one.
                let carrier = self.carrier(c.object, target.object);
                if carrier.by > 0 {
                    self.parts[i].flow = Some(Place::Waiting {
                        at: c.object,
                        to: target.object,
                    });
                    self.jobs.push(super::fleet::Job {
                        part: uid,
                        from: c.object,
                        to: target.object,
                        amr: None,
                        phase: super::fleet::Phase::Waiting,
                        by: carrier.by,
                        // Through an AMR drawn in the picture: the fleet's,
                        // any AMR free; named on the link, that one.
                        robot: carrier.robot.filter(|_| {
                            !(carrier.by == 1 && self.is_derived(c.object, target.object))
                        }),
                        gripped: false,
                        handoff: carrier.then,
                        docked: None,
                        since: self.last_tick.unwrap_or(0.0),
                    });
                    continue;
                }
                let from = self.parts[i].world.translation;
                let to = docks.get(&target.object).map_or(from, |d| d.0);
                // Off a belt's end: handed over at a walk, not at the belt's
                // own pace.
                let speed = if c.kind == Kind::Conveyor {
                    1.0
                } else {
                    c.props.speed
                };
                // Into a stocker with a crane, or out of it to its recipe's
                // next tool: across onto its rail, along it and across off
                // it. Sent on once the recipe is done, out of the bay: not
                // by the crane.
                let on_rail = |s: &Component| s.kind == Kind::Buffer && s.props.rail > 0;
                let crane = if on_rail(target) {
                    Some(target)
                } else if on_rail(c) && by_recipe {
                    Some(c)
                } else {
                    None
                };
                let rail = crane.and_then(|s| {
                    let &(on, along, _) = docks.get(&s.object)?;
                    // By overhead hoist: straight up to its rail, along it
                    // and straight down; its way marked +Z.
                    if s.props.rail == 2 {
                        let up = |p: DVec3| DVec3::new(p.x, p.y, super::HOIST_RIDE);
                        return Some([up(from), up(to), DVec3::Z]);
                    }
                    let onto = |p: DVec3| {
                        let q = on + along * (p - on).dot(along);
                        DVec3::new(q.x, q.y, p.z)
                    };
                    Some([onto(from), onto(to), along])
                });
                let length = match rail {
                    Some([a, b, _]) => from.distance(a) + a.distance(b) + b.distance(to),
                    None => from.distance(to),
                };
                let seconds = length / speed.max(0.01);
                self.parts[i].rail = rail;
                self.parts[i].flow = Some(Place::Moving {
                    from,
                    to: target.object,
                    start: now,
                    end: now + seconds,
                });
            }
        }

        happened |= self.carry_on(doc, now);
        // The series: every so often, more seldom as the run grows long.
        let from = self.flow_stats.from.unwrap_or(now);
        let t = now - from;
        let every = (t / 400.0).max(5.0);
        if t >= self.flow_stats.sampled + every || self.flow_stats.series.is_empty() {
            let wip = self.parts.iter().filter(|p| p.flow.is_some()).count() as f64;
            let sunk = self.flow_stats.leads.n as f64;
            self.flow_stats.series.push([t, wip, sunk]);
            self.flow_stats.sampled = t;
            if self.flow_stats.series.len() > 1000 {
                let kept: Vec<[f64; 3]> =
                    self.flow_stats.series.iter().step_by(2).copied().collect();
                self.flow_stats.series = kept;
            }
        }
        // A rack's shelves, where it has any: its parts set out on them.
        self.shelf_tops = shelves;
        self.place_flow_parts(&docks, now);
        self.changed |= happened;
        (true, happened)
    }

    /// Each part of the flow where it now is: set out on the top of its
    /// component — worked on, then done, then waiting — or on its way.
    fn place_flow_parts(&mut self, docks: &BTreeMap<u64, (DVec3, DVec3, DVec3)>, now: f64) {
        let mut spots: HashMap<u64, DVec3> = HashMap::with_capacity(self.parts.len());
        // What stands at each place of the flow, and how much it holds.
        let kinds: BTreeMap<u64, (Kind, usize)> = self
            .components
            .iter()
            .filter(|c| c.kind.flow())
            .map(|c| (c.object, (c.kind, c.props.capacity as usize)))
            .collect();
        let blocks: HashSet<u64> = self
            .parts
            .iter()
            .filter(|p| matches!(p.look, BLOCK | BLOCKS))
            .map(|p| p.uid)
            .collect();
        // Parts of a look — car bodies, glass, panels — too big to set out
        // in rows on a table: in line at a station, the one worked on at it
        // and the others behind; in lanes in a store; as far apart as the
        // biggest of them needs. Each faces the way its station does.
        let cars: HashMap<u64, (f64, f64, (f64, usize))> = self
            .parts
            .iter()
            .filter(|p| p.look > 0)
            .map(|p| {
                let look = (p.look as usize).min(LOOK_PITCH.len() - 1);
                (
                    p.uid,
                    (LOOK_PITCH[look].0, LOOK_PITCH[look].1, LOOK_STACK[look]),
                )
            })
            .collect();
        let mut facing: HashMap<u64, f64> = HashMap::new();
        // Where each station's work in hand is shown in its equipment.
        let inside = self
            .docks_seen
            .as_ref()
            .map(|d| d.inside.clone())
            .unwrap_or_default();
        // Those waiting at each for a carrier.
        let mut waiting_at: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        // A robot's part not yet in its gripper stays exactly where it is —
        // the robot was sent there —, and the others are set out around it,
        // not onto its place (see below).
        let ungripped: Vec<u64> = self
            .jobs
            .iter()
            .filter(|j| {
                j.by == 3
                    && j.amr.is_some()
                    && !j.gripped
                    && (j.docked.is_none() || j.handoff.is_some())
            })
            .map(|j| j.part)
            .collect();
        for j in self.jobs.iter().filter(|j| ungripped.contains(&j.part)) {
            waiting_at.entry(j.from).or_default().push(j.part);
        }
        // Places given out this time, for those that have gone to give up
        // theirs.
        let mut placed: HashSet<u64> = HashSet::new();
        for p in &self.parts {
            if let Some(Place::Waiting { at, .. }) = &p.flow {
                waiting_at.entry(*at).or_default().push(p.uid);
            }
        }
        for (object, s) in &self.stations {
            let Some(&(top, along, across)) = docks.get(object) else {
                continue;
            };
            // A belt's parts stay where the belt brought them: one waiting
            // at its end for a robot or an AMR is taken from there.
            let Some(&(kind, holds)) = kinds.get(object) else {
                continue;
            };
            if kind == Kind::Conveyor {
                continue;
            }
            // The work in hand inside its equipment, side by side; the
            // rest at its port as ever.
            let within = inside.get(object);
            if let (Some(at), Some((_, work))) = (within, &s.working) {
                let yaw = along.y.atan2(along.x);
                let n = work.len() as f64;
                for (k, uid) in work.iter().enumerate() {
                    let pitch = cars.get(uid).map_or(PITCH, |c| c.0.max(PITCH));
                    spots.insert(*uid, *at + along * (k as f64 - (n - 1.0) / 2.0) * pitch);
                    facing.insert(*uid, yaw);
                    placed.insert(*uid);
                }
            }
            let order = s
                .working
                .iter()
                .filter(|_| within.is_none())
                .flat_map(|(_, p)| p.iter())
                .chain(s.out.iter())
                .chain(s.queue.iter());
            // And those waiting here for an AMR.
            let order = order.chain(waiting_at.get(object).into_iter().flatten());
            let shelves = self.shelf_tops.get(object);
            let store = kind == Kind::Buffer;
            let order: Vec<u64> = order.copied().collect();
            let (pitch, lanes, (stack, high)) = order.iter().filter_map(|u| cars.get(u)).fold(
                (0.0_f64, 0.0_f64, (0.0_f64, 1_usize)),
                |a, b| {
                    let stack = if b.2 .0 > a.2 .0 { b.2 } else { a.2 };
                    (a.0.max(b.0), a.1.max(b.1), stack)
                },
            );
            if pitch > 0.0 {
                let yaw = along.y.atan2(along.x);
                for (k, uid) in order.iter().enumerate() {
                    let at = if store && stack > 0.0 {
                        // Stacked, so many high, the stacks in a row.
                        let (col, level) = ((k / high) as f64, (k % high) as f64);
                        top + along * col * pitch + DVec3::Z * level * stack
                    } else if store {
                        let (col, lane) = ((k % 4) as f64 - 1.5, (k / 4) as f64);
                        top + along * col * pitch + across * lane * lanes
                    } else {
                        top - along * k as f64 * pitch
                    };
                    spots.insert(*uid, at);
                    facing.insert(*uid, yaw);
                }
                continue;
            }
            // Each part in the place it was given when it came — the lowest
            // free one —, kept until it goes: one taken away leaves a gap
            // the next to come fills, the others not moving up.
            let mut used: std::collections::BTreeSet<usize> = order
                .iter()
                .filter_map(|u| self.slots.get(u).filter(|s| s.0 == *object).map(|s| s.1))
                .collect();
            // Blocks further apart than parts, two put together fitting.
            let pitch = if order.iter().any(|u| blocks.contains(u)) {
                BLOCK_PITCH
            } else {
                PITCH
            };
            for uid in &order {
                let k = match self.slots.get(uid) {
                    Some(&(o, k)) if o == *object => k,
                    _ => {
                        let k = (0..).find(|k| !used.contains(k)).unwrap_or(0);
                        used.insert(k);
                        self.slots.insert(*uid, (*object, k));
                        k
                    }
                };
                placed.insert(*uid);
                // On a rack: ten to a shelf, the lowest first — more, in
                // closer rows, if it holds more than ten a shelf, each still
                // in a place of its own; else rows of five across the top,
                // from its middle.
                let (level, i, rows) = match shelves {
                    Some(tops) => {
                        let per = (holds.div_ceil(tops.len())).max(10);
                        (
                            Some(tops[(k / per).min(tops.len() - 1)]),
                            k % per,
                            per.div_ceil(5),
                        )
                    }
                    None => (None, k, 2),
                };
                let (col, row) = ((i % 5) as f64 - 2.0, (i / 5) as f64);
                let base = level.unwrap_or(top);
                let deep = if rows > 2 {
                    pitch / (rows - 1) as f64
                } else {
                    pitch
                };
                spots.insert(*uid, base + along * col * pitch + across * row * deep);
            }
        }
        // A part no longer set out on a table gives up its place.
        self.slots.retain(|u, _| placed.contains(u));
        for p in &mut self.parts {
            let half = p.size().1 / 2.0;
            // A robot's part not yet gripped: where it waited, as above.
            if ungripped.contains(&p.uid) && p.held.is_none() {
                if let Some(spot) = spots.get(&p.uid) {
                    let turn = DQuat::from_rotation_z(facing.get(&p.uid).copied().unwrap_or(0.0));
                    p.world = DAffine3::from_rotation_translation(turn, *spot + DVec3::Z * half);
                }
                continue;
            }
            match &p.flow {
                Some(Place::At(_) | Place::Waiting { .. }) => {
                    if let Some(spot) = spots.get(&p.uid) {
                        let turn =
                            DQuat::from_rotation_z(facing.get(&p.uid).copied().unwrap_or(0.0));
                        p.world =
                            DAffine3::from_rotation_translation(turn, *spot + DVec3::Z * half);
                    }
                }
                Some(Place::Moving {
                    from,
                    to,
                    start,
                    end,
                }) => {
                    let target = docks.get(to).map_or(*from, |d| d.0 + DVec3::Z * half);
                    let t = if end > start {
                        ((now - start) / (end - start)).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    // By a stocker's crane: along its path at an even pace,
                    // facing the rail's way.
                    if let Some([a, b, along]) = p.rail {
                        let overhead = along.z > 0.5;
                        let (a, b) = if overhead {
                            (a, b)
                        } else {
                            (DVec3::new(a.x, a.y, from.z), DVec3::new(b.x, b.y, target.z))
                        };
                        let legs = [(*from, a), (a, b), (b, target)];
                        let total: f64 = legs.iter().map(|(u, v)| u.distance(*v)).sum();
                        let mut left = t * total;
                        let mut at = target;
                        for (u, v) in legs {
                            let l = u.distance(v);
                            if left <= l {
                                at = if l > 1e-9 { u.lerp(v, left / l) } else { u };
                                break;
                            }
                            left -= l;
                        }
                        let way = if overhead { b - a } else { along };
                        let turn = if way.truncate().length() > 1e-6 {
                            DQuat::from_rotation_z(way.y.atan2(way.x))
                        } else {
                            DQuat::IDENTITY
                        };
                        p.world = DAffine3::from_rotation_translation(turn, at);
                        continue;
                    }
                    // A car faces the way it goes.
                    let way = target - *from;
                    let turn = if p.look > 0 && way.truncate().length() > 1e-6 {
                        DQuat::from_rotation_z(way.y.atan2(way.x))
                    } else {
                        DQuat::IDENTITY
                    };
                    // A sheet, a cassette or a FOUP goes overhead, lifted and
                    // set down again.
                    let lift = if matches!(p.look, 4 | 7 | 8) && way.truncate().length() > 2.0 {
                        DVec3::Z * LIFT * (std::f64::consts::PI * t).sin()
                    } else {
                        DVec3::ZERO
                    };
                    p.world =
                        DAffine3::from_rotation_translation(turn, from.lerp(target, t) + lift);
                }
                // Where its AMR is: placed by `carry_on`; on a belt, by it.
                Some(Place::Riding { .. } | Place::Belt(_)) | None => {}
            }
        }
    }

    /// What each station is doing, for the timeline.
    pub(super) fn flow_activities(&self) -> Vec<(u64, String, &'static str)> {
        let now = self.last_tick.unwrap_or(0.0);
        self.components
            .iter()
            .filter(|c| c.kind == Kind::Station)
            .map(|c| {
                let s = self.stations.get(&c.object);
                let resting = self.flow_on && self.flow_cfg.resting(self.flow_clock());
                let activity = match s {
                    _ if resting => "rest",
                    Some(s) if s.down_until.is_some() => "down",
                    Some(s) if s.pm_until.is_some() => "maint",
                    Some(s)
                        if s.working.is_some()
                            && s.setup_until.is_some_and(|until| now < until) =>
                    {
                        "setup"
                    }
                    Some(s) if s.working.is_some() => "cut",
                    Some(s) if !s.out.is_empty() => "blocked",
                    _ => "idle",
                };
                (c.object, c.name.clone(), activity)
            })
            .collect()
    }

    /// Component `c` of the flow, for the page.
    pub(super) fn flow_json(&self, doc: &Document, c: &Component) -> Value {
        let s = self.stations.get(&c.object).cloned().unwrap_or_default();
        let now = self.last_tick.unwrap_or(0.0);
        json!({
            // The links drawn; and those a robot in the picture carries.
            "next": self.flow_next.get(&c.object).map(|n| n.iter().filter(|t| !self.is_derived(c.object, **t)).map(u64::to_string).collect::<Vec<_>>()).unwrap_or_default(),
            "rework": self.rework.get(&c.object).map(u64::to_string),
            "derived": self.flow_next.get(&c.object).map(|n| n.iter().filter(|t| self.is_derived(c.object, **t)).map(u64::to_string).collect::<Vec<_>>()).unwrap_or_default(),
            "at": self
                .docks_seen
                .as_ref()
                .filter(|d| d.version == doc.version())
                .and_then(|d| d.docks.get(&c.object).copied())
                .or_else(|| Self::dock(doc, c))
                .map(|d| [d.0.x, d.0.y, d.0.z]),
            "queue": s.queue.len(),
            // Sent on, but still standing here for an AMR, a person or a
            // robot to take: on it still, as one looking at it sees.
            "waiting": self.jobs.iter().filter(|j| j.from == c.object && j.part != 0 && j.amr.is_none() && j.docked.is_none()).count()
                + self.jobs.iter().filter(|j| j.from == c.object && j.by == 3 && j.amr.is_some() && !j.gripped).count(),
            "out": s.out.len(),
            "working": s.working.is_some(),
            "setup": s.working.is_some() && s.setup_until.is_some_and(|until| now < until),
            "state": if self.flow_on && self.flow_cfg.resting(self.flow_clock()) {
                "rest"
            } else if s.down_until.is_some() {
                "down"
            } else if s.pm_until.is_some() {
                "maint"
            } else if s.working.is_some() && s.setup_until.is_some_and(|until| now < until) {
                "setup"
            } else if s.working.is_some() {
                "working"
            } else if !s.out.is_empty() {
                "blocked"
            } else if self.flow_stats.from.is_some() {
                "starved"
            } else {
                "idle"
            },
            // In it now — waiting, at work and done —, and the most it may
            // hold at once.
            "inside": s.queue.len() + s.working.as_ref().map_or(0, |(_, p)| p.len()) + s.out.len(),
            "holds": self.holds_of(c),
            "left": s.working.as_ref().map(|(end, _)| (end - now).max(0.0)),
            // How far the work in hand has got, 0 to 1.
            "progress": s.working.as_ref().map(|(end, _)| {
                if s.length > 0.0 {
                    (1.0 - (end - now) / s.length).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            }),
            "made": s.made,
            "down": s.down_until.is_some(),
            "maint": s.pm_until.is_some(),
            // How parts go along each of its links: by what, which robot,
            // where that robot stands, and whether it reaches.
            "carriers": self
                .carriers
                .iter()
                .filter(|((from, _), _)| *from == c.object)
                .map(|((_, to), k)| json!({
                    "to": to.to_string(),
                    "by": k.by,
                    "robot": k.robot.map(|r| r.to_string()),
                    "via": k.robot.and_then(|r| id_of(doc, r)).map(|id| {
                        let p = doc.world_transform(id).translation;
                        [p.x, p.y, p.z]
                    }),
                    "reach": self.link_reach.get(&(c.object, *to)).cloned().flatten(),
                }))
                .collect::<Vec<_>>(),
            // No robot can bring it parts now, and why.
            "unreachable": self.unreachable_to(c.object),
            "mix": self.mix.get(&c.object),
            "orders": self.orders.get(&c.object).map(Vec::len),
            "cycles": self.cycles.get(&c.object),
            "routes": self
                .routes
                .iter()
                .filter(|((from, _), _)| *from == c.object)
                .map(|((_, to), p)| (to.to_string(), json!(p)))
                .collect::<serde_json::Map<_, _>>(),
            "shares": self
                .shares
                .iter()
                .filter(|((from, _), _)| *from == c.object)
                .map(|((_, to), w)| (to.to_string(), json!(w)))
                .collect::<serde_json::Map<_, _>>(),
            "oee": (c.kind == Kind::Station).then(|| self.oee(c)),
        })
    }

    /// What the equipment placed cost (the library's), set by the view.
    pub fn set_investment(&mut self, investment: f64) {
        if (self.investment - investment).abs() > 1e-9 {
            self.investment = investment;
            self.changed = true;
        }
    }

    /// The cost of the line as it ran: what was invested; its write-off and
    /// its operators' wages and its power an hour; what a part costs at the rate it came
    /// out; and, with what a part brings in, the years to pay it back.
    pub fn cost(&self) -> Value {
        let (hours, years) = self.flow_cfg.horizon();
        let wages: f64 = self
            .components
            .iter()
            .filter(|c| c.kind == Kind::Operator)
            .map(|c| c.props.wage)
            .sum();
        let write_off = self.investment * 10000.0 / (hours * years);
        let st = &self.flow_stats;
        let an_hour = |x: f64| {
            if st.ran > 0.0 {
                x / st.ran * 3600.0
            } else {
                0.0
            }
        };
        let power = an_hour(st.kwh.values().sum::<f64>()) * self.flow_cfg.power_rates().0;
        let per_hour = write_off + wages + power;
        let rate = an_hour(st.leads.n as f64);
        let earned = self.flow_cfg.margin * rate - wages - power;
        json!({
            "investment": self.investment,
            "write_off": write_off,
            "wages": wages,
            "power": power,
            "per_hour": per_hour,
            "per_part": (rate > 0.0).then(|| per_hour / rate),
            "payback": (self.flow_cfg.margin > 0.0 && earned > 0.0 && self.investment > 0.0)
                .then(|| self.investment * 10000.0 / (earned * hours)),
            "hours": hours,
            "years": years,
            "margin": self.flow_cfg.margin,
        })
    }

    /// The orders: how many, done, done by their due time, and how late
    /// those that were not, on average (seconds).
    fn orders_summary(&self) -> Value {
        let all: Vec<&Order> = self.orders.values().flatten().collect();
        if all.is_empty() {
            return Value::Null;
        }
        let done: Vec<&&Order> = all.iter().filter(|o| o.finished.is_some()).collect();
        let late: Vec<f64> = done
            .iter()
            .filter(|o| o.due > 0.0)
            .map(|o| o.finished.unwrap() - o.due)
            .filter(|l| *l > 0.0)
            .collect();
        json!({
            "total": all.len(),
            "released": all.iter().filter(|o| o.released > 0).count(),
            "done": done.len(),
            "on_time": done.len() - late.len(),
            "late_mean": (!late.is_empty()).then(|| late.iter().sum::<f64>() / late.len() as f64),
        })
    }

    /// Station `c`'s OEE since the flow started: availability (the time it
    /// was not broken down), performance (its mean cycle over the time it
    /// could work, for each part made) and quality (good of all made).
    pub(super) fn oee(&self, c: &Component) -> Value {
        let s = self.stations.get(&c.object).cloned().unwrap_or_default();
        let planned = (self.flow_stats.ran - s.rested - s.maint).max(0.0);
        let run = (planned - s.down).max(0.0);
        let made = s.good + s.bad;
        let a = if planned > 0.0 { run / planned } else { 0.0 };
        let ideal = if s.ideal_work > 0.0 {
            s.ideal_work
        } else {
            made as f64 * c.props.cycle
        };
        let p = if run > 0.0 {
            (ideal / run).min(1.0)
        } else {
            0.0
        };
        let q = if made > 0 {
            s.good as f64 / made as f64
        } else {
            0.0
        };
        // And the shares of the planned time it worked and was down: what
        // makes it the bottleneck.
        let share = |x: f64| {
            if planned > 0.0 {
                (x / planned).min(1.0)
            } else {
                0.0
            }
        };
        json!({
            "availability": a,
            "performance": p,
            "quality": q,
            "oee": a * p * q,
            "good": s.good,
            "bad": s.bad,
            "busy": share(s.busy),
            "setup": share(s.setting),
            "down": share(s.down),
            "blocked": share(s.blocked),
            "starved": share(s.starved),
            "maint": s.maint,
        })
    }

    /// The flow as a whole: running or not, what reached the sinks.
    pub fn flow_summary(&self) -> Value {
        let st = &self.flow_stats;
        let (elapsed, sunk) = (st.ran, st.leads.n);
        let mut v = json!({
            "on": self.flow_on,
            // Run since the last reset: its figures are there to show.
            "started": st.from.is_some(),
            "elapsed": elapsed,
            "clock": self.flow_clock(),
            "until": self.flow_until,
            "sunk": sunk,
            "per_hour": if elapsed > 0.0 { sunk as f64 / elapsed * 3600.0 } else { 0.0 },
            "lead_mean": st.leads.mean(),
            "lead_min": (sunk > 0).then_some(st.leads.least),
            "lead_max": (sunk > 0).then_some(st.leads.most),
            "wip": self.parts.iter().filter(|p| p.flow.is_some()).count(),
            "carrying": self.jobs.len(),
            "scrapped": st.scrapped,
            "products": st
                .by_product
                .iter()
                .enumerate()
                .filter(|(_, b)| b.0 > 0)
                .map(|(k, b)| json!({ "product": PRODUCTS[k], "sunk": b.0, "lead_mean": b.1 / b.0 as f64 }))
                .collect::<Vec<_>>(),
            "settings": self.flow_cfg.to_json(),
            "series": st.series,
            "orders": self.orders_summary(),
            "cost": self.cost(),
            "resting": self.flow_on && self.flow_cfg.resting(self.flow_clock()),
            "warming": self.flow_on && !self.warmed && self.flow_cfg.warmup > 0.0,
            "stations": self
                .components
                .iter()
                .filter(|c| c.kind == Kind::Station)
                .map(|c| {
                    let mut v = self.oee(c);
                    v["name"] = json!(c.name);
                    v
                })
                .collect::<Vec<_>>(),
            "problem": self.flow_problem,
        });
        // Added here: `json!` is as long above as it goes.
        v["wip_mean"] = json!((elapsed > 0.0).then(|| st.wip_time / elapsed));
        v["wip_most"] = json!(st.wip_most);
        v["lead"] = self.leads_json();
        v["held"] = self.held_json();
        v["power"] = self.power_json();
        v
    }
}

#[cfg(test)]
mod tests;
