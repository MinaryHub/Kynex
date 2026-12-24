//! Scenarios: variants of a cell, run and compared. How many parts an hour
//! with one CNC machine, with two, with another gripper: the question a
//! machine-tending cell is bought on.
//!
//! A scenario is the project as it stood when saved — the equipment, the
//! cell's roles and the programs — kept in the project file. Comparing runs
//! each, away from the viewer, for a set time on the simulation's clock:
//! every program round and round, with an operator keeping the cell
//! supplied (raw parts on the infeed, finished parts taken off the
//! outfeed; see [`Cell::supply`]). A process flow, if the cell has one, runs
//! with them: its parts out are counted with theirs, its lead time and the
//! bottleneck said.

use std::time::{Duration, Instant};

use kreate_scene::Document;
use serde_json::{json, Value};

use crate::cell::Cell;
use crate::engine::Engine;
use crate::library::Library;
use crate::pose::Posing;
use crate::run::Runner;
use crate::timeline::Timeline;

/// What a scenario holds: the project's equipment, roles and programs, as
/// the project file keeps them.
pub fn snapshot(name: &str, programs: Vec<Value>, cell: Vec<Value>, library: Vec<Value>) -> Value {
    json!({ "name": name, "programs": programs, "cell": cell, "library": library })
}

/// Runs scenario `saved` in the session's scene `session` for `seconds` on
/// the simulation's clock, and says how the cell did: the parts it
/// delivered and their rate, each machine's utilization, each robot's work
/// and waiting, and the alarm that stopped it, if one did.
#[cfg(test)]
pub fn simulate(session: &Document, saved: &Value, seconds: f64) -> Value {
    simulate_seeded(session, saved, seconds, crate::cell::SEED)
}

/// The same, the flow's random numbers drawn from `seed`.
pub fn simulate_seeded(session: &Document, saved: &Value, seconds: f64, seed: u64) -> Value {
    simulate_whole(session, saved, seconds, seed).0
}

