use std::time::Duration;

use super::*;

fn ask(cell: &mut Cell, doc: &Document, req: Value) -> Value {
    let a: Value = serde_json::from_str(&cell.handle(doc, &req.to_string())).unwrap();
    assert_eq!(a["ok"], true, "{req}: {a}");
    a
}

/// The library's equipment `items` (template, where, its settings) placed,
/// each linked on to the next, and started.
fn line(items: &[(&str, [f64; 2], Value)]) -> (Document, Cell, Vec<u64>) {
    let mut library = crate::library::Library::default();
    for (template, at, _) in items {
        library.handle(
            &json!({"op": "place", "template": template, "at": [at[0], at[1], 0.0]}).to_string(),
        );
    }
    let mut doc = Document::new();
    library.apply(&mut doc);
    let mut cell = Cell::default();
    let mut uids = Vec::new();
    for (k, (uid, name, kind)) in library.roles().into_iter().enumerate() {
        cell.ensure(uid, name, kind);
        ask(
            &mut cell,
            &doc,
            json!({"op": "role", "object": uid.to_string(), "kind": kind.tag(), "props": items[k].2}),
        );
        uids.push(uid);
    }
    let flow: Vec<u64> = items
        .iter()
        .zip(&uids)
        .filter(|((t, ..), _)| t.starts_with("flow_") || *t == "conveyor")
        .map(|(_, u)| *u)
        .collect();
    for w in flow.windows(2) {
        ask(
            &mut cell,
            &doc,
            json!({"op": "flow_next", "object": w[0].to_string(), "next": [w[1].to_string()]}),
        );
    }
    (doc, cell, uids)
}

/// Runs the flow for `seconds`, the clock moved on `step` at a time.
fn run(cell: &mut Cell, doc: &Document, seconds: f64, step: f64) {
    ask(cell, doc, json!({"op": "flow", "action": "start"}));
    let start = Instant::now();
    let mut t = 0.0;
    cell.tick(doc, t, start);
    while t < seconds {
        t = (t + step).min(seconds);
        cell.tick(doc, t, start + Duration::from_secs_f64(t));
    }
}

/// A station always fed works one cycle straight after another: as many as
/// its time goes into the run, however the clock is moved on.
#[test]
fn a_cycle_takes_just_its_time() {
    for step in [0.05, 0.3, 7.0, 3600.0] {
        let (doc, mut cell, u) = line(&[
            ("flow_source", [0.0, 0.0], json!({"feed": 1.0})),
            ("flow_station", [2.0, 0.0], json!({"cycle": 3.03})),
            ("flow_sink", [4.0, 0.0], json!({})),
        ]);
        run(&mut cell, &doc, 3600.0, step);
        let s = &cell.stations[&u[1]];
        // The first part is there after a moment's way; then 3.03 s each.
        assert_eq!(s.made, 1187, "step {step}");
        let made = s.made as f64 * 3.03;
        assert!(s.busy >= made && s.busy < made + 3.03, "step {step}: {s:?}");
        // All its time is one thing or another.
        let all = s.busy + s.starved + s.blocked + s.down + s.maint + s.rested;
        assert!((all - 3600.0).abs() < 1e-6, "step {step}: {all}");
    }
}

/// Belts, AMRs, people, breakdowns, a calendar and random times: the same
/// run, however fast it is played.
#[test]
fn a_run_is_the_same_at_any_speed() {
    let figures = |step: f64| {
        let (doc, mut cell, u) = line(&[
            ("flow_source", [0.0, 0.0], json!({"feed": 9.0, "dist": 4})),
            ("conveyor", [2.0, 0.0], json!({"speed": 0.3})),
            (
                "flow_station",
                [4.0, 0.0],
                json!({"cycle": 8.0, "dist": 3, "spread": 2.0, "mtbf": 300.0, "mttr": 40.0, "crew": 1}),
            ),
            ("flow_buffer", [8.0, 0.0], json!({"capacity": 5})),
            (
                "flow_station",
                [12.0, 0.0],
                json!({"cycle": 7.0, "dist": 2, "spread": 3.0, "scrap": 0.05}),
            ),
            ("flow_sink", [16.0, 0.0], json!({})),
            ("operator", [4.0, 3.0], json!({})),
            ("amr", [6.0, -3.0], json!({"battery": 20.0, "charge": 5.0})),
            ("amr_stop", [8.0, -1.5], json!({})),
            ("amr_stop", [12.0, -1.5], json!({})),
            ("amr_stop", [6.0, -3.0], json!({"charger": 1})),
        ]);
        ask(
            &mut cell,
            &doc,
            json!({"op": "flow_carrier", "object": u[3].to_string(), "to": u[4].to_string(), "by": 1}),
        );
        ask(
            &mut cell,
            &doc,
            json!({"op": "flow_settings", "work": 20.0, "rest": 5.0, "warmup": 200.0}),
        );
        run(&mut cell, &doc, 5400.0, step);
        let mut s = cell.flow_summary();
        // The chart's points are where the run was looked at.
        s.as_object_mut().unwrap().remove("series");
        let lives: Vec<(u64, u64, String)> = u
            .iter()
            .filter_map(|o| Some((*o, cell.stations.get(o)?)))
            .map(|(o, s)| {
                (
                    o,
                    s.made,
                    format!("{:.4} {:.4} {:.4}", s.busy, s.down, s.starved),
                )
            })
            .collect();
        (s["sunk"].as_u64().unwrap(), lives, s)
    };
    let base = figures(0.25);
    assert!(base.0 > 100, "{:?}", base.2);
    for step in [0.033, 2.5, 60.0] {
        let other = figures(step);
        assert_eq!(base.1, other.1, "step {step}");
        assert_eq!(base.0, other.0, "step {step}");
        let lead = |f: &Value| f["lead_mean"].as_f64().unwrap();
        assert!((lead(&base.2) - lead(&other.2)).abs() < 1e-6, "step {step}");
    }
}

/// A part sent on the moment it comes sets out from there, not from where
/// it was last looked at on its way: its time is its way over its speed.
#[test]
fn a_part_sent_on_at_once_sets_out_from_where_it_came() {
    for step in [0.05, 1.7, 3600.0] {
        let (doc, mut cell, _) = line(&[
            (
                "flow_source",
                [0.0, 0.0],
                json!({"feed": 100.0, "speed": 0.5}),
            ),
            ("flow_buffer", [10.0, 0.0], json!({"speed": 0.5})),
            ("flow_buffer", [20.0, 0.0], json!({"speed": 0.5})),
            ("flow_sink", [30.0, 0.0], json!({})),
        ]);
        run(&mut cell, &doc, 3600.0, step);
        let lead = cell.flow_summary()["lead_mean"].as_f64().unwrap();
        // Thirty metres at half a metre a second; the tops not all level.
        assert!((60.0..60.5).contains(&lead), "step {step}: {lead}");
    }
}
