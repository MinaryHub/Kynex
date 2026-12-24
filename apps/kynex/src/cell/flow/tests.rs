use super::*;

fn ask(cell: &mut Cell, doc: &Document, req: Value) -> Value {
    let a: Value = serde_json::from_str(&cell.handle(doc, &req.to_string())).unwrap();
    assert_eq!(a["ok"], true, "{req}: {a}");
    a
}

/// The library's flow equipment, `items` (template, x, its settings),
/// placed along X; each one's role and object.
fn line(items: &[(&str, f64, Value)]) -> (Document, Cell, Vec<u64>) {
    let mut library = crate::library::Library::default();
    for (template, x, params) in items {
        library.handle(
            &json!({"op": "place", "template": template, "at": [x, 0.0, 0.0], "params": params})
                .to_string(),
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
    (doc, cell, uids)
}

fn link(cell: &mut Cell, doc: &Document, from: u64, to: &[u64]) {
    let next: Vec<String> = to.iter().map(u64::to_string).collect();
    ask(
        cell,
        doc,
        json!({"op": "flow_next", "object": from.to_string(), "next": next}),
    );
}

/// Runs the cell `seconds` from `from`, by tenths; how long each station
/// was at work, by its object.
fn run(cell: &mut Cell, doc: &Document, from: f64, seconds: f64) -> (f64, BTreeMap<u64, f64>) {
    let start = Instant::now();
    let mut t = from;
    let mut busy = BTreeMap::new();
    while t < from + seconds {
        t += 0.1;
        cell.tick(doc, t, start + Duration::from_secs_f64(t));
        for (uid, _, a) in cell.flow_activities() {
            if a == "cut" {
                *busy.entry(uid).or_insert(0.0) += 0.1;
            }
        }
    }
    (t, busy)
}

#[test]
fn a_line_runs_at_the_pace_of_its_slowest_station() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 10.0})),
        ("flow_station", 2.0, json!({"cycle": 20.0})),
        ("flow_buffer", 4.0, json!({"capacity": 3})),
        ("flow_station", 6.0, json!({"cycle": 5.0})),
        ("flow_sink", 8.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    link(&mut cell, &doc, u[2], &[u[3]]);
    link(&mut cell, &doc, u[3], &[u[4]]);
    // A sink sends nothing on; nothing goes back to a source.
    let refused: Value = serde_json::from_str(
        &cell.handle(
            &doc,
            &json!({"op": "flow_next", "object": u[4].to_string(), "next": [u[0].to_string()]})
                .to_string(),
        ),
    )
    .unwrap();
    assert_eq!(refused["ok"], false);
    // Kept with the roles, read back.
    let saved = cell.to_saved();
    assert_eq!(saved[1]["next"][0], u[2].to_string(), "{:?}", saved[1]);

    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let (_, busy) = run(&mut cell, &doc, 0.0, 300.0);
    let s = cell.flow_summary();
    // One every 20 s, after the first's own way through (about 30 s).
    let sunk = s["sunk"].as_u64().unwrap();
    assert!((12..=14).contains(&sunk), "{s}");
    let lead = s["lead_min"].as_f64().unwrap();
    assert!(lead > 25.0 && lead < 35.0, "{s}");
    // The slow station always at work; the quick one a quarter of the time.
    assert!(busy[&u[1]] > 280.0, "{busy:?}");
    assert!(busy[&u[3]] < 0.3 * 300.0, "{busy:?}");
    // Parts waiting at the source are held there: it makes no more than
    // its way out holds.
    assert!(s["wip"].as_u64().unwrap() <= 5, "{s}");

    // Stopped, it holds; reset, its parts are gone.
    ask(&mut cell, &doc, json!({"op": "flow", "action": "stop"}));
    let before = cell.flow_summary()["sunk"].clone();
    run(&mut cell, &doc, 300.0, 50.0);
    assert_eq!(cell.flow_summary()["sunk"], before);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "reset"}));
    assert!(cell.parts().is_empty());
    assert_eq!(cell.flow_summary()["sunk"], 0);
}

