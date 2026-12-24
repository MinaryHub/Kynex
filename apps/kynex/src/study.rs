//! Studies of a cell: questions one run does not answer.
//!
//! - How long it takes to settle, so that what it does while filling up is
//!   left out of its figures ([`warmup`]).
//! - How many runs its figures need to be sure of ([`until_sure`]).
//! - Whether one variant is really better than another, or was luckier
//!   ([`versus`]).
//! - Which setting is worth changing ([`sensitivity`]).
//! - Which settings together are best ([`optimise`]).
//!
//! All compare runs with the same seeds: each thing that varies draws the
//! same times in both (see `cell::chance`), so the difference between them is
//! the change's, not chance's, and shows in far fewer runs.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use kreate_scene::Document;
use rayon::prelude::*;
use serde_json::{json, Value};

use crate::cell::chance::{For, Stream};
use crate::scenario::{self, mean_ci, simulate_seeded, simulate_whole, summarise};

/// How far a study is, in runs, for those waiting; and whether they still
/// are.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub of: AtomicUsize,
    pub stop: AtomicBool,
}

impl Progress {
    fn more(&self, runs: usize) {
        self.of.fetch_add(runs, Ordering::Relaxed);
    }

    fn one_done(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    fn stopped(&self) -> Result<(), String> {
        if self.stop.load(Ordering::Relaxed) {
            Err("분석을 멈췄습니다".into())
        } else {
            Ok(())
        }
    }
}

/// `base` with component `object`'s setting `prop` at `value`. A station
/// with a time of its own for each product has them all changed as much as
/// its one.
pub fn with_setting(base: &Value, object: &str, prop: &str, value: f64) -> Value {
    let mut s = base.clone();
    for r in s["cell"].as_array_mut().into_iter().flatten() {
        if r["object"] != object {
            continue;
        }
        let was = r["props"][prop].as_f64().unwrap_or(0.0);
        if prop == "cycle" && was > 0.0 {
            for t in r["cycles"].as_array_mut().into_iter().flatten() {
                if let Some(x) = t.as_f64() {
                    *t = json!(x * value / was);
                }
            }
        }
        r["props"][prop] = json!(value);
    }
    s
}

/// Runs each of `points` with each of the seeds 1 to `reps`, side by side.
/// By point, its runs.
pub fn run_all(
    session: &Document,
    points: &[Value],
    seconds: f64,
    reps: usize,
    progress: &Progress,
) -> Result<Vec<Vec<Value>>, String> {
    progress.more(points.len() * reps);
    let each: Vec<(usize, u64)> = (0..points.len())
        .flat_map(|p| (1..=reps as u64).map(move |seed| (p, seed)))
        .collect();
    let runs: Vec<Value> = each
        .par_iter()
        .map(|(p, seed)| {
            progress.stopped()?;
            let r = simulate_seeded(session, &points[*p], seconds, *seed);
            progress.one_done();
            Ok(r)
        })
        .collect::<Result<_, String>>()?;
    Ok(runs.chunks(reps).map(<[Value]>::to_vec).collect())
}

/// The figure `key` of each run; empty if a run has none.
fn figure(runs: &[Value], key: &str) -> Vec<f64> {
    let xs: Vec<f64> = runs.iter().filter_map(|r| r[key].as_f64()).collect();
    if xs.len() == runs.len() {
        xs
    } else {
        Vec::new()
    }
}

/// How much more `b` is than `a`, run by run with the same seeds: on
/// average, the half-width of its 95 % interval, and whether that leaves out
/// none at all.
fn paired(a: &[f64], b: &[f64]) -> (f64, f64, bool) {
    let by_run: Vec<f64> = a.iter().zip(b).map(|(a, b)| b - a).collect();
    let (diff, ci) = mean_ci(&by_run);
    let sure = by_run.len() > 1 && diff.abs() > ci && diff.abs() > 1e-9;
    (diff, ci, sure)
}

/// Sets each of `results` (from [`summarise`]) against the first that ran:
/// parts an hour more, how sure, and whether surely so.
pub fn versus(results: &mut [Value]) {
    let rates = |r: &Value| -> Vec<f64> {
        r["rates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_f64)
            .collect()
    };
    let Some(first) = results.iter().position(|r| r["ok"] != false) else {
        return;
    };
    let (name, base) = (results[first]["name"].clone(), rates(&results[first]));
    for r in results.iter_mut().skip(first + 1) {
        if r["ok"] == false {
            continue;
        }
        let mine = rates(r);
        // Of runs with the same seeds only: as many as both have.
        let n = mine.len().min(base.len());
        if n == 0 {
            continue;
        }
        let (diff, ci, sure) = paired(&base[..n], &mine[..n]);
        r["vs"] = json!({ "name": name, "diff": diff, "ci": ci, "sure": sure, "reps": n });
    }
}

/// The fewest runs an interval is taken from, and the most made to be sure.
const FIRST_RUNS: usize = 5;
pub const MOST_RUNS: usize = 100;

/// Scenario `saved` run until its parts an hour are sure to within
/// `target` of their mean (0.02: ±2 %), up to `most` runs.
pub fn until_sure(
    session: &Document,
    saved: &Value,
    seconds: f64,
    target: f64,
    most: usize,
    progress: &Progress,
) -> Result<Value, String> {
    let most = most.clamp(2, MOST_RUNS);
    let mut runs: Vec<Value> = Vec::new();
    let mut want = FIRST_RUNS.min(most);
    loop {
        progress.more(want - runs.len());
        let more: Vec<Value> = (runs.len() as u64 + 1..=want as u64)
            .into_par_iter()
            .map(|seed| {
                progress.stopped()?;
                let r = simulate_seeded(session, saved, seconds, seed);
                progress.one_done();
                Ok(r)
            })
            .collect::<Result<_, String>>()?;
        runs.extend(more);
        if let Some(failed) = runs.iter().find(|r| r["ok"] == false) {
            return Ok(failed.clone());
        }
        let (mean, ci) = mean_ci(&figure(&runs, "per_hour"));
        let reached = ci <= target * mean;
        if reached || runs.len() >= most {
            let mut out = summarise(&runs);
            out["sure"] = json!({ "target": target, "reached": reached });
            return Ok(out);
        }
        // The interval narrows as the square root of the runs; not all at
        // once, what it is told by being rough yet.
        let need = if mean > 0.0 {
            (runs.len() as f64 * (ci / (target * mean)).powi(2)).ceil() as usize
        } else {
            most
        };
        want = need.clamp(runs.len() + 1, runs.len() * 2).min(most);
    }
}

/// Into how many stretches a run is cut to see it settle.
const STRETCHES: usize = 120;

/// Where series `xs` has settled: what is left out before it for the mean
/// of the rest to be surest — its variance over how many there are least —
/// (the marginal standard error rule, MSER). None if that is not before its
/// middle: it has not settled yet.
fn settled_at(xs: &[f64]) -> Option<usize> {
    let half = xs.len() / 2;
    let error = |d: usize| {
        let rest = &xs[d..];
        let n = rest.len() as f64;
        let mean = rest.iter().sum::<f64>() / n;
        rest.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n * n)
    };
    (0..=half)
        .min_by(|a, b| error(*a).total_cmp(&error(*b)))
        .filter(|d| *d < half)
}

/// What a run's samples (time, in process, out) come to between two times.
type Stretch<'a> = &'a dyn Fn(&[[f64; 3]], f64, f64) -> f64;

/// What a run left out of its figures would be: how long scenario `saved`
/// takes to settle, from what is in it and what comes out over `seconds`,
/// averaged over `reps` runs.
pub fn warmup(
    session: &Document,
    saved: &Value,
    seconds: f64,
    reps: usize,
    progress: &Progress,
) -> Result<Value, String> {
    // From empty, none of it left out.
    let mut plain = saved.clone();
    for v in plain["cell"].as_array_mut().into_iter().flatten() {
        if !v["flow_settings"].is_null() {
            v["flow_settings"]["warmup"] = json!(0.0);
        }
    }
    progress.more(reps);
    let runs: Vec<Vec<[f64; 3]>> = (1..=reps as u64)
        .into_par_iter()
        .map(|seed| {
            progress.stopped()?;
            let (r, flow) = simulate_whole(session, &plain, seconds, seed);
            progress.one_done();
            if r["ok"] == false {
                return Err(r["alarm"].as_str().unwrap_or_default().to_string());
            }
            let series: Vec<[f64; 3]> =
                serde_json::from_value(flow["series"].clone()).unwrap_or_default();
            if series.len() < 3 {
                return Err("워밍업을 볼 공정 흐름이 없거나 실행이 너무 짧습니다".into());
            }
            Ok(series)
        })
        .collect::<Result<_, String>>()?;
    let each = seconds / STRETCHES as f64;
    // What series `s` had at `t`, between its samples.
    let at = |s: &[[f64; 3]], t: f64, k: usize| {
        let i = s.partition_point(|p| p[0] < t);
        match (i.checked_sub(1).map(|i| s[i]), s.get(i)) {
            (Some(a), Some(b)) if b[0] > a[0] => a[k] + (b[k] - a[k]) * (t - a[0]) / (b[0] - a[0]),
            (Some(a), _) => a[k],
            (None, Some(b)) => b[k],
            (None, None) => 0.0,
        }
    };
    let mean = |f: Stretch| -> Vec<f64> {
        (0..STRETCHES)
            .map(|i| {
                let (a, b) = (i as f64 * each, (i + 1) as f64 * each);
                runs.iter().map(|s| f(s, a, b)).sum::<f64>() / runs.len() as f64
            })
            .collect()
    };
    let wip = mean(&|s, a, b| (at(s, a, 1) + at(s, b, 1)) / 2.0);
    let rate = mean(&|s, a, b| (at(s, b, 2) - at(s, a, 2)) / (b - a) * 3600.0);
    let settled = settled_at(&wip).zip(settled_at(&rate));
    // To the next whole minute.
    let warm = settled.map(|(a, b)| (a.max(b) as f64 * each / 60.0).ceil() * 60.0);
    Ok(json!({
        "warmup": warm,
        "settled": warm.is_some(),
        // As a rule of thumb ten times as long, for what is left of it not
        // to weigh.
        "at_least": warm.map(|w| (w * 10.0).max(3600.0)),
        "each": each,
        "wip": wip,
        "rate": rate,
        "reps": reps,
        "seconds": seconds,
    }))
}

/// The most settings a sensitivity study tries.
const MOST_TRIED: usize = 80;

/// What of a component of `kind` could be better: the setting, and by how
/// much (over 0: more of it; under: less) — or, where it counts things, one
/// more at least.
fn could_change(kind: &str) -> &'static [(&'static str, f64)] {
    match kind {
        "station" => &[
            ("cycle", -1.0),
            ("setup", -1.0),
            ("mtbf", 1.0),
            ("mttr", -1.0),
            ("scrap", -1.0),
            ("capacity", 1.0),
        ],
        "cnc" | "molder" => &[("cycle", -1.0)],
        "source" => &[("feed", -1.0)],
        "buffer" => &[("capacity", 1.0)],
        "conveyor" => &[("speed", 1.0)],
        "amr" => &[("speed", 1.0), ("capacity", 1.0)],
        "operator" => &[("speed", 1.0)],
        _ => &[],
    }
}