/// The same, and with it the flow's own summary, its series and all.
pub fn simulate_whole(
    session: &Document,
    saved: &Value,
    seconds: f64,
    seed: u64,
) -> (Value, Value) {
    let failed = |name: &str, why: &str| (failed(name, why), Value::Null);
    let list = |key: &str| saved[key].as_array().cloned().unwrap_or_default();
    let name = saved["name"].as_str().unwrap_or_default();
    let mut library = Library::from_saved(&list("library"));
    let mut doc = session.clone();
    library.apply(&mut doc);
    let mut cell = Cell::from_saved(list("cell"));
    for (uid, item, kind) in library.roles() {
        cell.ensure(uid, item, kind);
    }
    cell.adopt(&doc);
    let mut posing = Posing::from_saved(list("programs"));
    posing.adopt(&doc);
    // Every program round and round.
    let mut programs: Vec<(u64, crate::program::Program)> = Vec::new();
    for (root, main) in posing.mains() {
        match main {
            Ok(mut p) => {
                p.close = true;
                programs.push((root, p));
            }
            Err(e) => return failed(name, &e),
        }
    }
    let mut runners = Vec::new();
    for (root, program) in programs {
        match Runner::new(root, program, &doc, 0.0) {
            Ok(r) => runners.push(r),
            Err(e) => return failed(name, &e),
        }
    }
    // A process flow, if there is one, runs too.
    cell.set_investment(library.investment());
    let flow = cell.has_flow();
    if flow {
        cell.seed_flow(seed);
        if let Err(e) = cell.flow("start") {
            return failed(name, &e);
        }
    }
    if runners.is_empty() && !flow {
        return failed(name, "프로그램도 공정 흐름(소재 공급)도 없습니다");
    }
    let machines = cell.activities(&doc).len();

    cell.supply(&doc);
    let mut timeline = Timeline::new(0.0);
    let mut delivered = 0;
    let start = Instant::now();
    let mut t = 0.0;
    let mut alarm = None;
    let mut carry = crate::carry::Carry::default();
    loop {
        let mut engine = Engine {
            scene: &doc,
            cell: &mut cell,
            posing: &mut posing,
            runners: &mut runners,
            carry: &mut carry,
        };
        // Robots carrying the flow's parts too, as in the viewer.
        engine.step(
            t,
            start + Duration::from_secs_f64(t),
            &|_| false,
            &mut |_, _, _, _, _| 0,
        );
        delivered += engine.cell.supply(&doc);
        // Warmed up: the figures from here.
        if engine.cell.take_warmed() {
            timeline = Timeline::new(t);
            delivered = 0;
        }
        timeline.sample(t, engine.activities());
        if let Some(r) = engine.runners.iter().find(|r| r.stopped()) {
            alarm = Some(
                r.to_json(t)["detail"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            );
            break;
        }
        if t >= seconds {
            break;
        }
        t = engine.next(t, seconds);
    }

    let record = timeline.to_json();
    let elapsed = timeline.elapsed();
    let summary = cell.flow_summary();
    if flow {
        delivered += summary["sunk"].as_u64().unwrap_or(0) as usize;
    }
    let share = |lane: &Value, keys: &[&str]| -> f64 {
        keys.iter()
            .filter_map(|k| lane["shares"][*k].as_f64())
            .sum()
    };
    let lanes = record["lanes"].as_array().cloned().unwrap_or_default();
    let in_group = |g: &'static str| lanes.iter().filter(move |l| l["group"] == g);
    // At work: machining, changeover setup, driving, turning, walking,
    // working, moving, gripping. The bottleneck is what is most constrained
    // (busy + breakdown downtime).
    const BUSY: [&str; 8] = [
        "cut", "setup", "drive", "turn", "walk", "work", "move", "grip",
    ];
    let bottleneck = lanes
        .iter()
        .map(|l| {
            let busy = share(l, &BUSY);
            let down = share(l, &["down"]);
            (l, busy, down)
        })
        .max_by(|a, b| (a.1 + a.2).total_cmp(&(b.1 + b.2)))
        .filter(|(_, busy, down)| *busy + *down > 0.0)
        .map(|(l, busy, down)| json!({ "name": l["name"], "busy": busy, "down": down }));
    // A part's cost at the rate this run made them.
    let rate = if elapsed > 0.0 {
        delivered as f64 / elapsed * 3600.0
    } else {
        0.0
    };
    let per_part = (rate > 0.0).then(|| cell.cost()["per_hour"].as_f64().unwrap_or(0.0) / rate);
    let mut out = json!({
        "name": name,
        "ok": true,
        "seconds": elapsed,
        "machines": machines,
        "robots": runners.len(),
        "parts": delivered,
        "per_hour": if elapsed > 0.0 { delivered as f64 / elapsed * 3600.0 } else { 0.0 },
        "alarm": alarm,
        "problem": flow.then(|| summary["problem"].clone()).filter(|v| !v.is_null()),
        "lead_mean": flow.then(|| summary["lead_mean"].clone()),
        "investment": library.investment(),
        "per_part": per_part,
        "wip": flow.then(|| summary["wip"].clone()),
        "bottleneck": bottleneck,
        "machine_lanes": in_group("machine").map(|l| json!({
            "name": l["name"],
            "utilization": share(l, &BUSY),
            "blocked": share(l, &["blocked"]),
        })).collect::<Vec<_>>(),
        "robot_lanes": in_group("robot").map(|l| json!({
            "name": l["name"],
            "work": share(l, &["move", "grip"]),
            "wait": share(l, &["wait", "pause"]),
        })).collect::<Vec<_>>(),
    });
    if flow {
        // How it was over the run, not at its end; and its spread.
        out["wip_mean"] = summary["wip_mean"].clone();
        out["lead_p95"] = summary["lead"]["p95"].clone();
        out["efficiency"] = summary["lead"]["efficiency"].clone();
        out["kwh_per_part"] = summary["power"]["per_part"].clone();
    }
    (out, summary)
}

/// Student's t for a 95 % interval with `n` runs (n − 1 degrees of
/// freedom, df = 1..=29; normal approximation 1.96 beyond).
fn t95(n: usize) -> f64 {
    const T: [f64; 29] = [
        12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228, 2.201, 2.179, 2.160,
        2.145, 2.131, 2.120, 2.110, 2.101, 2.093, 2.086, 2.080, 2.074, 2.069, 2.064, 2.060, 2.056,
        2.052, 2.048, 2.045,
    ];
    T.get(n.saturating_sub(2)).copied().unwrap_or(1.96)
}

/// The mean of `xs`, and the half-width of its 95 % confidence interval.
pub(crate) fn mean_ci(xs: &[f64]) -> (f64, f64) {
    let n = xs.len();
    if n == 0 {
        return (0.0, 0.0);
    }
    let mean = xs.iter().sum::<f64>() / n as f64;
    if n < 2 {
        return (mean, 0.0);
    }
    let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1) as f64;
    (mean, t95(n) * (var / n as f64).sqrt())
}

