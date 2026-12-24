use super::*;
use crate::cell::Cell;
use crate::library::Library;

/// Flow equipment in a line, each linked to the next, saved as a scenario:
/// (template, kind, settings). And what each is called by, in order.
fn line(items: &[(&str, &str, Value)]) -> (Value, Vec<String>) {
    let mut library = Library::default();
    for (k, (template, _, _)) in items.iter().enumerate() {
        library.handle(
            &json!({"op": "place", "template": template, "at": [2.0 * k as f64, 0.0, 0.0]})
                .to_string(),
        );
    }
    let mut doc = Document::new();
    library.apply(&mut doc);
    let mut cell = Cell::default();
    let roles = library.roles();
    for (uid, item, kind) in &roles {
        cell.ensure(*uid, item.clone(), *kind);
    }
    let ids: Vec<String> = roles.iter().map(|r| r.0.to_string()).collect();
    let mut ask = |req: Value| {
        let a: Value = serde_json::from_str(&cell.handle(&doc, &req.to_string())).unwrap();
        assert_eq!(a["ok"], true, "{a}");
    };
    for (id, (_, kind, props)) in ids.iter().zip(items) {
        ask(json!({"op": "role", "object": id, "kind": kind, "props": props}));
    }
    for w in ids.windows(2) {
        ask(json!({"op": "flow_next", "object": w[0], "next": [w[1]]}));
    }
    (
        scenario::snapshot("줄", Vec::new(), cell.to_saved(), library.to_saved()),
        ids,
    )
}

/// A source every `feed` seconds, a station of `first` seconds and one of
/// `second`, all at random.
fn two_stations(feed: f64, first: f64, second: f64) -> (Value, Vec<String>) {
    let station = |cycle: f64| json!({"cycle": cycle, "dist": 4, "capacity": 5});
    line(&[
        (
            "flow_source",
            "source",
            json!({"feed": feed, "dist": 4, "capacity": 5}),
        ),
        ("flow_station", "station", station(first)),
        ("flow_station", "station", station(second)),
        ("flow_sink", "sink", json!({})),
    ])
}

fn runs_of(saved: &Value, reps: usize) -> Value {
    scenario::replicate(&Document::new(), saved, 3600.0, reps)
}

#[test]
fn a_series_settles_where_it_stops_climbing() {
    let noise = |k: usize| ((k * 7919) % 13) as f64 / 13.0 - 0.5;
    // Climbs for 20, then level.
    let climbs: Vec<f64> = (0..120).map(|k| (k as f64).min(20.0) + noise(k)).collect();
    let d = settled_at(&climbs).unwrap();
    assert!((17..=22).contains(&d), "{d}");
    // Level from the start; and never level.
    let level: Vec<f64> = (0..120).map(|k| 5.0 + noise(k)).collect();
    assert!(settled_at(&level).unwrap() < 12);
    let never: Vec<f64> = (0..120).map(|k| k as f64).collect();
    assert_eq!(settled_at(&never), None);
}

#[test]
fn a_line_that_settles_says_when_and_one_overrun_that_it_does_not() {
    let progress = Progress::default();
    let (saved, _) = two_stations(20.0, 10.0, 12.0);
    let w = warmup(&Document::new(), &saved, 7200.0, 6, &progress).unwrap();
    assert_eq!(w["settled"], true, "{w}");
    assert!(w["warmup"].as_f64().unwrap() <= 1800.0, "{w}");
    assert_eq!(w["wip"].as_array().unwrap().len(), STRETCHES);
    assert_eq!(progress.done.load(Ordering::Relaxed), 6);
    // Fed twice as fast as it is worked, with all the room in the world.
    let (over, _) = line(&[
        ("flow_source", "source", json!({"feed": 5.0})),
        (
            "flow_station",
            "station",
            json!({"cycle": 10.0, "capacity": 10000}),
        ),
        ("flow_sink", "sink", json!({})),
    ]);
    let w = warmup(&Document::new(), &over, 7200.0, 2, &progress).unwrap();
    assert_eq!(w["settled"], false, "{w}");
    assert!(w["warmup"].is_null());
}