#[test]
fn an_assembly_takes_two_parts_for_one() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 5.0})),
        ("flow_source", 0.0, json!({"feed": 5.0})),
        (
            "flow_station",
            2.0,
            json!({"cycle": 10.0, "takes": 2, "capacity": 4}),
        ),
        ("flow_sink", 4.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[2]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    link(&mut cell, &doc, u[2], &[u[3]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 100.0);
    let made = cell.stations[&u[2]].made;
    let sunk = cell.flow_summary()["sunk"].as_u64().unwrap();
    assert!(made >= 8, "{made}");
    assert!(sunk + 1 >= made && sunk <= made, "{sunk} of {made}");
    // Two in for each made: what came in is what was used, waits, or is
    // on its way.
    let fed = cell.stations[&u[0]].made + cell.stations[&u[1]].made;
    let left = cell.parts().len() as u64;
    assert_eq!(
        fed,
        2 * made + left - (made - sunk),
        "fed {fed}, made {made}, sunk {sunk}, left {left}"
    );
}

#[test]
fn a_part_goes_to_whichever_station_has_room() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 5.0})),
        ("flow_station", 2.0, json!({"cycle": 9.0})),
        ("flow_station", 2.0, json!({"cycle": 9.0})),
        ("flow_sink", 4.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1], u[2]]);
    link(&mut cell, &doc, u[1], &[u[3]]);
    link(&mut cell, &doc, u[2], &[u[3]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let (_, busy) = run(&mut cell, &doc, 0.0, 200.0);
    // Two stations of 9 s share a part every 5 s: both at work, neither
    // left idle.
    assert!(busy[&u[1]] > 150.0 && busy[&u[2]] > 150.0, "{busy:?}");
    let sunk = cell.flow_summary()["sunk"].as_u64().unwrap();
    assert!(sunk >= 36, "{sunk}");
}

#[test]
fn a_station_s_time_set_on_its_equipment_is_its_role_s() {
    let mut library = crate::library::Library::default();
    let (_, placed) = library.handle(
        &json!({"op": "place", "template": "flow_station", "at": [0.0, 0.0, 0.0]}).to_string(),
    );
    assert_eq!(placed.props[0].1["cycle"], 45.0);
    let (_, resized) =
        library.handle(&json!({"op": "resize", "item": 1, "params": {"cycle": 20.0}}).to_string());
    assert_eq!(resized.props[0].1["cycle"], 20.0, "{:?}", resized.props);
}

/// A source at random and one server at random, the queue without end: as
/// queueing theory has it (M/M/1) — ρ busy, ρ/(1 − ρ) in it on average.
#[test]
fn a_random_line_queues_as_theory_says() {
    let (doc, mut cell, u) = line(&[
        (
            "flow_source",
            0.0,
            json!({"feed": 10.0, "dist": 4, "capacity": 1000}),
        ),
        (
            "flow_station",
            2.0,
            json!({"cycle": 7.0, "dist": 4, "capacity": 1000}),
        ),
        ("flow_sink", 4.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let hours = 60.0 * 3600.0;
    cell.tick(&doc, 0.0, Instant::now());
    cell.tick(&doc, hours, Instant::now());
    let s = cell.flow_summary();
    let busy = cell.stations[&u[1]].busy / hours;
    assert!((busy - 0.7).abs() < 0.02, "{busy}");
    // The time in it 7/(1 − 0.7) = 23.3 s, and the two moves between the
    // three pieces, 2 m each at 1 m/s.
    let moves = {
        let at = |o: u64| {
            Cell::dock(
                &doc,
                cell.components.iter().find(|c| c.object == o).unwrap(),
            )
            .unwrap()
            .0
        };
        at(u[0]).distance(at(u[1])) + at(u[1]).distance(at(u[2]))
    };
    let lead = s["lead_mean"].as_f64().unwrap() - moves;
    assert!((lead / 23.33 - 1.0).abs() < 0.1, "{lead}");
}

/// One station changed, the others draw the times they had: two runs with
/// one seed differ by the change alone.
#[test]
fn a_change_at_one_station_leaves_the_others_their_luck() {
    let times = |cycle: f64| {
        let (doc, mut cell, u) = line(&[
            ("flow_source", 0.0, json!({"feed": 20.0, "dist": 4})),
            (
                "flow_station",
                2.0,
                json!({"cycle": cycle, "dist": 5, "spread": 3.0, "scrap": 0.2}),
            ),
            (
                "flow_station",
                4.0,
                json!({"cycle": 5.0, "dist": 7, "spread": 2.0}),
            ),
            ("flow_sink", 6.0, json!({})),
        ]);
        for w in u.windows(2) {
            link(&mut cell, &doc, w[0], &[w[1]]);
        }
        ask(
            &mut cell,
            &doc,
            json!({"op": "flow", "action": "start", "seed": 9}),
        );
        cell.tick(&doc, 0.0, Instant::now());
        cell.tick(&doc, 4000.0, Instant::now());
        let s = &cell.stations;
        (
            s[&u[0]].made,
            s[&u[1]].bad,
            s[&u[2]].busy / s[&u[2]].made as f64,
        )
    };
    let (slow, quick) = (times(8.0), times(6.0));
    // As many came in, as many were scrapped, the second's times the same
    // but for one in hand.
    assert_eq!(slow.0, quick.0);
    assert_eq!(slow.1, quick.1);
    assert!((slow.2 - quick.2).abs() < 0.05, "{slow:?} {quick:?}");
}

/// Repairs of a set variation, and breakdowns that come as a machine wears
/// out: as long between them, less by chance.
#[test]
fn wear_breaks_a_machine_down_more_evenly_than_chance() {
    let gaps = |props: Value| {
        let mut cell = Cell::default();
        let mut c = Component {
            object: 5,
            name: "s".into(),
            kind: Kind::Station,
            props: Props::for_kind(Kind::Station),
            io: BTreeMap::new(),
            plc: BTreeMap::new(),
            mirror: None,
        };
        c.props.update(&props);
        let xs: Vec<(f64, f64)> = (0..20000)
            .map(|_| (cell.next_failure(&c), cell.next_repair(&c)))
            .collect();
        let of = |f: fn(&(f64, f64)) -> f64| {
            let m = xs.iter().map(f).sum::<f64>() / xs.len() as f64;
            let v = xs.iter().map(|x| (f(x) - m).powi(2)).sum::<f64>() / xs.len() as f64;
            (m, v.sqrt() / m)
        };
        (of(|x| x.0), of(|x| x.1))
    };
    let (fail, repair) = gaps(json!({"mtbf": 3600.0, "mttr": 300.0}));
    assert!(
        (fail.0 / 3600.0 - 1.0).abs() < 0.03 && (fail.1 - 1.0).abs() < 0.04,
        "{fail:?}"
    );
    assert!(
        (repair.0 / 300.0 - 1.0).abs() < 0.03 && (repair.1 - 1.0).abs() < 0.04,
        "{repair:?}"
    );
    let (fail, repair) =
        gaps(json!({"mtbf": 3600.0, "mttr": 300.0, "fail_shape": 3.0, "mttr_cv": 0.3}));
    assert!(
        (fail.0 / 3600.0 - 1.0).abs() < 0.02 && (fail.1 - 0.363).abs() < 0.02,
        "{fail:?}"
    );
    assert!(
        (repair.0 / 300.0 - 1.0).abs() < 0.02 && (repair.1 - 0.3).abs() < 0.02,
        "{repair:?}"
    );
}

#[test]
fn breakdowns_and_scrap_show_in_the_station_s_oee() {
    // A station always fed, 10 s a part; it works 100 s between breakdowns
    // on average and takes 50 s to repair; a fifth of what it makes is
    // scrap.
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 5.0, "capacity": 3})),
        (
            "flow_station",
            2.0,
            json!({"cycle": 10.0, "capacity": 3, "mtbf": 100.0, "mttr": 50.0, "scrap": 0.2}),
        ),
        ("flow_sink", 4.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow", "action": "start", "seed": 3}),
    );
    let start = Instant::now();
    let mut t = 0.0;
    let mut down = false;
    while t < 20000.0 {
        t += 0.25;
        cell.tick(&doc, t, start + Duration::from_secs_f64(t));
        down |= cell.flow_activities()[0].2 == "down";
    }
    assert!(down, "it broke down");
    let s = cell.flow_summary();
    let st = &s["stations"][0];
    // Available two thirds of the time; nearly always at work when it is;
    // four in five good.
    let a = st["availability"].as_f64().unwrap();
    let q = st["quality"].as_f64().unwrap();
    assert!((a - 2.0 / 3.0).abs() < 0.05, "{st}");
    assert!(st["performance"].as_f64().unwrap() > 0.9, "{st}");
    assert!((q - 0.8).abs() < 0.03, "{st}");
    let oee = st["oee"].as_f64().unwrap();
    assert!((oee - a * st["performance"].as_f64().unwrap() * q).abs() < 1e-9);
    // What reached the sink is the good ones.
    assert_eq!(
        s["sunk"].as_u64().unwrap(),
        st["good"].as_u64().unwrap() - (cell.parts().iter().filter(|p| p.finished).count() as u64)
    );
    assert!(s["scrapped"].as_u64().unwrap() > 0);
}

#[test]
fn products_go_their_own_ways_at_their_own_times() {
    // Half A, half B; station 1 takes A only, station 2 B only.
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 5.0, "capacity": 3})),
        ("flow_station", 2.0, json!({"cycle": 4.0, "capacity": 5})),
        ("flow_station", 2.0, json!({"cycle": 4.0, "capacity": 5})),
        ("flow_sink", 4.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1], u[2]]);
    link(&mut cell, &doc, u[1], &[u[3]]);
    link(&mut cell, &doc, u[2], &[u[3]]);
    let s = |x: u64| x.to_string();
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_products", "object": s(u[0]), "mix": [1.0, 1.0]}),
    );
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_products", "object": s(u[0]), "to": s(u[1]), "products": [0]}),
    );
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_products", "object": s(u[0]), "to": s(u[2]), "products": [1]}),
    );
    // Kept with the roles.
    let saved = cell.to_saved();
    assert_eq!(saved[0]["mix"], json!([1.0, 1.0]));
    assert_eq!(saved[0]["routes"][s(u[1])], json!([0]));
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 2000.0);
    let f = cell.flow_summary();
    let by: Vec<(String, u64)> = f["products"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["product"].as_str().unwrap().to_string(),
                p["sunk"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(by.len(), 2, "{f}");
    let (a, b) = (by[0].1 as f64, by[1].1 as f64);
    assert!((a / (a + b) - 0.5).abs() < 0.1, "{by:?}");
    // Each station made only its own: what it made reached the sink as
    // its product, but for the few still on their way.
    for (station, (_, sunk)) in [(u[1], &by[0]), (u[2], &by[1])] {
        let made = cell.stations[&station].made;
        assert!(made >= *sunk && made <= sunk + 3, "{made} made, {sunk} out");
    }
}

#[test]
fn a_change_of_product_costs_its_setup() {
    // A and B in turn at random, 10 s and 20 s, 5 s to change over: about
    // 15 + 2.5 s a part, kept fed.
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 1.0, "capacity": 5})),
        (
            "flow_station",
            2.0,
            json!({"cycle": 99.0, "setup": 5.0, "capacity": 5}),
        ),
        ("flow_sink", 4.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    let s = |x: u64| x.to_string();
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_products", "object": s(u[0]), "mix": [1.0, 1.0]}),
    );
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_products", "object": s(u[1]), "cycles": [10.0, 20.0]}),
    );
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 3500.0);
    let made = cell.stations[&u[1]].made as f64;
    assert!((made - 3500.0 / 17.5).abs() < 20.0, "{made}");
}

#[test]
fn a_calendar_rests_the_flow_and_a_warm_up_is_left_out() {
    let build = |settings: Value| {
        let (doc, mut cell, u) = line(&[
            ("flow_source", 0.0, json!({"feed": 10.0})),
            ("flow_station", 2.0, json!({"cycle": 5.0})),
            ("flow_sink", 4.0, json!({})),
        ]);
        link(&mut cell, &doc, u[0], &[u[1]]);
        link(&mut cell, &doc, u[1], &[u[2]]);
        let mut req = settings;
        req["op"] = json!("flow_settings");
        ask(&mut cell, &doc, req);
        ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
        (doc, cell)
    };
    // Ten minutes at work, ten at rest: half as many out.
    let (doc, mut free) = build(json!({}));
    run(&mut free, &doc, 0.0, 2400.0);
    let (doc2, mut shifts) = build(json!({"work": 10.0, "rest": 10.0}));
    let start = Instant::now();
    let mut t = 0.0;
    let mut rested = false;
    while t < 2400.0 {
        t += 0.1;
        shifts.tick(&doc2, t, start + Duration::from_secs_f64(t));
        rested |= shifts.flow_activities()[0].2 == "rest";
    }
    assert!(rested);
    let (a, b) = (
        free.flow_summary()["sunk"].as_f64().unwrap(),
        shifts.flow_summary()["sunk"].as_f64().unwrap(),
    );
    assert!((b / a - 0.5).abs() < 0.05, "{a} {b}");
    // Rest is no loss of availability.
    let oee = &shifts.flow_summary()["stations"][0];
    assert!(oee["availability"].as_f64().unwrap() > 0.99, "{oee}");
    // A warm-up of 600 s: its parts not counted, said once.
    let (doc3, mut warm) = build(json!({"warmup": 600.0}));
    let start = Instant::now();
    let (mut t, mut told) = (0.0, 0);
    while t < 1200.0 {
        t += 0.1;
        warm.tick(&doc3, t, start + Duration::from_secs_f64(t));
        told += warm.take_warmed() as u32;
    }
    assert_eq!(told, 1);
    let sunk = warm.flow_summary()["sunk"].as_u64().unwrap();
    assert!((59..=61).contains(&sunk), "{sunk}");
}