/// Merges shared project assets (`custom` meshes, `robot_model` zips) into
/// scenario `saved` if its `library` list omits them, so scenarios do not need
/// to duplicate heavy CAD/URDF payloads.
pub fn with_assets(saved: &Value, assets: &[Value]) -> Value {
    if assets.is_empty() {
        return saved.clone();
    }
    let mut out = saved.clone();
    let existing = out["library"].as_array().cloned().unwrap_or_default();
    let has_custom = |key: &str| existing.iter().any(|v| v["custom"]["key"] == key);
    let has_model = |key: &str| existing.iter().any(|v| v["robot_model"]["key"] == key);
    let mut merged: Vec<Value> = assets
        .iter()
        .filter(|a| {
            if let Some(k) = a["custom"]["key"].as_str() {
                !has_custom(k)
            } else if let Some(k) = a["robot_model"]["key"].as_str() {
                !has_model(k)
            } else {
                false
            }
        })
        .cloned()
        .collect();
    if merged.is_empty() {
        return out;
    }
    merged.extend(existing);
    out["library"] = Value::Array(merged);
    out
}

/// The figures of `runs` of one scenario, with seeds 1, 2, …: as
/// [`replicate`] says.
pub fn summarise(runs: &[Value]) -> Value {
    let reps = runs.len();
    if let Some(failed) = runs.iter().find(|r| r["ok"] == false) {
        return failed.clone();
    }
    let of = |key: &str| -> Vec<f64> { runs.iter().filter_map(|r| r[key].as_f64()).collect() };
    let (per_hour, per_hour_ci) = mean_ci(&of("per_hour"));
    let (parts, _) = mean_ci(&of("parts"));
    let leads = of("lead_mean");
    let lead = (!leads.is_empty()).then(|| mean_ci(&leads));
    let per_parts = of("per_part");
    let per_part = (!per_parts.is_empty()).then(|| mean_ci(&per_parts).0);
    let wips = of("wip");
    let wip = (!wips.is_empty()).then(|| mean_ci(&wips).0.round() as u64);
    let problem = runs
        .iter()
        .find_map(|r| r["problem"].as_str().map(str::to_string));
    // Each lane's shares, averaged over the runs, by its place.
    let lanes = |group: &str, keys: &[&str]| -> Vec<Value> {
        let first = runs[0][group].as_array().cloned().unwrap_or_default();
        first
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let mut v = l.clone();
                for k in keys {
                    let xs: Vec<f64> = runs
                        .iter()
                        .filter_map(|r| r[group][i][*k].as_f64())
                        .collect();
                    v[*k] = json!(mean_ci(&xs).0);
                }
                v
            })
            .collect()
    };
    // The bottleneck most often, at its mean share.
    let mut found: Vec<(String, Vec<f64>)> = Vec::new();
    for r in runs {
        if let (Some(name), Some(busy)) = (
            r["bottleneck"]["name"].as_str(),
            r["bottleneck"]["busy"].as_f64(),
        ) {
            match found.iter_mut().find(|(n, _)| n == name) {
                Some((_, b)) => b.push(busy),
                None => found.push((name.to_string(), vec![busy])),
            }
        }
    }
    let bottleneck = found
        .iter()
        .max_by_key(|(_, b)| b.len())
        .map(|(name, b)| json!({ "name": name, "busy": mean_ci(b).0, "times": b.len() }));
    let mut out = runs[0].clone();
    out["reps"] = json!(reps);
    out["parts"] = json!(parts.round() as u64);
    out["per_hour"] = json!(per_hour);
    out["per_hour_ci"] = json!(per_hour_ci);
    out["lead_mean"] = lead.map_or(Value::Null, |l| json!(l.0));
    out["lead_ci"] = lead.map_or(Value::Null, |l| json!(l.1));
    out["per_part"] = per_part.map_or(Value::Null, |v| json!(v));
    out["wip"] = wip.map_or(Value::Null, |v| json!(v));
    for key in ["wip_mean", "lead_p95", "efficiency", "kwh_per_part"] {
        let xs = of(key);
        if !xs.is_empty() {
            out[key] = json!(mean_ci(&xs).0);
        }
    }
    // Each run's, by its seed: to set against another scenario's.
    out["rates"] = json!(of("per_hour"));
    out["problem"] = problem.map_or(Value::Null, |p| json!(p));
    out["bottleneck"] = bottleneck.unwrap_or(Value::Null);
    out["machine_lanes"] = json!(lanes("machine_lanes", &["utilization", "blocked"]));
    out["robot_lanes"] = json!(lanes("robot_lanes", &["work", "wait"]));
    out
}