#[test]
fn runs_go_on_until_their_mean_is_sure_enough() {
    let progress = Progress::default();
    let (saved, _) = two_stations(15.0, 10.0, 14.0);
    let r = until_sure(&Document::new(), &saved, 3600.0, 0.03, 60, &progress).unwrap();
    let (mean, ci) = (
        r["per_hour"].as_f64().unwrap(),
        r["per_hour_ci"].as_f64().unwrap(),
    );
    assert_eq!(r["sure"]["reached"], true, "{r}");
    assert!(ci <= 0.03 * mean, "{mean} ±{ci}");
    let reps = r["reps"].as_u64().unwrap();
    assert!(reps > FIRST_RUNS as u64 && reps <= 60, "{reps}");
    // Nothing left to chance: the fewest there are.
    let (fixed, _) = line(&[
        ("flow_source", "source", json!({"feed": 10.0})),
        ("flow_sink", "sink", json!({})),
    ]);
    let r = until_sure(&Document::new(), &fixed, 600.0, 0.01, 60, &progress).unwrap();
    assert_eq!(r["reps"], FIRST_RUNS as u64);
    // Stopped: no more of it.
    progress.stop.store(true, Ordering::Relaxed);
    assert!(until_sure(&Document::new(), &saved, 3600.0, 0.03, 60, &progress).is_err());
}

/// Two variants a hair apart: apart from one another by far less than each
/// varies from run to run, and still surely so, run by run. The second
/// station sets the pace, fed faster than it works.
#[test]
fn a_small_difference_shows_run_by_run() {
    let mut results = vec![
        runs_of(&two_stations(8.0, 7.0, 14.0).0, 8),
        runs_of(&two_stations(8.0, 7.0, 13.6).0, 8),
        runs_of(&two_stations(8.0, 7.0, 14.0).0, 8),
    ];
    versus(&mut results);
    assert!(results[0]["vs"].is_null());
    let vs = &results[1]["vs"];
    let (diff, ci) = (vs["diff"].as_f64().unwrap(), vs["ci"].as_f64().unwrap());
    let alone = results[0]["per_hour_ci"].as_f64().unwrap();
    assert!(vs["sure"] == true && diff > 0.0, "{vs}");
    assert!(diff < alone, "within what each varies by: {diff} {alone}");
    assert!(ci < 0.5 * alone, "{ci} {alone}");
    // The same again: no difference, and none claimed.
    assert_eq!(results[2]["vs"]["diff"], 0.0);
    assert_eq!(results[2]["vs"]["sure"], false);
}

#[test]
fn the_slowest_station_is_the_one_worth_speeding_up() {
    let (saved, ids) = two_stations(12.0, 6.0, 14.0);
    let progress = Progress::default();
    let s = sensitivity(&Document::new(), &saved, 7200.0, 6, 0.1, &progress).unwrap();
    let rows = s["rows"].as_array().unwrap();
    assert_eq!(rows[0]["object"], ids[2].as_str(), "{s}");
    assert_eq!(rows[0]["prop"], "cycle");
    assert_eq!(rows[0]["sure"], true, "{s}");
    let share = rows[0]["share"].as_f64().unwrap();
    assert!((0.05..0.13).contains(&share), "{share}");
    // The quick one: next to nothing.
    let quick = rows
        .iter()
        .find(|r| r["object"] == ids[1].as_str() && r["prop"] == "cycle")
        .unwrap();
    assert!(quick["share"].as_f64().unwrap() < share / 3.0, "{quick}");
    assert_eq!(
        progress.done.load(Ordering::Relaxed),
        progress.of.load(Ordering::Relaxed)
    );
}

#[test]
fn a_setting_of_a_station_with_a_time_for_each_product_changes_them_all() {
    let (mut saved, ids) = two_stations(12.0, 6.0, 14.0);
    for r in saved["cell"].as_array_mut().unwrap() {
        if r["object"] == ids[1].as_str() {
            r["cycles"] = json!([6.0, 0.0, 12.0]);
        }
    }
    let s = with_setting(&saved, &ids[1], "cycle", 3.0);
    let r = s["cell"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["object"] == ids[1].as_str())
        .unwrap();
    assert_eq!(r["props"]["cycle"], 3.0);
    assert_eq!(r["cycles"], json!([3.0, 0.0, 6.0]));
}