/// Which setting is worth changing: scenario `saved` with each of its
/// settings a share `by` better, one at a time, and what that did to the
/// parts an hour — the most first.
pub fn sensitivity(
    session: &Document,
    saved: &Value,
    seconds: f64,
    reps: usize,
    by: f64,
    progress: &Progress,
) -> Result<Value, String> {
    let mut tried: Vec<(Value, Value)> = Vec::new();
    for r in saved["cell"].as_array().into_iter().flatten() {
        let (Some(object), Some(kind)) = (r["object"].as_str(), r["kind"].as_str()) else {
            continue;
        };
        for (prop, way) in could_change(kind) {
            let Some(was) = r["props"][*prop].as_f64().filter(|x| *x > 0.0) else {
                continue;
            };
            let value = if *prop == "capacity" {
                was + (was * by).ceil().max(1.0)
            } else {
                was * (1.0 + way * by)
            };
            // Repairs matter only where there are breakdowns.
            if *prop == "mttr" && r["props"]["mtbf"].as_f64().unwrap_or(0.0) <= 0.0 {
                continue;
            }
            tried.push((
                json!({
                    "object": object, "name": r["name"], "kind": kind,
                    "prop": prop, "from": was, "to": value,
                }),
                with_setting(saved, object, prop, value),
            ));
        }
    }
    if tried.is_empty() {
        return Err("바꿔 볼 설정이 있는 장비가 없습니다".into());
    }
    let left_out = tried.len().saturating_sub(MOST_TRIED);
    // Cycles and feeds before the rest, if not all can be tried.
    if left_out > 0 {
        tried.sort_by_key(|(what, _)| !matches!(what["prop"].as_str(), Some("cycle" | "feed")));
        tried.truncate(MOST_TRIED);
    }
    let points: Vec<Value> = std::iter::once(saved.clone())
        .chain(tried.iter().map(|t| t.1.clone()))
        .collect();
    let runs = run_all(session, &points, seconds, reps, progress)?;
    if let Some(failed) = runs[0].iter().find(|r| r["ok"] == false) {
        return Err(failed["alarm"].as_str().unwrap_or_default().to_string());
    }
    let base = figure(&runs[0], "per_hour");
    let leads = figure(&runs[0], "lead_mean");
    let (rate, rate_ci) = mean_ci(&base);
    let mut rows: Vec<Value> = tried
        .into_iter()
        .zip(&runs[1..])
        .filter(|(_, runs)| runs.iter().all(|r| r["ok"] != false))
        .map(|((mut what, _), runs)| {
            let (diff, ci, sure) = paired(&base, &figure(runs, "per_hour"));
            what["diff"] = json!(diff);
            what["ci"] = json!(ci);
            what["sure"] = json!(sure);
            what["share"] = json!(if rate > 0.0 { diff / rate } else { 0.0 });
            let mine = figure(runs, "lead_mean");
            if mine.len() == leads.len() && !mine.is_empty() {
                what["lead_diff"] = json!(paired(&leads, &mine).0);
            }
            what
        })
        .collect();
    rows.sort_by(|a, b| {
        b["diff"]
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&a["diff"].as_f64().unwrap_or(0.0))
    });
    Ok(json!({
        "per_hour": rate,
        "per_hour_ci": rate_ci,
        "by": by,
        "reps": reps,
        "seconds": seconds,
        "left_out": left_out,
        "rows": rows,
    }))
}