/// Scenario `saved` run `reps` times and summed up: a comparison of one.
#[cfg(test)]
pub fn replicate(session: &Document, saved: &Value, seconds: f64, reps: usize) -> Value {
    let one = std::slice::from_ref(saved);
    compare(session, one, seconds, reps, 0.0, &Default::default())
        .expect("not stopped")
        .remove(0)
}

/// The most values a sweep tries.
pub const MOST_VALUES: usize = 12;

/// A sweep: scenario `base` run once for each of `values`, setting
/// component `object`'s setting `prop` to it — a station's cycle, a
/// buffer's capacity, how often a source feeds — each run `reps` times.
/// Each result is the replication's, with the value it was run at.
pub fn sweep(
    session: &Document,
    base: &Value,
    (object, prop): (&str, &str),
    values: &[f64],
    seconds: f64,
    reps: usize,
    progress: &crate::study::Progress,
) -> Result<Vec<Value>, String> {
    if values.is_empty() || values.len() > MOST_VALUES {
        return Err(format!("값은 1–{MOST_VALUES}개입니다"));
    }
    let role = base["cell"]
        .as_array()
        .and_then(|c| c.iter().find(|r| r["object"] == object))
        .ok_or("그 컴포넌트에는 셀 역할이 없습니다")?;
    // Only a setting the component has, and a number.
    if !role["props"][prop].is_number() {
        return Err(format!("{prop}: 이 컴포넌트에 없는 설정입니다"));
    }
    let name = role["name"].as_str().unwrap_or_default().to_string();
    let points: Vec<Value> = values
        .iter()
        .map(|v| {
            let mut s = crate::study::with_setting(base, object, prop, *v);
            s["name"] = json!(format!("{name} {prop}={v}"));
            s
        })
        .collect();
    let mut runs: Vec<Value> = crate::study::run_all(session, &points, seconds, reps, progress)?
        .iter()
        .zip(values)
        .map(|(runs, v)| {
            let mut out = summarise(runs);
            out["value"] = json!(v);
            out
        })
        .collect();
    crate::study::versus(&mut runs);
    Ok(runs)
}

/// The scenarios of the project file `project`, whole, and the scene they
/// are run in: the `.kreate` file `file`, or none.
pub fn open(
    project: &std::path::Path,
    file: Option<&str>,
) -> Result<(Document, Vec<Value>), String> {
    let text =
        std::fs::read_to_string(project).map_err(|e| format!("{}: {e}", project.display()))?;
    let all: Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", project.display()))?;
    let scenarios = all["scenarios"].as_array().cloned().unwrap_or_default();
    if scenarios.is_empty() {
        return Err(format!(
            "{}: 시나리오가 없습니다. 뷰어의 타임라인 ▸ 시나리오에서 저장하세요",
            project.display()
        ));
    }
    let assets: Vec<Value> = all["library"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v.get("custom").is_some() || v.get("robot_model").is_some())
        .cloned()
        .collect();
    let session = match file {
        Some(path) => {
            let f = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
            kreate_io::container::read(std::io::BufReader::new(f))
                .map_err(|e| format!("{path}: {e}"))?
                .document
        }
        None => Document::new(),
    };
    let whole = scenarios.iter().map(|s| with_assets(s, &assets)).collect();
    Ok((session, whole))
}