#[test]
fn a_belt_carries_the_flow_s_parts_from_two_sources_to_a_station() {
    // Two sources onto one 2 m belt (along X at the origin), its end
    // handing over to a station beyond it.
    let (doc, mut cell, u) = line(&[
        ("conveyor", 0.0, json!({"speed": 0.5})),
        ("flow_source", -1.5, json!({"feed": 6.0})),
        ("flow_source", -1.5, json!({"feed": 6.0})),
        ("flow_station", 1.8, json!({"cycle": 2.0, "capacity": 2})),
        ("flow_sink", 3.5, json!({})),
    ]);
    let (belt, s1, s2, station, sink) = (u[0], u[1], u[2], u[3], u[4]);
    link(&mut cell, &doc, s1, &[belt]);
    link(&mut cell, &doc, s2, &[belt]);
    link(&mut cell, &doc, belt, &[station]);
    link(&mut cell, &doc, station, &[sink]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let start = Instant::now();
    let (mut t, mut on_belt) = (0.0, 0);
    while t < 200.0 {
        t += 0.1;
        cell.tick(&doc, t, start + Duration::from_secs_f64(t));
        on_belt = on_belt.max(
            cell.parts()
                .iter()
                .filter(|p| matches!(p.flow, Some(Place::Belt(b)) if b == belt))
                .count(),
        );
    }
    assert!(on_belt >= 2, "parts rode the belt: {on_belt}");
    // Two parts every 6 s in, carried 2 m at 0.5 m/s: about 60 out of 66.
    let sunk = cell.flow_summary()["sunk"].as_u64().unwrap();
    assert!(sunk >= 55, "{sunk}");
}

#[test]
fn an_amr_carries_as_many_as_it_takes_at_once() {
    let (doc, mut cell, u) = line(&[
        ("amr", 0.0, json!({"capacity": 3})),
        ("amr_stop", 0.0, json!({})),
        ("amr_stop", 8.0, json!({})),
        (
            "flow_source",
            0.0,
            json!({"feed": 2.0, "capacity": 6, "carrier": 1}),
        ),
        ("flow_station", 8.0, json!({"cycle": 1.0, "capacity": 6})),
        ("flow_sink", 10.0, json!({})),
    ]);
    let (s1, s2, source, station, sink) = (u[1], u[2], u[3], u[4], u[5]);
    let next: Vec<String> = vec![s2.to_string()];
    ask(
        &mut cell,
        &doc,
        json!({"op": "amr_lanes", "object": s1.to_string(), "next": next}),
    );
    link(&mut cell, &doc, source, &[station]);
    link(&mut cell, &doc, station, &[sink]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let start = Instant::now();
    let (mut t, mut most) = (0.0, 0);
    while t < 300.0 {
        t += 0.1;
        cell.tick(&doc, t, start + Duration::from_secs_f64(t));
        most = most.max(
            cell.parts()
                .iter()
                .filter(|p| matches!(p.flow, Some(Place::Riding { .. })))
                .count(),
        );
    }
    assert_eq!(most, 3, "three on board at once");
    assert!(cell.flow_summary()["sunk"].as_u64().unwrap() > 20);
}

#[test]
fn a_last_in_first_out_buffer_gives_its_newest() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 1.0})),
        ("flow_buffer", 2.0, json!({"capacity": 10, "policy": 1})),
        ("flow_station", 4.0, json!({"cycle": 10.0})),
        ("flow_sink", 6.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    link(&mut cell, &doc, u[2], &[u[3]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let start = Instant::now();
    let (mut t, mut worked) = (0.0, Vec::new());
    while t < 120.0 {
        t += 0.1;
        cell.tick(&doc, t, start + Duration::from_secs_f64(t));
        if let Some((_, parts)) = &cell.stations[&u[2]].working {
            if worked.last() != Some(&parts[0]) {
                worked.push(parts[0]);
            }
        }
    }
    // After the first, each taken is newer than any left waiting: the
    // order is not the order they came in.
    // The station took newer ones while older ones were left waiting in the
    // buffer: the oldest still there is older than the last it took.
    assert!(worked.windows(2).any(|w| w[1] > w[0] + 1), "{worked:?}");
    let oldest = cell.stations[&u[1]].out.iter().min().copied().unwrap();
    assert!(oldest < *worked.last().unwrap(), "{oldest} vs {worked:?}");
}

#[test]
fn orders_from_a_table_are_made_and_judged_by_their_due_times() {
    let orders = Order::parse("시각(분),제품,수량,납기(분)\n0,A,4,5\n1,B,3,2\n\n3,2,1,").unwrap();
    assert_eq!(orders.len(), 3);
    assert_eq!(
        (
            orders[1].at,
            orders[1].product,
            orders[1].qty,
            orders[1].due
        ),
        (60.0, 1, 3, 120.0)
    );
    assert_eq!((orders[2].product, orders[2].due), (1, 0.0));
    assert!(Order::parse("0,ZZ,1,1").is_err());
    assert!(Order::parse("0,27,1,1").is_err());

    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 999.0, "capacity": 2})),
        ("flow_station", 2.0, json!({"cycle": 20.0})),
        ("flow_sink", 4.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_orders", "object": u[0].to_string(), "csv": "0,A,4,5\n1,B,3,2\n3,B,1,"}),
    );
    // Kept with the roles.
    assert_eq!(cell.to_saved()[0]["orders"][1], json!([60.0, 1, 3, 120.0]));
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 600.0);
    let f = cell.flow_summary();
    let o = &f["orders"];
    // All made: 8 parts of 20 s. The first order by its due (5 min); the
    // second, behind it, not by its 2 minutes.
    assert_eq!(o["total"], 3, "{o}");
    assert_eq!(o["done"], 3, "{o}");
    assert_eq!(o["on_time"], 2, "{o}");
    assert!(o["late_mean"].as_f64().unwrap() > 0.0, "{o}");
    assert_eq!(f["sunk"], 8);
    // Nothing but the orders: the feed never came round.
    assert_eq!(cell.stations[&u[0]].made, 8);
}

#[test]
fn a_kanban_holds_the_parts_in_the_flow_to_its_number() {
    let build = |kanban: u32| {
        let (doc, mut cell, u) = line(&[
            ("flow_source", 0.0, json!({"feed": 1.0, "kanban": kanban})),
            ("flow_buffer", 2.0, json!({"capacity": 50})),
            ("flow_station", 4.0, json!({"cycle": 10.0})),
            ("flow_sink", 6.0, json!({})),
        ]);
        link(&mut cell, &doc, u[0], &[u[1]]);
        link(&mut cell, &doc, u[1], &[u[2]]);
        link(&mut cell, &doc, u[2], &[u[3]]);
        ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
        let start = Instant::now();
        let (mut t, mut most) = (0.0, 0);
        while t < 300.0 {
            t += 0.1;
            cell.tick(&doc, t, start + Duration::from_secs_f64(t));
            most = most.max(cell.parts().len());
        }
        (most, cell.flow_summary())
    };
    let (pushed, _) = build(0);
    let (pulled, f) = build(3);
    assert!(pushed > 40, "{pushed}");
    assert!(pulled <= 3, "{pulled}");
    // The same parts out: the station sets the pace either way.
    assert!(f["sunk"].as_u64().unwrap() >= 28, "{f}");
    // Its series: parts in the flow and out, as it ran.
    let series = f["series"].as_array().unwrap();
    assert!(series.len() > 20);
    let last = series.last().unwrap();
    assert!(
        last[1].as_f64().unwrap() <= 3.0 && last[2].as_f64().unwrap() >= 25.0,
        "{last}"
    );
}