/// A setting an optimisation may change, and the values it may take.
#[derive(Clone, Debug, PartialEq)]
pub struct Vary {
    pub object: String,
    pub prop: String,
    pub values: Vec<f64>,
}

/// The most settings changed together, and values one may take.
pub const MOST_VARIED: usize = 8;
const MOST_LEVELS: usize = 101;

impl Vary {
    /// From `{object, prop, from, to, step}`.
    pub fn of(v: &Value) -> Result<Self, String> {
        let text = |k: &str| {
            v[k].as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .ok_or(format!("변수에 {k}이(가) 없습니다"))
        };
        let number = |k: &str| {
            v[k].as_f64()
                .filter(|x| x.is_finite())
                .ok_or(format!("변수의 {k}은(는) 숫자여야 합니다"))
        };
        let (from, to, step) = (number("from")?, number("to")?, number("step")?);
        if to < from || step <= 0.0 {
            return Err("변수의 범위는 시작 ≤ 끝, 간격은 0보다 커야 합니다".into());
        }
        let n = ((to - from) / step + 1e-9).floor() + 1.0;
        if n > MOST_LEVELS as f64 {
            return Err(format!("변수 하나의 값은 {MOST_LEVELS}개까지입니다"));
        }
        Ok(Self {
            object: text("object")?,
            prop: text("prop")?,
            values: (0..n as usize).map(|k| from + k as f64 * step).collect(),
        })
    }
}