/// Each of `scenarios` run and summed up, set against the first: `reps`
/// times each or, with a `precision`, as often as it takes for its parts an
/// hour to be sure to within that share of them.
pub fn compare(
    session: &Document,
    scenarios: &[Value],
    seconds: f64,
    reps: usize,
    precision: f64,
    progress: &crate::study::Progress,
) -> Result<Vec<Value>, String> {
    use rayon::prelude::*;
    let mut results: Vec<Value> = if precision > 0.0 {
        scenarios
            .par_iter()
            .map(|s| {
                crate::study::until_sure(
                    session,
                    s,
                    seconds,
                    precision,
                    crate::study::MOST_RUNS,
                    progress,
                )
            })
            .collect::<Result<_, String>>()?
    } else {
        crate::study::run_all(session, scenarios, seconds, reps.clamp(1, 50), progress)?
            .iter()
            .map(|runs| summarise(runs))
            .collect()
    };
    crate::study::versus(&mut results);
    Ok(results)
}

/// `kynex compare`: runs every scenario in the project file and prints how
/// each did, side by side. The scene is the `.kreate` file `--file`, or
/// none: a cell laid out from the library alone.
pub fn run(args: Vec<String>) -> Result<(), String> {
    let mut project = crate::paths::default_project();
    let mut file = None;
    let mut hours = 1.0;
    let mut reps = 1;
    let mut precision = 0.0;
    let mut as_json = false;
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--project" => project = it.next().ok_or("--project needs a path")?.into(),
            "--file" => file = Some(it.next().ok_or("--file needs a path")?),
            "--hours" => {
                hours = it
                    .next()
                    .and_then(|h| h.parse::<f64>().ok())
                    .filter(|h| *h > 0.0 && *h <= 24.0)
                    .ok_or("--hours needs a number of hours, up to 24")?
            }
            "--reps" => {
                reps = it
                    .next()
                    .and_then(|r| r.parse::<usize>().ok())
                    .filter(|r| (1..=50).contains(r))
                    .ok_or("--reps needs a number of runs, 1 to 50")?
            }
            "--precision" => {
                precision = it
                    .next()
                    .and_then(|p| p.parse::<f64>().ok())
                    .filter(|p| (0.1..=50.0).contains(p))
                    .ok_or("--precision needs a per cent, 0.1 to 50")?
                    / 100.0
            }
            "--json" => as_json = true,
            a => return Err(format!("unknown argument {a:?}")),
        }
    }
    let (session, scenarios) = open(&project, file.as_deref())?;
    let results = compare(
        &session,
        &scenarios,
        hours * 3600.0,
        reps,
        precision,
        &crate::study::Progress::default(),
    )?;
    if as_json {
        for r in &results {
            println!("{r}");
        }
        return Ok(());
    }
    println!("{}", table(&results, hours));
    Ok(())
}