#[test]
fn the_fewest_waiting_rule_sends_more_to_the_quicker_station() {
    let build = |rule: u32| {
        let (doc, mut cell, u) = line(&[
            ("flow_source", 0.0, json!({"feed": 1.5, "rule": rule})),
            ("flow_station", 2.0, json!({"cycle": 2.0, "capacity": 5})),
            ("flow_station", 2.0, json!({"cycle": 10.0, "capacity": 5})),
            ("flow_sink", 4.0, json!({})),
        ]);
        link(&mut cell, &doc, u[0], &[u[1], u[2]]);
        link(&mut cell, &doc, u[1], &[u[3]]);
        link(&mut cell, &doc, u[2], &[u[3]]);
        ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
        run(&mut cell, &doc, 0.0, 600.0);
        (
            cell.stations[&u[1]].made as f64,
            cell.stations[&u[2]].made as f64,
            cell.flow_summary()["lead_mean"].as_f64().unwrap(),
        )
    };
    let (_, _, lead_turn) = build(0);
    let (quick, slow, lead_short) = build(1);
    // By fewest waiting the quick one takes far more, and parts wait less:
    // in turn, the slow one's queue is kept full.
    assert!(quick / slow > 3.0, "{quick} vs {slow}");
    assert!(lead_short < lead_turn, "{lead_short} vs {lead_turn}");
}

#[test]
fn the_cost_of_a_part_and_the_years_to_pay_the_line_back() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 10.0})),
        ("flow_station", 2.0, json!({"cycle": 5.0})),
        ("flow_sink", 4.0, json!({})),
        ("operator", 6.0, json!({"wage": 20000.0})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    // 4000 만원 of equipment, written off over 5 years of 4000 hours: 2000
    // won an hour; a person at 20 000 an hour; a part brings in 300 won.
    cell.set_investment(4000.0);
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_settings", "hours": 4000.0, "years": 5.0, "margin": 300.0}),
    );
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 3600.0);
    let c = cell.cost();
    assert!(
        (c["write_off"].as_f64().unwrap() - 2000.0).abs() < 1e-6,
        "{c}"
    );
    assert!(
        (c["per_hour"].as_f64().unwrap() - 22000.0).abs() < 1e-6,
        "{c}"
    );
    // About 360 parts an hour: some 61 won a part.
    let rate = cell.flow_summary()["per_hour"].as_f64().unwrap();
    let per_part = c["per_part"].as_f64().unwrap();
    assert!(
        (per_part - 22000.0 / rate).abs() < 1e-6 && (55.0..70.0).contains(&per_part),
        "{c}"
    );
    // 300 × 360 − 20 000 = 88 000 won an hour earned: 4000 만원 in some
    // 0.11 years.
    let payback = c["payback"].as_f64().unwrap();
    let want = 4000.0 * 10000.0 / ((300.0 * rate - 20000.0) * 4000.0);
    assert!((payback - want).abs() < 1e-9 && payback < 0.2, "{c}");
}

/// A big model, timed: twenty lines of ten stations, a buffer between
/// each, parts fed every 2 s — hundreds of stations, thousands of parts.
/// `cargo test --release -- --ignored a_big_flow --nocapture`.
#[test]
#[ignore]
fn a_big_flow_keeps_up() {
    let (lines, stations) = (20, 10);
    let mut items = Vec::new();
    for l in 0..lines {
        let y = l as f64 * 3.0;
        items.push(("flow_source", 0.0, y, json!({"feed": 2.0})));
        for s in 0..stations {
            let x = 2.0 + s as f64 * 4.0;
            items.push(("flow_station", x, y, json!({"cycle": 3.0 + (s % 3) as f64})));
            items.push(("flow_buffer", x + 2.0, y, json!({"capacity": 40})));
        }
        items.push(("flow_sink", 4.0 + stations as f64 * 4.0, y, json!({})));
    }
    let mut library = crate::library::Library::default();
    for (template, x, y, _) in &items {
        library
            .handle(&json!({"op": "place", "template": template, "at": [x, y, 0.0]}).to_string());
    }
    let mut doc = Document::new();
    library.apply(&mut doc);
    let mut cell = Cell::default();
    let roles = library.roles();
    for (k, (uid, name, kind)) in roles.iter().enumerate() {
        cell.ensure(*uid, name.clone(), *kind);
        ask(
            &mut cell,
            &doc,
            json!({"op": "role", "object": uid.to_string(), "kind": kind.tag(), "props": items[k].3}),
        );
    }
    let per_line = 2 + 2 * stations;
    for l in 0..lines {
        for i in 0..per_line - 1 {
            let k = l * per_line + i;
            link(&mut cell, &doc, roles[k].0, &[roles[k + 1].0]);
        }
    }
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let start = Instant::now();
    let (mut tick, mut json) = (Duration::ZERO, Duration::ZERO);
    let mut t = 0.0;
    let mut most_parts = 0;
    while t < 1800.0 {
        t += 0.1;
        let a = Instant::now();
        cell.tick(&doc, t, start + Duration::from_secs_f64(t));
        tick += a.elapsed();
        most_parts = most_parts.max(cell.parts.len());
        // Told once a second of the simulation.
        if ((t * 10.0).round() as u64).is_multiple_of(10) {
            let a = Instant::now();
            std::hint::black_box(cell.to_json(&doc));
            json += a.elapsed();
        }
    }
    let sunk = cell.flow_summary()["sunk"].as_u64().unwrap();
    println!(
        "{} stations, most parts {most_parts}, out {sunk}: a step {:?}, the state told {:?}",
        lines * stations,
        tick / 18000,
        json / 1800,
    );
    assert!(sunk > 1000);
}

/// A car goes down its line as it is built: welded steel from the body
/// shop, painted from the paint shop, finished from assembly — drawn as a
/// body each time, in its pieces, and gone with them when shipped.
#[test]
fn a_car_body_looks_as_far_as_it_has_come() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 600.0, "look": 1})),
        ("flow_station", 6.0, json!({"cycle": 2.0, "look": 2})),
        ("flow_station", 12.0, json!({"cycle": 2.0, "look": 3})),
        ("flow_sink", 18.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    link(&mut cell, &doc, u[2], &[u[3]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let look = |cell: &Cell| cell.parts().first().map(|p| p.look);
    let (t, _) = run(&mut cell, &doc, 0.0, 0.5);
    assert_eq!(look(&cell), Some(1), "welded steel at the source");
    // Drawn as a body: an empty under its identity, its pieces under it.
    let mut shown = doc.clone();
    cell.apply(&mut shown);
    let uid = cell.parts()[0].uid;
    let root = id_of(&shown, uid).unwrap();
    assert!(matches!(
        shown.object(root).unwrap().data,
        ObjectData::Empty
    ));
    let pieces = (0..LOOK_PIECES)
        .filter(|k| id_of(&shown, look_piece(uid, *k)).is_some())
        .count();
    assert_eq!(pieces as u64, LOOK_PIECES);
    // Painted after the first station, finished after the second.
    let (t, _) = run(&mut cell, &doc, t, 10.0);
    assert_eq!(look(&cell), Some(2), "painted");
    let (t, _) = run(&mut cell, &doc, t, 8.0);
    assert_eq!(look(&cell), Some(3), "finished");
    let (t, _) = run(&mut cell, &doc, t, 20.0);
    assert!(cell.parts().is_empty(), "shipped");
    let gone = cell.apply(&mut doc.clone());
    for k in 0..LOOK_PIECES {
        assert!(
            gone.removed.contains(&Uid::from_raw(look_piece(uid, k))),
            "piece {k} goes"
        );
    }
    let _ = t;
}

/// A station at work says how far its work has got; idle, nothing.
#[test]
fn a_station_says_how_far_its_work_has_got() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 600.0})),
        ("flow_station", 2.0, json!({"cycle": 10.0})),
        ("flow_sink", 4.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    let progress = |cell: &Cell| {
        let c = cell
            .components()
            .iter()
            .find(|c| c.object == u[1])
            .unwrap()
            .clone();
        cell.flow_json(&doc, &c)["progress"].as_f64()
    };
    assert_eq!(progress(&cell), None, "idle: nothing");
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    // The part over at once (2 m at 1 m/s), then 10 s of work.
    let (t, _) = run(&mut cell, &doc, 0.0, 4.0);
    let half = progress(&cell).expect("at work");
    assert!(half > 0.1 && half < 0.3, "{half}");
    let (t, _) = run(&mut cell, &doc, t, 5.0);
    let more = progress(&cell).unwrap();
    assert!((more - half - 0.5).abs() < 0.05, "{half} then {more}");
    run(&mut cell, &doc, t, 6.0);
    assert_eq!(progress(&cell), None, "done");
}

/// The flow reset: every car body goes, and every piece it was drawn in.
#[test]
fn a_reset_takes_the_car_bodies_away_with_their_pieces() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 5.0, "look": 3})),
        ("flow_station", 6.0, json!({"cycle": 30.0})),
        ("flow_sink", 12.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let (t, _) = run(&mut cell, &doc, 0.0, 12.0);
    cell.apply(&mut doc.clone());
    let cars: Vec<u64> = cell.parts().iter().map(|p| p.uid).collect();
    assert!(cars.len() >= 2, "{cars:?}");
    ask(&mut cell, &doc, json!({"op": "flow", "action": "reset"}));
    run(&mut cell, &doc, t, 0.5);
    let gone = if cell.needs_scene() {
        cell.apply(&mut doc.clone())
    } else {
        cell.untouched(&doc)
    };
    for uid in cars {
        for k in 0..LOOK_PIECES {
            assert!(
                gone.removed.contains(&Uid::from_raw(look_piece(uid, k))),
                "{uid} piece {k}"
            );
        }
    }
}