/// What an optimisation is after.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Goal {
    /// The most parts an hour.
    Rate,
    /// The least a part costs.
    Cost,
    /// The least time a part takes.
    Lead,
}

impl Goal {
    pub fn of(tag: &str) -> Result<Self, String> {
        match tag {
            "rate" => Ok(Self::Rate),
            "cost" => Ok(Self::Cost),
            "lead" => Ok(Self::Lead),
            _ => Err(format!("모르는 목표입니다: {tag}")),
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Self::Rate => "rate",
            Self::Cost => "cost",
            Self::Lead => "lead",
        }
    }

    /// The figure it goes by, and whether more of it is better.
    fn figure(self) -> (&'static str, bool) {
        match self {
            Self::Rate => ("per_hour", true),
            Self::Cost => ("per_part", false),
            Self::Lead => ("lead_mean", false),
        }
    }
}

/// How good a point tried is, better greater: whether it makes as many as
/// it must and, if it does, its figure; if not, how near it comes.
fn score(runs: &[Value], goal: Goal, least_rate: f64) -> (bool, f64) {
    if runs
        .iter()
        .any(|r| r["ok"] == false || !r["alarm"].is_null())
    {
        return (false, f64::NEG_INFINITY);
    }
    let rate = mean_ci(&figure(runs, "per_hour")).0;
    if rate < least_rate {
        return (false, rate);
    }
    let (key, more) = goal.figure();
    let xs = figure(runs, key);
    if xs.is_empty() {
        return (false, f64::NEG_INFINITY);
    }
    let mean = mean_ci(&xs).0;
    (true, if more { mean } else { -mean })
}