fn search(goal: Goal, least_rate: f64, tries: usize) -> Search {
    Search {
        goal,
        least_rate,
        tries,
        seconds: 1800.0,
        reps: 2,
    }
}

fn vary(object: &str, prop: &str, from: f64, to: f64, step: f64) -> Vary {
    Vary::of(&json!({"object": object, "prop": prop, "from": from, "to": to, "step": step}))
        .unwrap()
}

#[test]
fn every_combination_is_tried_where_there_are_few() {
    let (saved, ids) = two_stations(12.0, 10.0, 10.0);
    let v = [
        vary(&ids[1], "cycle", 6.0, 12.0, 3.0),
        vary(&ids[2], "cycle", 6.0, 12.0, 3.0),
    ];
    let o = optimise(
        &Document::new(),
        &saved,
        &v,
        search(Goal::Rate, 0.0, 50),
        &Progress::default(),
    )
    .unwrap();
    assert_eq!((&o["tried"], &o["whole"]), (&json!(9), &json!(true)));
    assert_eq!(o["found"], true);
    assert_eq!(o["rows"][0]["values"], json!([6.0, 6.0]), "{o}");
    assert!(o["vs"]["diff"].as_f64().unwrap() >= 0.0);
    // The least lead time that still makes so many an hour; and more than
    // any can: said.
    let o = optimise(
        &Document::new(),
        &saved,
        &v,
        search(Goal::Lead, 1e6, 50),
        &Progress::default(),
    )
    .unwrap();
    assert_eq!(o["found"], false);
}

#[test]
fn a_great_many_combinations_are_searched_not_all_run() {
    let (saved, ids) = two_stations(12.0, 20.0, 20.0);
    // 41 × 41 × 10: the best is both as quick as they go.
    let v = [
        vary(&ids[1], "cycle", 4.0, 24.0, 0.5),
        vary(&ids[2], "cycle", 4.0, 24.0, 0.5),
        vary(&ids[2], "capacity", 1.0, 10.0, 1.0),
    ];
    let progress = Progress::default();
    let o = optimise(
        &Document::new(),
        &saved,
        &v,
        search(Goal::Lead, 200.0, 60),
        &progress,
    )
    .unwrap();
    assert_eq!(o["whole"], false);
    assert!(o["tried"].as_u64().unwrap() <= 60, "{}", o["tried"]);
    assert_eq!(o["found"], true);
    let best = &o["rows"][0];
    let values: Vec<f64> = serde_json::from_value(best["values"].clone()).unwrap();
    assert!(values[0] <= 6.0 && values[1] <= 6.0, "{values:?}");
    assert!(best["per_hour"].as_f64().unwrap() >= 200.0);
    assert!(o["vs"]["sure"] == true, "{}", o["vs"]);
}

#[test]
fn what_cannot_be_varied_is_refused() {
    for (v, why) in [
        (
            json!({"object": "1", "prop": "cycle", "from": 5, "to": 1, "step": 1}),
            "범위",
        ),
        (
            json!({"object": "1", "prop": "cycle", "from": 0, "to": 1000, "step": 1}),
            "까지",
        ),
        (json!({"object": "1", "prop": "cycle", "from": 0}), "숫자"),
        (
            json!({"prop": "cycle", "from": 0, "to": 1, "step": 1}),
            "object",
        ),
    ] {
        let e = Vary::of(&v).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    let (saved, ids) = two_stations(12.0, 10.0, 10.0);
    let none = optimise(
        &Document::new(),
        &saved,
        &[vary(&ids[1], "nonsense", 0.0, 1.0, 1.0)],
        search(Goal::Rate, 0.0, 10),
        &Progress::default(),
    );
    assert!(none.unwrap_err().contains("없는 설정"));
    // And read off a command line.
    let v = vary_of_text(&saved, "공정 스테이션 1:cycle=5..8/1").unwrap();
    assert_eq!(v, vary(&ids[1], "cycle", 5.0, 8.0, 1.0));
    assert!(vary_of_text(&saved, "공정 스테이션 1:cycle=5-8").is_err());
}