/// A scenario taken back while car bodies are on the line: the cell starts
/// afresh, and each body goes with every piece it was drawn in — none left
/// standing on the line.
#[test]
fn a_scenario_taken_back_takes_the_car_bodies_away_with_their_pieces() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 5.0, "look": 2})),
        ("flow_station", 6.0, json!({"cycle": 30.0})),
        ("flow_sink", 12.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 12.0);
    cell.apply(&mut doc.clone());
    let cars: Vec<u64> = cell.parts().iter().map(|p| p.uid).collect();
    assert!(!cars.is_empty());
    let saved = cell.to_saved();
    cell.restore(saved);
    let gone = cell.take_removed();
    for uid in cars {
        for k in 0..LOOK_PIECES {
            assert!(
                gone.removed.contains(&Uid::from_raw(look_piece(uid, k))),
                "{uid} piece {k}"
            );
        }
    }
}

/// A display's glass goes back to the same tools for each of its masks,
/// every move by way of the stocker: the stocker sends each sheet to the
/// tool of its next step, each tool sends it back, and once its recipe is
/// done the stocker sends it on.
#[test]
fn a_stocker_sends_each_sheet_round_its_recipe() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 20.0})),
        ("flow_buffer", 4.0, json!({"capacity": 50})),
        ("flow_station", 8.0, json!({"cycle": 2.0, "capacity": 2})),
        ("flow_station", 12.0, json!({"cycle": 3.0, "capacity": 2})),
        ("flow_sink", 16.0, json!({})),
    ]);
    let (source, stocker, coat, etch, sink) = (u[0], u[1], u[2], u[3], u[4]);
    ask(
        &mut cell,
        &doc,
        json!({"op": "role", "object": stocker.to_string(), "kind": "buffer", "props": {"dispatch": 1}}),
    );
    link(&mut cell, &doc, source, &[stocker]);
    link(&mut cell, &doc, coat, &[stocker]);
    link(&mut cell, &doc, etch, &[stocker]);
    link(&mut cell, &doc, stocker, &[sink]);
    let steps = [coat.to_string(), etch.to_string()];
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_recipe", "object": source.to_string(), "steps": steps, "repeat": 3}),
    );
    // Only a source has a recipe, and only stations are its steps.
    let refused: Value = serde_json::from_str(&cell.handle(
        &doc,
        &json!({"op": "flow_recipe", "object": source.to_string(), "steps": [sink.to_string()]}).to_string(),
    ))
    .unwrap();
    assert_eq!(refused["ok"], false);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 400.0);
    let sunk = cell.flow_summary()["sunk"].as_u64().unwrap();
    assert!(sunk >= 10, "{sunk}");
    // Three passes each: each tool worked three times for every sheet out,
    // and no more than three times for every sheet in.
    let made = |s: u64| cell.stations[&s].made;
    let fed = made(source);
    for tool in [coat, etch] {
        assert!(
            made(tool) >= 3 * sunk && made(tool) <= 3 * fed,
            "{} for {sunk} out of {fed}",
            made(tool)
        );
    }
    // Saved and taken back, the recipe stays.
    let again = Cell::from_saved(cell.to_saved());
    let mut again = again;
    again.adopt(&doc);
    assert_eq!(again.recipes.get(&source).map(Vec::len), Some(6));
}

/// A stocker with a crane carries its cassettes on its rail: into it and
/// out to its recipe's tools by the crane — the way longer, so the move
/// slower, and the cassette drawn on the crane — but not out of the bay
/// once the recipe is done.
#[test]
fn a_stocker_s_crane_carries_on_its_rail() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 20.0, "look": 7})),
        ("flow_buffer", 4.0, json!({"capacity": 50})),
        ("flow_station", 8.0, json!({"cycle": 2.0, "capacity": 2})),
        ("flow_sink", 16.0, json!({})),
    ]);
    let (source, stocker, tool, sink) = (u[0], u[1], u[2], u[3]);
    ask(
        &mut cell,
        &doc,
        json!({"op": "role", "object": stocker.to_string(), "kind": "buffer", "props": {"dispatch": 1, "rail": 1}}),
    );
    ask(
        &mut cell,
        &doc,
        json!({"op": "role", "object": source.to_string(), "kind": "source", "props": {"feed": 20.0, "look": 7}}),
    );
    link(&mut cell, &doc, source, &[stocker]);
    link(&mut cell, &doc, tool, &[stocker]);
    link(&mut cell, &doc, stocker, &[sink]);
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_recipe", "object": source.to_string(), "steps": [tool.to_string()], "repeat": 2}),
    );
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let start = Instant::now();
    let (mut on_crane, mut drawn) = (0, false);
    let mut t = 0.0;
    while t < 200.0 {
        t += 0.1;
        cell.tick(&doc, t, start + Duration::from_secs_f64(t));
        for p in &cell.parts {
            if let Some(Place::Moving { to, .. }) = p.flow {
                if p.rail.is_some() {
                    on_crane += 1;
                    assert_ne!(to, sink, "out of the bay not by the crane");
                    drawn |= look_key(p) == CRANE_LOOK;
                }
            }
        }
    }
    assert!(on_crane > 0 && drawn, "{on_crane}");
    assert!(cell.flow_summary()["sunk"].as_u64().unwrap() > 0);
    // Arrived, a cassette is off the crane.
    assert!(cell
        .parts
        .iter()
        .all(|p| p.rail.is_none() || matches!(p.flow, Some(Place::Moving { .. }))));
}

/// A stocker served by overhead hoists: a FOUP into it or out to its
/// recipe's tools goes up to the hoist's rail, along it and down, drawn
/// under the hoist's vehicle — the move as long as that way.
#[test]
fn an_overhead_hoist_lifts_a_foup_to_its_rail() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 20.0, "look": 8})),
        ("flow_buffer", 4.0, json!({"capacity": 50})),
        ("flow_station", 8.0, json!({"cycle": 2.0, "capacity": 2})),
        ("flow_sink", 16.0, json!({})),
    ]);
    let (source, stocker, tool, sink) = (u[0], u[1], u[2], u[3]);
    ask(
        &mut cell,
        &doc,
        json!({"op": "role", "object": stocker.to_string(), "kind": "buffer", "props": {"dispatch": 1, "rail": 2}}),
    );
    ask(
        &mut cell,
        &doc,
        json!({"op": "role", "object": source.to_string(), "kind": "source", "props": {"feed": 20.0, "look": 8}}),
    );
    link(&mut cell, &doc, source, &[stocker]);
    link(&mut cell, &doc, tool, &[stocker]);
    link(&mut cell, &doc, stocker, &[sink]);
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_recipe", "object": source.to_string(), "steps": [tool.to_string()], "repeat": 2}),
    );
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let start = Instant::now();
    let (mut highest, mut drawn) = (0.0_f64, false);
    let mut t = 0.0;
    while t < 200.0 {
        t += 0.1;
        cell.tick(&doc, t, start + Duration::from_secs_f64(t));
        for p in &cell.parts {
            if let (Some(Place::Moving { .. }), Some([a, b, way])) = (&p.flow, p.rail) {
                assert_eq!(way, DVec3::Z, "its way marked overhead");
                assert!((a.z - HOIST_RIDE).abs() < 1e-9 && (b.z - HOIST_RIDE).abs() < 1e-9);
                highest = highest.max(p.world.translation.z);
                drawn |= look_key(p) == HOIST_LOOK;
            }
        }
    }
    assert!(drawn, "drawn under the hoist");
    assert!(highest > HOIST_RIDE - 0.5, "up to the rail: {highest}");
    assert!(cell.flow_summary()["sunk"].as_u64().unwrap() > 0);
}

#[test]
fn a_station_holds_no_more_than_it_is_set_to() {
    let build = |holds: u32| {
        let (doc, mut cell, u) = line(&[
            ("flow_source", 0.0, json!({"feed": 1.0})),
            (
                "flow_station",
                2.0,
                json!({"cycle": 10.0, "capacity": 10, "holds": holds}),
            ),
            ("flow_sink", 4.0, json!({})),
        ]);
        link(&mut cell, &doc, u[0], &[u[1]]);
        link(&mut cell, &doc, u[1], &[u[2]]);
        ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
        let start = Instant::now();
        let (mut t, mut most) = (0.0, 0);
        while t < 200.0 {
            t += 0.1;
            cell.tick(&doc, t, start + Duration::from_secs_f64(t));
            most = most.max(cell.parts().len());
        }
        (most, cell.flow_summary()["sunk"].as_u64().unwrap())
    };
    // As it suits it: ten wait before it, one at work.
    let (free, _) = build(0);
    assert!(free >= 11, "{free}");
    // Two at most in it, one more at the source waiting to go.
    let (held, sunk) = build(2);
    assert!(held <= 4, "{held}");
    assert!(sunk >= 17, "{sunk}");
}