/// The comparison as a table of text.
fn table(results: &[Value], hours: f64) -> String {
    let pct = |v: f64| format!("{:.0}%", v * 100.0);
    let mean = |list: &Value, key: &str| {
        let l = list.as_array().cloned().unwrap_or_default();
        if l.is_empty() {
            0.0
        } else {
            l.iter().filter_map(|x| x[key].as_f64()).sum::<f64>() / l.len() as f64
        }
    };
    let rows: Vec<Vec<String>> = std::iter::once(
        [
            "시나리오",
            "장비",
            "완성",
            "시간당",
            "장비 가동률",
            "로봇 대기",
            "리드타임",
            "병목",
            "알람",
        ]
        .map(String::from)
        .to_vec(),
    )
    .chain(results.iter().map(|r| {
        vec![
            r["name"].as_str().unwrap_or_default().to_string(),
            r["machines"].as_u64().unwrap_or(0).to_string(),
            r["parts"].as_u64().unwrap_or(0).to_string(),
            format!("{:.1}", r["per_hour"].as_f64().unwrap_or(0.0)),
            pct(mean(&r["machine_lanes"], "utilization")),
            pct(mean(&r["robot_lanes"], "wait")),
            r["lead_mean"]
                .as_f64()
                .map_or("-".to_string(), |l| format!("{l:.0} s")),
            r["bottleneck"]["name"]
                .as_str()
                .map_or("-".to_string(), |n| {
                    format!(
                        "{n} {}",
                        pct(r["bottleneck"]["busy"].as_f64().unwrap_or(0.0))
                    )
                }),
            r["alarm"].as_str().unwrap_or("-").to_string(),
        ]
    }))
    .collect();
    // Hangul takes two columns of a terminal.
    let width = |s: &str| {
        s.chars()
            .map(|c| {
                if ('\u{1100}'..='\u{d7a3}').contains(&c) {
                    2
                } else {
                    1
                }
            })
            .sum::<usize>()
    };
    let columns = rows[0].len();
    let widths: Vec<usize> = (0..columns)
        .map(|i| rows.iter().map(|r| width(&r[i])).max().unwrap_or(0))
        .collect();
    let mut out = format!("{hours}시간 실행\n");
    for row in &rows {
        let cells: Vec<String> = row
            .iter()
            .enumerate()
            .map(|(i, cell)| {
                let pad = " ".repeat(widths[i] - width(cell));
                // The name and the alarm read left to right; numbers line up right.
                if i == 0 || i == columns - 1 {
                    format!("{cell}{pad}")
                } else {
                    format!("{pad}{cell}")
                }
            })
            .collect();
        out += cells.join("  ").trim_end();
        out.push('\n');
    }
    out
}