/// How an optimisation is made: what it is after, making at least so many
/// parts an hour; how many points it may try, each how long and how often.
#[derive(Clone, Copy, Debug)]
pub struct Search {
    pub goal: Goal,
    pub least_rate: f64,
    pub tries: usize,
    pub seconds: f64,
    pub reps: usize,
}

/// The best of scenario `saved` with the settings `vary` each at one of its
/// values: every combination if there are no more than may be tried; else
/// some spread over all of them, and then those round the best, nearer each
/// time, until none is better or no more may be tried.
pub fn optimise(
    session: &Document,
    saved: &Value,
    vary: &[Vary],
    how: Search,
    progress: &Progress,
) -> Result<Value, String> {
    if vary.is_empty() || vary.len() > MOST_VARIED {
        return Err(format!("변수는 1–{MOST_VARIED}개입니다"));
    }
    let mut now: Vec<usize> = Vec::new();
    let mut names = Vec::new();
    for (i, v) in vary.iter().enumerate() {
        // Twice over, the last would be the one tried and the rest a
        // pretence.
        if vary[..i]
            .iter()
            .any(|w| w.object == v.object && w.prop == v.prop)
        {
            return Err("같은 설정을 두 번 넣었습니다".into());
        }
        let role = saved["cell"]
            .as_array()
            .and_then(|c| c.iter().find(|r| r["object"] == v.object.as_str()))
            .ok_or("그 컴포넌트에는 셀 역할이 없습니다")?;
        let was = role["props"][&v.prop]
            .as_f64()
            .ok_or(format!("{}: 이 컴포넌트에 없는 설정입니다", v.prop))?;
        names.push(json!({
            "object": v.object, "name": role["name"], "kind": role["kind"],
            "prop": v.prop, "was": was,
        }));
        // As it stands, or the value nearest.
        now.push(
            (0..v.values.len())
                .min_by(|a, b| {
                    (v.values[*a] - was)
                        .abs()
                        .total_cmp(&(v.values[*b] - was).abs())
                })
                .unwrap_or(0),
        );
    }
    let at = |point: &[usize]| {
        vary.iter().zip(point).fold(saved.clone(), |s, (v, k)| {
            with_setting(&s, &v.object, &v.prop, v.values[*k])
        })
    };
    let tries = how.tries.clamp(2, 1000);
    let all = vary.iter().fold(1.0, |n: f64, v| n * v.values.len() as f64);
    // As it stands, to set the best against.
    let base = run_all(
        session,
        std::slice::from_ref(saved),
        how.seconds,
        how.reps,
        progress,
    )?
    .remove(0);
    if let Some(failed) = base.iter().find(|r| r["ok"] == false) {
        return Err(failed["alarm"].as_str().unwrap_or_default().to_string());
    }
    type Tried = BTreeMap<Vec<usize>, (Vec<Value>, (bool, f64))>;
    let mut tried: Tried = BTreeMap::new();
    let try_all = |tried: &mut Tried, mut wave: Vec<Vec<usize>>| -> Result<(), String> {
        wave.sort();
        wave.dedup();
        wave.retain(|p| !tried.contains_key(p));
        wave.truncate(tries.saturating_sub(tried.len()));
        let points: Vec<Value> = wave.iter().map(|p| at(p)).collect();
        let runs = run_all(session, &points, how.seconds, how.reps, progress)?;
        for (p, runs) in wave.into_iter().zip(runs) {
            let s = score(&runs, how.goal, how.least_rate);
            tried.insert(p, (runs, s));
        }
        Ok(())
    };
    let ranked = |tried: &Tried| -> Vec<Vec<usize>> {
        let mut keys: Vec<&Vec<usize>> = tried.keys().collect();
        keys.sort_by(|a, b| {
            let (a, b) = (tried[*a].1, tried[*b].1);
            b.0.cmp(&a.0).then(b.1.total_cmp(&a.1))
        });
        keys.into_iter().cloned().collect()
    };
    if all <= tries as f64 {
        let mut points: Vec<Vec<usize>> = vec![Vec::new()];
        for v in vary {
            points = points
                .iter()
                .flat_map(|p| {
                    (0..v.values.len()).map(move |k| {
                        let mut p = p.clone();
                        p.push(k);
                        p
                    })
                })
                .collect();
        }
        try_all(&mut tried, points)?;
    } else {
        // Spread evenly in each setting, put together at random (a Latin
        // hypercube): a third of the tries.
        let mut chance = Stream::new(1, 0, For::Way);
        let spread = (tries / 3).max(4);
        let mut columns: Vec<Vec<usize>> = vary
            .iter()
            .map(|v| {
                let n = v.values.len();
                let mut c: Vec<usize> = (0..spread).map(|k| k * n / spread).collect();
                for i in (1..c.len()).rev() {
                    let j = ((chance.uniform() * (i + 1) as f64) as usize).min(i);
                    c.swap(i, j);
                }
                c
            })
            .collect();
        let mut wave: Vec<Vec<usize>> = (0..spread)
            .map(|k| columns.iter_mut().map(|c| c[k]).collect())
            .collect();
        wave.push(now.clone());
        try_all(&mut tried, wave)?;
        // Then round the three best, each setting up and down by so many
        // values: a quarter of them at first, half as many once nothing
        // better is found.
        let mut reach: Vec<usize> = vary.iter().map(|v| (v.values.len() / 4).max(1)).collect();
        while tried.len() < tries {
            let best = ranked(&tried);
            let mut wave = Vec::new();
            for p in best.iter().take(3) {
                for (i, v) in vary.iter().enumerate() {
                    for k in [
                        p[i].checked_sub(reach[i]),
                        Some(p[i] + reach[i]).filter(|k| *k < v.values.len()),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        let mut p = p.clone();
                        p[i] = k;
                        wave.push(p);
                    }
                }
            }
            let before = tried.len();
            try_all(&mut tried, wave)?;
            let better = ranked(&tried)[0] != best[0];
            if !better {
                if reach.iter().all(|r| *r == 1) {
                    if tried.len() == before {
                        break;
                    }
                    continue;
                }
                reach.iter_mut().for_each(|r| *r = (*r / 2).max(1));
            }
        }
    }
    let best = ranked(&tried);
    let (key, _) = how.goal.figure();
    let top = figure(&tried[&best[0]].0, key);
    let rows: Vec<Value> = best
        .iter()
        .take(12)
        .map(|p| {
            let (runs, (enough, s)) = &tried[p];
            let mut r = if s.is_finite() {
                summarise(runs)
            } else {
                runs.iter()
                    .find(|r| r["ok"] == false || !r["alarm"].is_null())
                    .unwrap_or(&runs[0])
                    .clone()
            };
            r["values"] = json!(vary
                .iter()
                .zip(p)
                .map(|(v, k)| v.values[*k])
                .collect::<Vec<_>>());
            r["enough"] = json!(enough);
            // As good as the best, for all that can be told.
            let mine = figure(runs, key);
            r["even"] = json!(
                *enough
                    && mine.len() == top.len()
                    && !mine.is_empty()
                    && !paired(&top, &mine).2
                    && p != &best[0]
            );
            r
        })
        .collect();
    let was = figure(&base, key);
    let vs = (!was.is_empty() && was.len() == top.len()).then(|| {
        let (diff, ci, sure) = paired(&was, &top);
        json!({ "diff": diff, "ci": ci, "sure": sure })
    });
    Ok(json!({
        "goal": how.goal.tag(),
        "least_rate": how.least_rate,
        "vary": names,
        "tried": tried.len(),
        "all": all,
        "whole": tried.len() as f64 >= all,
        "reps": how.reps,
        "seconds": how.seconds,
        "base": summarise(&base),
        "vs": vs,
        // None makes as many as asked: the nearest are first.
        "found": tried[&best[0]].1 .0,
        "rows": rows,
    }))
}