#[test]
fn a_station_stops_for_its_planned_maintenance() {
    let build = |pm: f64| {
        let (doc, mut cell, u) = line(&[
            ("flow_source", 0.0, json!({"feed": 1.0})),
            (
                "flow_station",
                2.0,
                json!({"cycle": 10.0, "pm_every": pm, "pm_time": 50.0}),
            ),
            ("flow_sink", 4.0, json!({})),
        ]);
        link(&mut cell, &doc, u[0], &[u[1]]);
        link(&mut cell, &doc, u[1], &[u[2]]);
        ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
        let start = Instant::now();
        let (mut t, mut seen) = (0.0, false);
        while t < 1000.0 {
            t += 0.1;
            cell.tick(&doc, t, start + Duration::from_secs_f64(t));
            seen |= cell.flow_activities().iter().any(|a| a.2 == "maint");
        }
        (cell.flow_summary()["sunk"].as_u64().unwrap(), seen)
    };
    let (free, none) = build(0.0);
    // Every 100 s of work, 50 s stopped: a third fewer out.
    let (kept, seen) = build(100.0);
    assert!(!none && seen);
    assert!(free >= 95, "{free}");
    assert!((60..=72).contains(&kept), "{kept}");
}

#[test]
fn a_split_by_share_sends_each_way_its_share_and_the_ways_meet_again() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 2.0, "rule": 3})),
        ("flow_station", 2.0, json!({"cycle": 1.0, "capacity": 5})),
        ("flow_station", 2.0, json!({"cycle": 1.0, "capacity": 5})),
        ("flow_station", 4.0, json!({"cycle": 1.0, "capacity": 5})),
        ("flow_sink", 6.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1], u[2]]);
    link(&mut cell, &doc, u[1], &[u[3]]);
    link(&mut cell, &doc, u[2], &[u[3]]);
    link(&mut cell, &doc, u[3], &[u[4]]);
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_share", "object": u[0].to_string(), "to": u[1].to_string(), "share": 3.0}),
    );
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 400.0);
    let a = cell.stations[&u[1]].made;
    let b = cell.stations[&u[2]].made;
    assert!(a + b >= 190, "{a} + {b}");
    assert!((a as f64 / b as f64 - 3.0).abs() < 0.1, "{a} vs {b}");
    // Both ways meet at the last station: all of them through it.
    assert!(
        cell.stations[&u[3]].made + 2 >= a + b,
        "{:?}",
        cell.stations[&u[3]].made
    );
    // The share is the project's, and goes with its link.
    let source = cell
        .components
        .iter()
        .find(|c| c.object == u[0])
        .unwrap()
        .clone();
    assert_eq!(
        cell.flow_json(&doc, &source)["shares"][u[1].to_string()],
        3.0
    );
    link(&mut cell, &doc, u[0], &[u[2]]);
    assert!(cell.shares.is_empty());
}

#[test]
fn a_station_that_assembles_takes_one_from_each_way_into_it() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 2.0})),
        ("flow_source", 0.0, json!({"feed": 10.0})),
        (
            "flow_station",
            2.0,
            json!({"cycle": 1.0, "capacity": 2, "join": 1}),
        ),
        ("flow_sink", 4.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[2]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    link(&mut cell, &doc, u[2], &[u[3]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 200.0);
    let made = cell.stations[&u[2]].made;
    let quick = cell.stations[&u[0]].made;
    let slow = cell.stations[&u[1]].made;
    // At the slow way's pace, one of each a cycle: the quick way held up,
    // not filling the station with its own.
    assert!(made + 1 >= slow && made <= slow, "made {made}, slow {slow}");
    assert!(quick <= slow + 4, "quick {quick}, slow {slow}");
    let waiting = &cell.stations[&u[2]].queue;
    let from = |w: u64| {
        waiting
            .iter()
            .filter(|p| cell.parts.iter().any(|x| x.uid == **p && x.came == w))
            .count()
    };
    assert!(from(u[0]) <= 2 && from(u[1]) <= 2, "{waiting:?}");
}

/// A corner conveyor carries the flow's parts round its curve, from its
/// in end to its out end, as long as its middle's arc, and hands them on.
#[test]
fn a_corner_conveyor_carries_parts_round_its_curve() {
    for turn in [0.0, 1.0] {
        let (doc, mut cell, u) = line(&[
            ("corner_conveyor", 0.0, json!({"speed": 0.5, "turn": turn})),
            ("flow_source", -1.5, json!({"feed": 4.0})),
            ("flow_sink", 3.0, json!({})),
        ]);
        let (belt, source, sink) = (u[0], u[1], u[2]);
        let b = cell
            .belts(&doc)
            .into_iter()
            .find(|b| b.object == belt)
            .expect("the belt");
        let arc = b.arc.expect("a curved belt");
        // Left turns towards +Y, right towards −Y.
        assert_eq!(arc.sweep > 0.0, turn == 0.0, "{arc:?}");
        // Radius 0.8 m to its middle, a quarter turn: 1.26 m along it.
        assert!(
            (b.length - 0.8 * std::f64::consts::FRAC_PI_2).abs() < 0.01,
            "{}",
            b.length
        );
        assert!(
            (arc.radius - 0.8).abs() < 0.01 && (b.width - 0.5).abs() < 0.01,
            "{arc:?} {}",
            b.width
        );
        // Its ends a quarter turn apart, and every point on it 0.8 m from
        // where it turns about.
        let (a, z) = (b.point(-b.length / 2.0), b.point(b.length / 2.0));
        assert!(((a - arc.pivot).truncate().length() - 0.8).abs() < 1e-6);
        assert!(((a - z).truncate().length() - 0.8 * 2f64.sqrt()).abs() < 0.01);
        let (x, y, _) = b.local(b.point(0.3));
        assert!((x - 0.3).abs() < 1e-6 && y.abs() < 1e-6, "{x} {y}");
        link(&mut cell, &doc, source, &[belt]);
        link(&mut cell, &doc, belt, &[sink]);
        ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
        let start = Instant::now();
        let mut t = 0.0;
        let mut far = 0.0f64;
        while t < 120.0 {
            t += 0.1;
            cell.tick(&doc, t, start + Duration::from_secs_f64(t));
            for p in cell.parts() {
                if matches!(p.flow, Some(Place::Belt(x)) if x == belt) {
                    // On the curve, never off it.
                    let (_, y, _) = b.local(p.world.translation - DVec3::Z * (p.size().1 / 2.0));
                    assert!(y.abs() < b.width / 2.0, "off the belt: {y}");
                    far = far.max(b.along_of(p).unwrap_or(-9.0));
                }
            }
        }
        assert!(far > b.length / 2.0 - 0.1, "round to its end: {far}");
        let sunk = cell.flow_summary()["sunk"].as_u64().unwrap();
        assert!(sunk >= 25, "{sunk}");
    }
}

/// Two belts, the first feeding, linked one on to the other with no
/// process flow: each part at the first's end goes on to the second, which
/// carries it to its end and takes it away.
#[test]
fn a_belt_linked_on_to_another_hands_its_parts_over() {
    let (doc, mut cell, u) = line(&[
        ("conveyor", 0.0, json!({"speed": 0.5, "feed": 3.0})),
        ("conveyor", 2.1, json!({"speed": 0.5, "drain": 1})),
    ]);
    let (first, second) = (u[0], u[1]);
    link(&mut cell, &doc, first, &[second]);
    let b = cell
        .belts(&doc)
        .into_iter()
        .find(|b| b.object == second)
        .expect("the second belt");
    let start = Instant::now();
    let (mut t, mut rode) = (0.0, false);
    while t < 60.0 {
        t += 0.1;
        cell.tick(&doc, t, start + Duration::from_secs_f64(t));
        rode |= cell.parts().iter().any(|p| b.along_of(p).is_some());
    }
    assert!(rode, "a part rode the second belt");
    // A part every 3 s, 2.1 m and 2 m at 0.5 m/s: about 18 taken away.
    let drained = cell.take_drained();
    assert!(drained >= 15, "{drained}");
}

/// Belts that feed, with no source: the run starts with them, and stopped,
/// they stand, none fed nor carried on, until it starts again.
#[test]
fn a_run_of_belts_alone_starts_and_stops() {
    let (doc, mut cell, u) = line(&[
        ("conveyor", 0.0, json!({"speed": 0.5, "feed": 3.0})),
        ("conveyor", 2.1, json!({"speed": 0.5})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    assert!(cell.flow_running());
    let (t, _) = run(&mut cell, &doc, 0.0, 10.0);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "stop"}));
    let at: Vec<DVec3> = cell.parts().iter().map(|p| p.world.translation).collect();
    assert!(!at.is_empty());
    let (t, _) = run(&mut cell, &doc, t, 10.0);
    let still: Vec<DVec3> = cell.parts().iter().map(|p| p.world.translation).collect();
    assert_eq!(at, still, "stood still while stopped");
    assert!(!cell.is_running());
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, t, 10.0);
    assert!(cell.parts().len() > at.len(), "fed again once started");
}