fn failed(name: &str, why: &str) -> Value {
    json!({ "name": name, "ok": false, "alarm": why })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::study::Progress;

    /// A line of the library's flow equipment, its station's time `cycle`,
    /// saved as a scenario.
    fn line(name: &str, cycle: f64) -> Value {
        let mut library = Library::default();
        for (template, x) in [
            ("flow_source", 0.0),
            ("flow_station", 2.0),
            ("flow_sink", 4.0),
        ] {
            library.handle(
                &json!({"op": "place", "template": template, "at": [x, 0.0, 0.0]}).to_string(),
            );
        }
        let mut doc = Document::new();
        library.apply(&mut doc);
        let mut cell = Cell::default();
        let roles = library.roles();
        for (uid, item, kind) in &roles {
            cell.ensure(*uid, item.clone(), *kind);
        }
        let ask = |cell: &mut Cell, req: Value| {
            let a: Value = serde_json::from_str(&cell.handle(&doc, &req.to_string())).unwrap();
            assert_eq!(a["ok"], true, "{a}");
        };
        let u: Vec<String> = roles.iter().map(|r| r.0.to_string()).collect();
        ask(
            &mut cell,
            json!({"op": "role", "object": u[0], "kind": "source", "props": {"feed": 10.0}}),
        );
        ask(
            &mut cell,
            json!({"op": "role", "object": u[1], "kind": "station", "props": {"cycle": cycle}}),
        );
        ask(
            &mut cell,
            json!({"op": "flow_next", "object": u[0], "next": [u[1]]}),
        );
        ask(
            &mut cell,
            json!({"op": "flow_next", "object": u[1], "next": [u[2]]}),
        );
        snapshot(name, Vec::new(), cell.to_saved(), library.to_saved())
    }

    #[test]
    fn a_flow_alone_is_a_scenario_compared_by_its_parts_and_bottleneck() {
        let slow = simulate(&Document::new(), &line("느린 공정", 30.0), 600.0);
        let quick = simulate(&Document::new(), &line("빠른 공정", 8.0), 600.0);
        assert_eq!(slow["ok"], true, "{slow}");
        // A part every 30 s, or every 10 s as the source feeds them.
        let (a, b) = (
            slow["parts"].as_u64().unwrap(),
            quick["parts"].as_u64().unwrap(),
        );
        assert!((18..=20).contains(&a), "{slow}");
        assert!((57..=60).contains(&b), "{quick}");
        assert!(slow["lead_mean"].as_f64().unwrap() > 30.0);
        // The slow station is the bottleneck, always at work.
        assert_eq!(slow["bottleneck"]["name"], "공정 스테이션 1");
        assert!(
            slow["bottleneck"]["busy"].as_f64().unwrap() > 0.95,
            "{slow}"
        );
        let text = table(&[slow, quick], 600.0 / 3600.0);
        assert!(
            text.contains("병목") && text.contains("공정 스테이션 1"),
            "{text}"
        );
    }

    #[test]
    fn a_sweep_runs_the_line_at_each_value_of_one_setting() {
        let base = line("기준", 10.0);
        let station = base["cell"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["kind"] == "station")
            .unwrap()["object"]
            .as_str()
            .unwrap()
            .to_string();
        let runs = sweep(
            &Document::new(),
            &base,
            (&station, "cycle"),
            &[5.0, 20.0, 30.0],
            600.0,
            1,
            &Progress::default(),
        )
        .unwrap();
        assert_eq!(runs.len(), 3);
        let rate: Vec<f64> = runs
            .iter()
            .map(|r| r["per_hour"].as_f64().unwrap())
            .collect();
        // Fed every 10 s: 5 s keeps up with the source, 20 s and 30 s set the pace.
        assert!(
            rate[0] > 330.0 && rate[1] < 190.0 && rate[2] < 130.0,
            "{rate:?}"
        );
        assert_eq!(runs[1]["value"], 20.0);
        assert!(runs[1]["name"].as_str().unwrap().contains("cycle=20"));
        // A setting the station has not, or no values: said.
        assert!(sweep(
            &Document::new(),
            &base,
            (&station, "nonsense"),
            &[1.0],
            60.0,
            1,
            &Progress::default(),
        )
        .is_err());
        assert!(sweep(
            &Document::new(),
            &base,
            (&station, "cycle"),
            &[],
            60.0,
            1,
            &Progress::default()
        )
        .is_err());
    }

    #[test]
    fn runs_repeated_with_their_own_seeds_give_a_mean_and_its_interval() {
        let mut saved = line("들쭉날쭉", 9.0);
        // The station's times exponential about 9 s.
        for role in saved["cell"].as_array_mut().unwrap() {
            if role["kind"] == "station" {
                role["props"]["dist"] = json!(4);
            }
        }
        let r = replicate(&Document::new(), &saved, 1800.0, 5);
        assert_eq!(r["reps"], 5);
        let (rate, ci) = (
            r["per_hour"].as_f64().unwrap(),
            r["per_hour_ci"].as_f64().unwrap(),
        );
        // Fed every 10 s, worked about every 9: under 360 an hour, and the
        // runs differ.
        assert!(rate > 250.0 && rate < 360.0, "{r}");
        assert!(ci > 0.0 && ci < 40.0, "{r}");
        // The same seeds, the same answer.
        let again = replicate(&Document::new(), &saved, 1800.0, 5);
        assert_eq!(again["per_hour"], r["per_hour"]);
        // Fixed times vary not at all.
        let fixed = replicate(&Document::new(), &line("고정", 9.0), 1800.0, 3);
        assert!(fixed["per_hour_ci"].as_f64().unwrap() < 1e-9, "{fixed}");
    }

    #[test]
    fn shared_project_assets_merge_into_lightweight_scenarios() {
        let scenario = json!({
            "name": "s1",
            "library": [{"id": 1, "template": "custom_1"}],
            "cell": [],
            "programs": []
        });
        let assets = vec![
            json!({"custom": {"key": "custom_1", "name": "Part"}}),
            json!({"robot_model": {"key": "robot_1", "name": "Bot"}}),
        ];
        let merged = with_assets(&scenario, &assets);
        let list = merged["library"].as_array().unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0]["custom"]["key"], "custom_1");
        assert_eq!(list[1]["robot_model"]["key"], "robot_1");
        assert_eq!(list[2]["id"], 1);
        // Calling again does not duplicate assets.
        let again = with_assets(&merged, &assets);
        assert_eq!(again["library"].as_array().unwrap().len(), 3);
    }
}