/// `kynex study`: one of the studies on a scenario of a project file.
pub fn run(args: Vec<String>) -> Result<(), String> {
    const USAGE: &str = "usage: kynex study warmup|sensitivity|optimize [--project FILE] \
         [--file SCENE] [--scenario NAME] [--hours H] [--reps N] [--by PERCENT] \
         [--vary NAME:SETTING=FROM..TO/STEP]... [--goal rate|cost|lead] \
         [--least PARTS_AN_HOUR] [--tries N] [--json]";
    let mut it = args.into_iter();
    let what = it.next().ok_or(USAGE)?;
    let mut project = crate::paths::default_project();
    let (mut file, mut name) = (None, None);
    let (mut hours, mut reps, mut by) = (1.0f64, 5usize, 10.0f64);
    let (mut goal, mut least, mut tries) = (Goal::Rate, 0.0f64, 60usize);
    let mut varied = Vec::new();
    let mut as_json = false;
    while let Some(arg) = it.next() {
        if arg == "--json" {
            as_json = true;
            continue;
        }
        let value = it.next().ok_or(format!("{arg} needs a value\n{USAGE}"))?;
        let number = |least: f64, most: f64| {
            value
                .parse::<f64>()
                .ok()
                .filter(|x| (least..=most).contains(x))
                .ok_or(format!("{arg} needs a number, {least} to {most}"))
        };
        match arg.as_str() {
            "--project" => project = value.into(),
            "--file" => file = Some(value),
            "--scenario" => name = Some(value),
            "--hours" => hours = number(0.02, 240.0)?,
            "--reps" => reps = number(1.0, 50.0)? as usize,
            "--by" => by = number(1.0, 90.0)?,
            "--least" => least = number(0.0, 1e9)?,
            "--tries" => tries = number(2.0, 1000.0)? as usize,
            "--goal" => goal = Goal::of(&value)?,
            "--vary" => varied.push(value),
            _ => return Err(format!("unknown argument {arg:?}\n{USAGE}")),
        }
    }
    let (session, scenarios) = scenario::open(&project, file.as_deref())?;
    let saved = match &name {
        Some(n) => scenarios
            .iter()
            .find(|s| s["name"] == n.as_str())
            .ok_or(format!("시나리오가 없습니다: {n}"))?,
        None => &scenarios[0],
    };
    let (seconds, progress) = (hours * 3600.0, Progress::default());
    let found = match what.as_str() {
        "warmup" => warmup(&session, saved, seconds, reps, &progress)?,
        "sensitivity" => sensitivity(&session, saved, seconds, reps, by / 100.0, &progress)?,
        "optimize" | "optimise" => {
            let vary = varied
                .iter()
                .map(|v| vary_of_text(saved, v))
                .collect::<Result<Vec<_>, _>>()?;
            let how = Search {
                goal,
                least_rate: least,
                tries,
                seconds,
                reps,
            };
            optimise(&session, saved, &vary, how, &progress)?
        }
        _ => return Err(USAGE.into()),
    };
    if as_json {
        println!("{found}");
    } else {
        print!("{}", told(&what, &found));
    }
    Ok(())
}