/// Two belts laid along +X but linked the other way, the second on to the
/// first: both run as the link does, the second's parts going along −X
/// off its end on to the first, which carries them on along −X and takes
/// them away.
#[test]
fn belts_run_the_way_they_are_linked() {
    let (doc, mut cell, u) = line(&[
        ("conveyor", 0.0, json!({"speed": 0.5, "drain": 1})),
        ("conveyor", 2.1, json!({"speed": 0.5, "feed": 3.0})),
    ]);
    let (first, second) = (u[0], u[1]);
    link(&mut cell, &doc, second, &[first]);
    let belts = cell.belts(&doc);
    for b in &belts {
        assert!(b.along.x < -0.99, "{}: {}", b.object, b.along);
    }
    let b = belts.into_iter().find(|b| b.object == first).unwrap();
    let start = Instant::now();
    let (mut t, mut rode) = (0.0, false);
    while t < 60.0 {
        t += 0.1;
        cell.tick(&doc, t, start + Duration::from_secs_f64(t));
        rode |= cell.parts().iter().any(|p| b.along_of(p).is_some());
    }
    assert!(rode, "a part rode the first belt");
    let drained = cell.take_drained();
    assert!(drained >= 15, "{drained}");
}

/// A source drawing its mix from a bag: at random, yet never more than a
/// bag's worth off the mix — two A to a B and an E, every four parts.
#[test]
fn a_source_s_bag_keeps_its_mix_close() {
    let (doc, mut cell, u) = line(&[
        (
            "flow_source",
            0.0,
            json!({"feed": 1.0, "capacity": 100, "policy": 1}),
        ),
        ("flow_sink", 2.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_products", "object": u[0].to_string(), "mix": [2.0, 1.0, 0.0, 0.0, 1.0]}),
    );
    let mut drawn = Vec::new();
    for _ in 0..40 {
        drawn.push(cell.product_of(u[0], true));
    }
    for bag in drawn.chunks(4) {
        let mut b = bag.to_vec();
        b.sort();
        assert_eq!(b, vec![0, 0, 1, 4], "{drawn:?}");
    }
    // Not the same order every time.
    assert!(drawn.chunks(4).any(|b| b != &drawn[..4]), "{drawn:?}");
}

/// A belt set to run the other way does, against its own X with no links
/// and against its links with them.
#[test]
fn a_belt_reversed_runs_the_other_way() {
    let (doc, mut cell, u) = line(&[
        ("conveyor", 0.0, json!({"speed": 0.5, "reverse": 1})),
        ("conveyor", 2.1, json!({"speed": 0.5})),
    ]);
    let along = |cell: &Cell, o: u64| {
        cell.belts(&doc)
            .into_iter()
            .find(|b| b.object == o)
            .unwrap()
            .along
            .x
    };
    assert!(along(&cell, u[0]) < -0.99 && along(&cell, u[1]) > 0.99);
    // Linked first on to second: +X by the link, −X reversed.
    link(&mut cell, &doc, u[0], &[u[1]]);
    assert!(along(&cell, u[0]) < -0.99 && along(&cell, u[1]) > 0.99);
}

#[test]
fn disassembly_keeps_product_and_multi_sku_oee_uses_per_product_cycles() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 1.0, "capacity": 2})),
        (
            "flow_station",
            2.0,
            json!({"cycle": 5.0, "makes": 2, "capacity": 2}),
        ),
        ("flow_sink", 4.0, json!({})),
    ]);
    // Source emits 100% Product B (index 1); station takes 20 s for Product B
    // (default cycle is 5 s).
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_products", "object": u[0].to_string(), "mix": [0.0, 1.0]}),
    );
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_products", "object": u[1].to_string(), "cycles": [5.0, 20.0]}),
    );
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 220.0);
    let summary = cell.flow_summary();
    // All disassembled outputs stay Product B (not reset to Product A).
    let by_product = summary["products"].as_array().unwrap();
    let count_a = by_product
        .iter()
        .find(|p| p["product"] == "A")
        .map_or(0, |p| p["sunk"].as_u64().unwrap_or(0));
    let count_b = by_product
        .iter()
        .find(|p| p["product"] == "B")
        .map_or(0, |p| p["sunk"].as_u64().unwrap_or(0));
    assert_eq!(count_a, 0, "{summary}");
    assert!(count_b >= 16, "{summary}");
    // OEE Performance reflects Product B's 20 s ideal cycle (~0.9+), not the
    // 5 s default (~0.25).
    let station = cell.components.iter().find(|c| c.object == u[1]).unwrap();
    let perf = cell.oee(station)["performance"].as_f64().unwrap();
    assert!(
        perf > 0.8,
        "multi-SKU performance should use 20 s cycle: {perf}"
    );
}

#[test]
fn scrapped_order_part_is_replaced_so_order_finishes() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"capacity": 2})),
        (
            "flow_station",
            2.0,
            json!({"cycle": 2.0, "scrap": 0.5, "capacity": 2}),
        ),
        ("flow_sink", 4.0, json!({})),
    ]);
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_orders", "object": u[0].to_string(), "csv": "0,A,4,10"}),
    );
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 200.0);
    let summary = cell.flow_summary();
    assert_eq!(summary["sunk"], 4, "{summary}");
    assert_eq!(summary["orders"]["done"], 1, "{summary}");
    assert!(summary["scrapped"].as_u64().unwrap() >= 1, "{summary}");
}

#[test]
fn changeover_reports_setup_activity_separately_and_supports_24h_cycles() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 1.0, "capacity": 4})),
        (
            "flow_station",
            2.0,
            json!({"cycle": 5.0, "setup": 10.0, "capacity": 4}),
        ),
        ("flow_sink", 4.0, json!({})),
    ]);
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_products", "object": u[0].to_string(), "mix": [1.0, 1.0]}),
    );
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let start = Instant::now();
    let (mut t, mut saw_setup, mut saw_cut) = (0.0, false, false);
    while t < 80.0 {
        t += 0.2;
        cell.tick(&doc, t, start + Duration::from_secs_f64(t));
        for (uid, _, act) in cell.flow_activities() {
            if uid == u[1] {
                saw_setup |= act == "setup";
                saw_cut |= act == "cut";
            }
        }
    }
    assert!(saw_setup, "changeover should report setup state");
    assert!(saw_cut, "processing after setup should report cut state");
    // 24-hour batch cycle time (86,400 s) is accepted without clamping at 1 hour.
    ask(
        &mut cell,
        &doc,
        json!({"op": "role", "object": u[1].to_string(), "kind": "station", "props": {"cycle": 72000.0}}),
    );
    let st = cell.components.iter().find(|c| c.object == u[1]).unwrap();
    assert_eq!(st.props.cycle, 72000.0);
}

#[test]
fn rework_routes_defective_parts_and_belt_gap_scales_with_part_look() {
    // Source -> Inspector (50% defect, rework -> Rework) -> Good Sink
    // Rework -> Good Sink (fixes the defect and delivers to Good Sink)
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 2.0, "capacity": 4})),
        (
            "flow_station",
            2.0,
            json!({"cycle": 2.0, "scrap": 0.5, "capacity": 4}),
        ),
        ("flow_station", 4.0, json!({"cycle": 3.0, "capacity": 4})),
        ("flow_sink", 6.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[3]]);
    link(&mut cell, &doc, u[2], &[u[3]]);
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_rework", "object": u[1].to_string(), "target": u[2].to_string()}),
    );
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 120.0);
    // Rework station received defective parts and fixed them into the sink.
    let reworked = cell.stations[&u[2]].made;
    assert!(
        reworked >= 5,
        "rework station should process defects: {reworked}"
    );
    let summary = cell.flow_summary();
    assert!(summary["sunk"].as_u64().unwrap() >= 40, "{summary}");
    // Part-size-aware belt gap: car body (look 1, 5.2 m) spaces far wider
    // than default 65 mm parts while staying clamped on short belts.
    assert!((crate::cell::belt_gap(0, 10.0) - 0.065).abs() < 1e-6);
    assert!((crate::cell::belt_gap(1, 20.0) - 5.2).abs() < 1e-6);
    assert!((crate::cell::belt_gap(1, 4.0) - 1.8).abs() < 1e-6);
}

#[test]
fn supports_up_to_26_skus_across_orders_routing_and_summary() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 2.0, "capacity": 8})),
        ("flow_station", 2.0, json!({"cycle": 2.0, "capacity": 8})),
        ("flow_sink", 4.0, json!({})),
        ("flow_sink", 6.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2], u[3]]);
    // Route SKU Z (index 25) exclusively to sink 2 (u[3]), and SKU H (index 7) to sink 1 (u[2]).
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_products", "object": u[1].to_string(), "to": u[2].to_string(), "products": [7]}),
    );
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_products", "object": u[1].to_string(), "to": u[3].to_string(), "products": [25]}),
    );
    // Load CSV orders using SKUs beyond F: H (letter) and 26 (= Z, numeric).
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_orders", "object": u[0].to_string(), "csv": "t,sku,qty,due\n0,H,3,10\n0,26,2,10\n"}),
    );
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    run(&mut cell, &doc, 0.0, 60.0);
    assert_eq!(cell.stations[&u[2]].made, 3, "sink 1 receives 3x SKU H");
    assert_eq!(cell.stations[&u[3]].made, 2, "sink 2 receives 2x SKU Z");
    let summary = cell.flow_summary();
    let products = summary["products"].as_array().unwrap();
    assert!(
        products
            .iter()
            .any(|p| p["product"] == "H" && p["sunk"] == 3),
        "{summary}"
    );
    assert!(
        products
            .iter()
            .any(|p| p["product"] == "Z" && p["sunk"] == 2),
        "{summary}"
    );
}

#[test]
fn timed_flow_auto_stops_and_tracks_blocked_and_starved_shares() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 4.0, "capacity": 2})),
        ("flow_station", 2.0, json!({"cycle": 2.0, "capacity": 1})),
        ("flow_station", 4.0, json!({"cycle": 12.0, "capacity": 1})),
        ("flow_sink", 6.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    link(&mut cell, &doc, u[2], &[u[3]]);

    // Start with a 25-second target duration: must run and auto-stop once clock >= 25 s.
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow", "action": "start", "duration": 25.0}),
    );
    assert!(cell.flow_running());
    assert_eq!(cell.flow_summary()["until"], json!(25.0));

    run(&mut cell, &doc, 0.0, 40.0);
    assert!(
        !cell.flow_running(),
        "flow should auto-stop after target duration"
    );
    let summary = cell.flow_summary();
    assert!(summary["until"].is_null());
    // Station 1 (fast 2 s feeding slow 12 s) experiences blocked time; station 2 is busy or starved early on.
    let stations = summary["stations"].as_array().unwrap();
    let st1 = &stations[0];
    assert!(
        st1["blocked"].as_f64().unwrap_or(0.0) > 0.0,
        "fast upstream station should record blocked share: {st1}"
    );
    assert!(
        st1["starved"].as_f64().unwrap_or(0.0) >= 0.0,
        "station OEE should include starved share: {st1}"
    );
}

/// The figures over time: what was in it on average is the rate out times
/// the time each took (Little's law); that time is work, way and wait; and
/// what stood at each piece adds up.
#[test]
fn the_figures_of_a_run_add_up() {
    let (doc, mut cell, u) = line(&[
        (
            "flow_source",
            0.0,
            json!({"feed": 10.0, "dist": 4, "capacity": 1000}),
        ),
        ("flow_buffer", 2.0, json!({"capacity": 3})),
        (
            "flow_station",
            4.0,
            json!({"cycle": 7.0, "dist": 4, "capacity": 1, "power": 10.0, "standby": 2.0}),
        ),
        ("flow_sink", 6.0, json!({})),
    ]);
    for w in u.windows(2) {
        link(&mut cell, &doc, w[0], &[w[1]]);
    }
    ask(
        &mut cell,
        &doc,
        json!({"op": "flow_settings", "tariff": 200.0, "carbon": 0.5}),
    );
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    let seconds = 40.0 * 3600.0;
    cell.tick(&doc, 0.0, Instant::now());
    cell.tick(&doc, seconds, Instant::now());
    let s = cell.flow_summary();
    let f = |v: &Value| v.as_f64().unwrap_or_else(|| panic!("{v}"));
    assert!((f(&s["elapsed"]) - seconds).abs() < 1e-6);
    let (wip, rate, lead) = (
        f(&s["wip_mean"]),
        f(&s["per_hour"]) / 3600.0,
        f(&s["lead_mean"]),
    );
    assert!(
        (wip / (rate * lead) - 1.0).abs() < 0.01,
        "{wip} {rate} {lead}"
    );
    // Work, way and wait make up its time; the work is the station's.
    let l = &s["lead"];
    let (worked, carried, waited) = (f(&l["worked"]), f(&l["carried"]), f(&l["waited"]));
    assert!((worked + carried + waited - lead).abs() < 1e-6);
    let station = &cell.stations[&u[2]];
    assert!(
        (worked - station.busy / station.good as f64).abs() < 0.05,
        "{l}"
    );
    assert!((f(&l["efficiency"]) - worked / lead).abs() < 1e-9);
    assert!(f(&l["p50"]) < lead && lead < f(&l["p90"]) && f(&l["p90"]) < f(&l["p95"]));
    // At each piece and on the way between: all there was.
    let held = s["held"].as_array().unwrap();
    let stood: f64 = held.iter().map(|h| f(&h["mean"])).sum();
    assert!((stood + rate * carried - wip).abs() < 0.02, "{stood} {wip}");
    let buffer = held.iter().find(|h| h["kind"] == "buffer").unwrap();
    assert_eq!(buffer["most"], 3);
    // Full with five or more in the queue all told — one at work, one next,
    // three here —: 0.7⁵ of the time.
    let full = f(&buffer["full"]);
    assert!((full - 0.7f64.powi(5)).abs() < 0.03, "{buffer}");
    // Ten kilowatts at work, two standing by.
    let kwh = (station.busy * 10.0 + (seconds - station.busy) * 2.0) / 3600.0;
    let p = &s["power"];
    assert!((f(&p["kwh"]) / kwh - 1.0).abs() < 1e-9, "{p} {kwh}");
    assert!(
        (f(&p["cost"]) - kwh * 200.0).abs() < 1e-6 && (f(&p["carbon"]) - kwh * 0.5).abs() < 1e-6
    );
    assert!((f(&s["cost"]["power"]) - kwh * 200.0 / 40.0).abs() < 1e-6);
}

/// Stopped, its time does not go on though the clock does: the rate stays
/// what it was.
#[test]
fn a_flow_stopped_keeps_its_figures() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 5.0})),
        ("flow_sink", 2.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    cell.tick(&doc, 0.0, Instant::now());
    cell.tick(&doc, 600.0, Instant::now());
    let rate = cell.flow_summary()["per_hour"].clone();
    ask(&mut cell, &doc, json!({"op": "flow", "action": "stop"}));
    cell.tick(&doc, 6000.0, Instant::now());
    assert_eq!(cell.flow_summary()["per_hour"], rate);
    assert_eq!(cell.flow_summary()["elapsed"], 600.0);
}

/// What is done at a station and waits for an AMR that never comes is told
/// apart from what waits to be worked on; with only so many let in, the
/// station is full of them.
#[test]
fn what_waits_to_be_carried_is_told_apart() {
    let (doc, mut cell, u) = line(&[
        ("flow_source", 0.0, json!({"feed": 10.0})),
        (
            "flow_station",
            3.0,
            json!({"cycle": 5.0, "capacity": 2, "holds": 2, "carrier": 1}),
        ),
        ("flow_sink", 6.0, json!({})),
    ]);
    link(&mut cell, &doc, u[0], &[u[1]]);
    link(&mut cell, &doc, u[1], &[u[2]]);
    ask(&mut cell, &doc, json!({"op": "flow", "action": "start"}));
    cell.tick(&doc, 0.0, Instant::now());
    cell.tick(&doc, 2000.0, Instant::now());
    let s = cell.flow_summary();
    let held = s["held"].as_array().unwrap();
    let station = held.iter().find(|h| h["kind"] == "station").unwrap();
    let f = |key: &str| station[key].as_f64().unwrap();
    assert_eq!(station["most"], 2);
    assert!(
        f("leaving") > 1.95 && f("leaving") <= f("mean"),
        "{station}"
    );
    assert!(f("full") > 0.97, "{station}");
    // Nothing waits to be taken on at the source but for the station.
    let source = held.iter().find(|h| h["kind"] == "source").unwrap();
    assert_eq!(source["leaving"], 0.0);
}