/// A setting to vary as written on the command line:
/// `NAME:SETTING=FROM..TO/STEP`, the component by its name or its id.
fn vary_of_text(saved: &Value, text: &str) -> Result<Vary, String> {
    let bad = || format!("--vary NAME:SETTING=FROM..TO/STEP, not {text:?}");
    let (what, range) = text.rsplit_once('=').ok_or_else(bad)?;
    let (name, prop) = what.rsplit_once(':').ok_or_else(bad)?;
    let (from, rest) = range.split_once("..").ok_or_else(bad)?;
    let (to, step) = rest.split_once('/').ok_or_else(bad)?;
    let number = |s: &str| s.trim().parse::<f64>().map_err(|_| bad());
    let object = saved["cell"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["name"] == name || r["object"] == name)
        .and_then(|r| r["object"].as_str())
        .ok_or(format!("{name}: 그런 이름의 컴포넌트가 없습니다"))?;
    Vary::of(&json!({
        "object": object, "prop": prop,
        "from": number(from)?, "to": number(to)?, "step": number(step)?,
    }))
}

/// A study's result in words, for the terminal.
fn told(what: &str, v: &Value) -> String {
    let f = |v: &Value| v.as_f64().unwrap_or(0.0);
    let mut out = String::new();
    match what {
        "warmup" => {
            if v["settled"] == true {
                out += &format!(
                    "워밍업 {:.0}분, 실행은 {:.1}시간 이상 권장 ({}회 평균)\n",
                    f(&v["warmup"]) / 60.0,
                    f(&v["at_least"]) / 3600.0,
                    v["reps"]
                );
            } else {
                out += "아직 안정되지 않았습니다: 더 길게 실행하거나, 투입이 병목보다 빠르지 않은지 보세요\n";
            }
        }
        "sensitivity" => {
            out += &format!(
                "기준 시간당 {:.1} ±{:.1}개, 설정마다 {:.0}% 개선했을 때\n",
                f(&v["per_hour"]),
                f(&v["per_hour_ci"]),
                f(&v["by"]) * 100.0
            );
            for r in v["rows"].as_array().into_iter().flatten().take(15) {
                out += &format!(
                    "{:+8.2} ±{:<6.2} {:+6.1}%{} {} · {} {} → {}\n",
                    f(&r["diff"]),
                    f(&r["ci"]),
                    f(&r["share"]) * 100.0,
                    if r["sure"] == true { " *" } else { "  " },
                    r["name"].as_str().unwrap_or_default(),
                    r["prop"].as_str().unwrap_or_default(),
                    (f(&r["from"]) * 1000.0).round() / 1000.0,
                    (f(&r["to"]) * 1000.0).round() / 1000.0,
                );
            }
            out += "* 95% 신뢰수준에서 차이가 있음\n";
        }
        _ => {
            if v["found"] != true {
                out += "조건을 만족하는 조합이 없습니다. 가장 가까운 것부터:\n";
            }
            let names: Vec<String> = v["vary"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|n| {
                    format!(
                        "{} {}",
                        n["name"].as_str().unwrap_or_default(),
                        n["prop"].as_str().unwrap_or_default()
                    )
                })
                .collect();
            out += &format!(
                "{}가지 중 {}가지 실행 · {}\n",
                v["all"],
                v["tried"],
                names.join(", ")
            );
            let line = |r: &Value| {
                format!(
                    "시간당 {:.1} ±{:.1}  리드타임 {}  개당 {}",
                    f(&r["per_hour"]),
                    f(&r["per_hour_ci"]),
                    r["lead_mean"]
                        .as_f64()
                        .map_or("-".into(), |l| format!("{l:.0} s")),
                    r["per_part"]
                        .as_f64()
                        .map_or("-".into(), |c| format!("{c:.0}원")),
                )
            };
            out += &format!("현재: {}\n", line(&v["base"]));
            for r in v["rows"].as_array().into_iter().flatten() {
                out += &format!(
                    "{}: {}{}\n",
                    r["values"],
                    line(r),
                    if r["even"] == true {
                        "  (최선과 차이 없음)"
                    } else {
                        ""
                    }
                );
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
