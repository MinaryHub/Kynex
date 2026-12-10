//! High-productivity modeling convenience operations on [`super::Stage`]:
//! - Automatic process-flow linking (`auto_link` on snap/sequential placement
//!   and `chain_flow` on linear arrays)
//! - 1-click Robot Pick & Place / Machine-Tending OLP program generation
//!   (`auto_teach`)
//! - 1-click Standard Line & Cell Blueprint Wizard (`wizard`)
//! - Multi-select equipment role & parameter bulk editing (`role_many`)

use kreate_math::{DAffine3, DVec3};
use kreate_scene::{Document, Uid};
use serde_json::{json, Value};

use crate::library::{self, EQUIPMENT, PER_ITEM};

use super::Stage;

const STRUCTURE_TEMPLATES: &[&str] = &[
    "fence",
    "guard_rail",
    "factory_wall",
    "factory_column",
    "floor_zone",
    "ceiling_light",
    "crane_rail",
    "oht_rail",
    "roll_door",
    "pipe_rack",
    "amr_stop",
    "overhead_crane",
    "pedestal",
];

pub(super) fn is_op(op: &str) -> bool {
    matches!(op, "auto_teach" | "wizard" | "role_many")
}

fn parse_uid(v: &Value) -> Option<u64> {
    v.as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .or_else(|| v.as_u64())
}

fn item_root_of(uid: u64) -> Option<u64> {
    (uid >= EQUIPMENT).then(|| EQUIPMENT + ((uid - EQUIPMENT) / PER_ITEM) * PER_ITEM)
}

fn same_item_or_uid(a: u64, b: u64) -> bool {
    a == b || (item_root_of(a).is_some() && item_root_of(a) == item_root_of(b))
}

impl Stage {
    /// Post-hook after [`Stage::library_op`] to wire `flow_next` automatically
    /// within the same undo snapshot when `auto_link` or `chain_flow` is asked.
    pub(super) fn after_library_op(&mut self, doc: &Document, body: &str, reply: &str) {
        let Ok(req) = serde_json::from_str::<Value>(body) else {
            return;
        };
        let Ok(ans) = serde_json::from_str::<Value>(reply) else {
            return;
        };
        if ans["ok"] != true {
            return;
        }
        match req["op"].as_str().unwrap_or("") {
            "place" if req["auto_link"] == true => {
                if let Some([from, to]) = ans["snapped_flow"]
                    .as_array()
                    .and_then(|a| Some([parse_uid(a.first()?)?, parse_uid(a.get(1)?)?]))
                {
                    let _ = self.auto_link_flow(doc, from, to);
                } else if let (Some(from), Some(to)) =
                    (parse_uid(&req["link_from"]), parse_uid(&ans["root"]))
                {
                    let _ = self.auto_link_flow(doc, from, to);
                }
            }
            "move" if req["auto_link"] == true => {
                if let Some([from, to]) = ans["snapped_flow"]
                    .as_array()
                    .and_then(|a| Some([parse_uid(a.first()?)?, parse_uid(a.get(1)?)?]))
                {
                    let _ = self.auto_link_flow(doc, from, to);
                }
            }
            "duplicate" if req["chain_flow"] == true => {
                let (Some(copies), Some(made)) = (req["copies"].as_array(), ans["made"].as_array())
                else {
                    return;
                };
                if copies.len() != made.len() {
                    return;
                }
                let mut chains: std::collections::BTreeMap<u64, Vec<u64>> =
                    std::collections::BTreeMap::new();
                for (c, m) in copies.iter().zip(made.iter()) {
                    let (Some(src_id), Some(dst_root)) =
                        (c["item"].as_u64(), parse_uid(&m["root"]))
                    else {
                        continue;
                    };
                    let entry = chains.entry(src_id).or_insert_with(|| {
                        self.library
                            .items()
                            .iter()
                            .find(|i| i.id == src_id)
                            .map(|i| vec![i.root_uid()])
                            .unwrap_or_default()
                    });
                    if !entry.is_empty() {
                        entry.push(dst_root);
                    }
                }
                for chain in chains.values() {
                    for pair in chain.windows(2) {
                        let _ = self.auto_link_flow(doc, pair[0], pair[1]);
                    }
                }
            }
            _ => {}
        }
    }

    /// Resolves `uid` (an object or equipment root) to a flow component UID,
    /// assigning `station` when the target is an unroled processing machine.
    fn resolve_for_flow(&mut self, doc: &Document, uid: u64, as_sender: bool) -> Option<u64> {
        let scene = self.base.as_ref().unwrap_or(doc);
        let cell: Value = serde_json::from_str(&self.cell.to_json(scene)).ok()?;
        let comps = cell["components"].as_array()?;

        // Already a flow component or cell component on this item/object?
        let found = comps
            .iter()
            .find(|c| parse_uid(&c["object"]) == Some(uid))
            .or_else(|| {
                comps.iter().find(|c| {
                    parse_uid(&c["object"]).is_some_and(|u| same_item_or_uid(u, uid))
                        && matches!(
                            c["kind"].as_str().unwrap_or(""),
                            "source"
                                | "station"
                                | "buffer"
                                | "sink"
                                | "conveyor"
                                | "cnc"
                                | "molder"
                                | "amr"
                                | "amr_stop"
                                | "operator"
                        )
                })
            });

        if let Some(c) = found {
            let c_uid = parse_uid(&c["object"])?;
            let kind = c["kind"].as_str().unwrap_or("");
            match kind {
                "source" | "station" | "buffer" | "conveyor" => return Some(c_uid),
                "sink" => return (!as_sender).then_some(c_uid),
                "cnc" | "molder" => {
                    let cycle = c["props"]["cycle"].as_f64().unwrap_or(20.0);
                    let req = json!({
                        "op": "role",
                        "object": c_uid.to_string(),
                        "kind": "station",
                        "props": { "cycle": cycle },
                    });
                    let ans: Value =
                        serde_json::from_str(&self.cell.handle(scene, &req.to_string())).ok()?;
                    return (ans["ok"] == true).then_some(c_uid);
                }
                _ => return None,
            }
        }

        // Check if `uid` belongs to a library item that can become a station.
        if let Some(root) = item_root_of(uid) {
            let item = self.library.items().iter().find(|i| i.root_uid() == root)?;
            if STRUCTURE_TEMPLATES.contains(&item.template.as_str()) {
                return None;
            }
            if library::template(&item.template).is_some_and(|t| t.group == "로봇") {
                return None;
            }
            let req = json!({
                "op": "role",
                "object": root.to_string(),
                "kind": "station",
                "props": {},
            });
            let ans: Value =
                serde_json::from_str(&self.cell.handle(scene, &req.to_string())).ok()?;
            return (ans["ok"] == true).then_some(root);
        }
        None
    }

    /// Connects `from_raw → to_raw` in `flow_next` if both can participate in
    /// the process flow and are not already linked.
    pub(super) fn auto_link_flow(&mut self, doc: &Document, from_raw: u64, to_raw: u64) -> bool {
        if same_item_or_uid(from_raw, to_raw) {
            return false;
        }
        let Some(from) = self.resolve_for_flow(doc, from_raw, true) else {
            return false;
        };
        let Some(to) = self.resolve_for_flow(doc, to_raw, false) else {
            return false;
        };
        if from == to {
            return false;
        }
        let scene = self.base.as_ref().unwrap_or(doc);
        let Ok(cell) = serde_json::from_str::<Value>(&self.cell.to_json(scene)) else {
            return false;
        };
        let mut next: Vec<String> = cell["components"]
            .as_array()
            .and_then(|list| list.iter().find(|c| parse_uid(&c["object"]) == Some(from)))
            .and_then(|c| c["flow"]["next"].as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let to_str = to.to_string();
        if next.contains(&to_str) {
            return true;
        }
        next.push(to_str);
        let req = json!({
            "op": "flow_next",
            "object": from.to_string(),
            "next": next,
        });
        let reply = self.cell.handle(scene, &req.to_string());
        let _ = self.cell.take_changed();
        serde_json::from_str::<Value>(&reply).is_ok_and(|v| v["ok"] == true)
    }

    pub(super) fn convenience_op(&mut self, doc: &Document, op: &str, body: &str) -> String {
        let req: Value = match serde_json::from_str(body) {
            Ok(v) => v,
            Err(e) => return json!({ "ok": false, "error": format!("not JSON: {e}") }).to_string(),
        };
        let result = match op {
            "auto_teach" => self.auto_teach_op(doc, &req),
            "wizard" => self.wizard_op(doc, &req),
            "role_many" => self.role_many_op(doc, &req),
            _ => Err(format!("unknown op {op:?}")),
        };
        match result {
            Ok(v) => v.to_string(),
            Err(e) => json!({ "ok": false, "error": e }).to_string(),
        }
    }

    // ---- 1. Bulk multi-select role & props (`role_many`) -------------------

    fn role_many_op(&mut self, doc: &Document, req: &Value) -> Result<Value, String> {
        let raw_list = req["objects"]
            .as_array()
            .ok_or("적용할 설비 목록(objects)이 없습니다")?;
        if raw_list.is_empty() || raw_list.len() > 200 {
            return Err("설비는 1–200개까지 한 번에 바꿀 수 있습니다".into());
        }
        let explicit_kind =
            req.get("kind")
                .and_then(|k| if k.is_null() { Some("") } else { k.as_str() });
        let patch_props = req["props"].as_object().cloned().unwrap_or_default();

        let scene = self.base.as_ref().unwrap_or(doc);
        let cell: Value =
            serde_json::from_str(&self.cell.to_json(scene)).map_err(|e| e.to_string())?;
        let comps = cell["components"].as_array();

        let mut updated = 0usize;
        for entry in raw_list {
            let Some(raw_uid) = parse_uid(entry) else {
                continue;
            };
            // Find existing component on this UID or under the same placed item.
            let existing = comps.and_then(|list| {
                list.iter()
                    .find(|c| parse_uid(&c["object"]) == Some(raw_uid))
                    .or_else(|| {
                        list.iter().find(|c| {
                            parse_uid(&c["object"]).is_some_and(|u| same_item_or_uid(u, raw_uid))
                                && !matches!(
                                    c["kind"].as_str().unwrap_or(""),
                                    "door" | "gripper" | "connector"
                                )
                        })
                    })
            });
            let target_uid = existing
                .and_then(|c| parse_uid(&c["object"]))
                .unwrap_or(raw_uid);
            let cur_kind = existing.and_then(|c| c["kind"].as_str()).unwrap_or("");
            let next_kind = match explicit_kind {
                Some("") => None,
                Some(k) => Some(k),
                None if !cur_kind.is_empty() => Some(cur_kind),
                None => continue,
            };
            let mut merged = serde_json::Map::new();
            if next_kind == Some(cur_kind) {
                if let Some(cur_props) = existing.and_then(|c| c["props"].as_object()) {
                    for (k, v) in cur_props {
                        merged.insert(k.clone(), v.clone());
                    }
                }
            }
            for (k, v) in &patch_props {
                merged.insert(k.clone(), v.clone());
            }
            let sub = json!({
                "op": "role",
                "object": target_uid.to_string(),
                "kind": next_kind,
                "props": Value::Object(merged),
            });
            let reply = self.cell.handle(scene, &sub.to_string());
            if serde_json::from_str::<Value>(&reply).is_ok_and(|v| v["ok"] == true) {
                updated += 1;
            }
        }
        let _ = self.cell.take_changed();
        Ok(json!({ "ok": true, "updated": updated }))
    }

    // ---- 2. 1-Click Robot Pick & Place / Machine-Tending (`auto_teach`) ----

    fn auto_teach_op(&mut self, doc: &Document, req: &Value) -> Result<Value, String> {
        let robot = parse_uid(&req["robot"]).ok_or("로봇을 지정하세요")?;
        let source_raw = parse_uid(&req["source"]).ok_or("공급(집을 곳) 설비를 고르세요")?;
        let target_raw = parse_uid(&req["target"]).ok_or("배출(놓을 곳) 설비를 고르세요")?;
        let machine_raw = parse_uid(&req["machine"]).filter(|m| *m != 0);
        let approach = req["approach"].as_f64().unwrap_or(0.15).clamp(0.02, 0.60);
        let clear = req["clear"] != false;
        let close = req["close"] != false;

        let scene = self.base.clone().unwrap_or_else(|| doc.clone());
        let kin = kynex_kin::Kinematics::of(&scene, robot)
            .ok_or("선택한 물체는 관절이 있는 로봇이 아닙니다")?;
        if kin.vars.is_empty() {
            return Err("로봇에 움직이는 관절이 없습니다".into());
        }

        let cell: Value =
            serde_json::from_str(&self.cell.to_json(&scene)).map_err(|e| e.to_string())?;
        let comps = cell["components"]
            .as_array()
            .ok_or("셀 구성 정보를 읽지 못했습니다")?;

        // Resolve tool / gripper on this robot.
        let gripper_uid = comps
            .iter()
            .find(|c| c["kind"] == "gripper" && parse_uid(&c["robot"]) == Some(robot))
            .and_then(|c| parse_uid(&c["object"]));
        let requested_tool = parse_uid(&req["tool"]).filter(|t| kin.contains(*t));
        let flange = kynex_model::robots(&scene)
            .into_iter()
            .find(|r| r.root == robot)
            .and_then(|r| r.tool);
        let tool_uid = requested_tool
            .or_else(|| gripper_uid.filter(|g| kin.contains(*g)))
            .or(flange)
            .ok_or("로봇의 TCP(툴·그리퍼) 링크를 찾지 못했습니다")?;

        let active_gripper = requested_tool
            .filter(|t| {
                comps
                    .iter()
                    .any(|c| c["kind"] == "gripper" && parse_uid(&c["object"]) == Some(*t))
            })
            .or(gripper_uid);

        let find_comp = |raw: u64, preferred: &[&str]| -> Option<&Value> {
            comps
                .iter()
                .find(|c| parse_uid(&c["object"]) == Some(raw))
                .or_else(|| {
                    comps.iter().find(|c| {
                        parse_uid(&c["object"]).is_some_and(|u| same_item_or_uid(u, raw))
                            && preferred.contains(&c["kind"].as_str().unwrap_or(""))
                    })
                })
        };

        let vec3_of = |v: &Value| -> Option<DVec3> {
            let a = v.as_array()?;
            Some(DVec3::new(
                a.first()?.as_f64()?,
                a.get(1)?.as_f64()?,
                a.get(2)?.as_f64()?,
            ))
        };

        let object_top = |raw: u64| -> Option<DVec3> {
            let mut lo = DVec3::splat(f64::INFINITY);
            let mut hi = DVec3::splat(f64::NEG_INFINITY);
            for (id, obj) in scene.objects() {
                let u = obj.uid.raw();
                if !same_item_or_uid(u, raw) {
                    continue;
                }
                let world = scene.world_transform(id);
                if let Some(mesh) = obj.mesh().and_then(|m| scene.mesh(m)) {
                    for p in mesh.positions() {
                        let v = world.transform_point3(p.as_dvec3());
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                }
            }
            (lo.x <= hi.x).then(|| DVec3::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5, hi.z))
        };

        let src_comp = find_comp(
            source_raw,
            &[
                "infeed", "conveyor", "source", "buffer", "station", "outfeed",
            ],
        );
        let src_uid = src_comp
            .and_then(|c| parse_uid(&c["object"]))
            .unwrap_or(source_raw);
        let src_kind = src_comp.and_then(|c| c["kind"].as_str()).unwrap_or("");
        let pick_at = src_comp
            .and_then(|c| {
                c["slots"]
                    .as_array()
                    .and_then(|s| s.first())
                    .and_then(vec3_of)
                    .or_else(|| vec3_of(&c["seat"]))
                    .or_else(|| vec3_of(&c["flow"]["at"]))
            })
            .or_else(|| object_top(source_raw))
            .ok_or("공급 설비의 작업 위치를 찾지 못했습니다")?;

        let dst_comp = find_comp(
            target_raw,
            &["outfeed", "conveyor", "sink", "buffer", "station", "infeed"],
        );
        let dst_uid = dst_comp
            .and_then(|c| parse_uid(&c["object"]))
            .unwrap_or(target_raw);
        let dst_kind = dst_comp.and_then(|c| c["kind"].as_str()).unwrap_or("");
        let place_at = dst_comp
            .and_then(|c| {
                c["slots"]
                    .as_array()
                    .and_then(|s| s.first())
                    .and_then(vec3_of)
                    .or_else(|| vec3_of(&c["seat"]))
                    .or_else(|| vec3_of(&c["flow"]["at"]))
            })
            .or_else(|| object_top(target_raw))
            .ok_or("배출 설비의 작업 위치를 찾지 못했습니다")?;

        let machine_info = if let Some(m_raw) = machine_raw {
            let mc = find_comp(m_raw, &["cnc", "molder"])
                .ok_or("가공 설비는 로봇 셀 역할(CNC 장비 또는 사출 성형기)이어야 합니다")?;
            let m_kind = mc["kind"].as_str().unwrap_or("");
            if !matches!(m_kind, "cnc" | "molder") {
                return Err(
                    "가공 설비는 로봇 셀 역할(CNC 장비 또는 사출 성형기)이어야 합니다".into(),
                );
            }
            let m_uid = parse_uid(&mc["object"]).ok_or("가공 설비 ID 오류")?;
            let seat = vec3_of(&mc["seat"])
                .or_else(|| object_top(m_uid))
                .ok_or("가공 설비에 척(chuck)·금형(mould) 위치가 없습니다")?;
            Some((m_uid, m_kind.to_string(), seat))
        } else {
            None
        };

        // Ensure an infeed pallet has stock ready so pressing Play immediately works.
        if src_kind == "infeed" {
            let empty_pallet = !cell["parts"].as_array().is_some_and(|p| !p.is_empty());
            if empty_pallet {
                let _ = self.cell.handle(
                    &scene,
                    &json!({ "op": "fill", "object": src_uid.to_string() }).to_string(),
                );
                let _ = self.cell.take_changed();
            }
        }

        let r_str = robot.to_string();
        let t_str = tool_uid.to_string();
        if clear {
            let (ans, ch) = self.posing.handle(
                &scene,
                &json!({ "op": "clear", "robot": r_str, "tool": t_str }).to_string(),
            );
            self.placed.changed.extend(ch.changed);
            let v: Value = serde_json::from_str(&ans).unwrap_or_default();
            if v["ok"] != true {
                return Err(v["error"].as_str().unwrap_or("프로그램 초기화 실패").into());
            }
        }

        let tool_ref = kin
            .tool(tool_uid, DAffine3::IDENTITY)
            .ok_or("툴 프레임을 구성하지 못했습니다")?;
        let base_pos = scene
            .object_by_uid(Uid::from_raw(robot))
            .map(|id| scene.world_transform(id).translation)
            .unwrap_or(DVec3::ZERO);

        let mut missed = 0usize;
        let mut steps_added = 0usize;

        let teach_pt = |posing: &mut crate::pose::Posing,
                        placed: &mut kreate_scene::Changes,
                        at: DVec3,
                        kind: &str|
         -> Result<bool, String> {
            if kind == "joint" {
                let q = posing.positions(&kin, robot);
                let now_xy = kin.pose(&q, &tool_ref).translation - base_pos;
                let want_xy = at - base_pos;
                if now_xy.truncate().length_squared() > 1e-6
                    && want_xy.truncate().length_squared() > 1e-6
                {
                    let turn = (want_xy.y.atan2(want_xy.x) - now_xy.y.atan2(now_xy.x)
                        + std::f64::consts::PI)
                        .rem_euclid(std::f64::consts::TAU)
                        - std::f64::consts::PI;
                    let target_j0 = if kin.vars[0].limited() {
                        (q[0] + turn).clamp(kin.vars[0].lower, kin.vars[0].upper)
                    } else {
                        q[0] + turn
                    };
                    let (_, ch) = posing.handle(
                        &scene,
                        &json!({
                            "op": "jog",
                            "robot": r_str,
                            "joint": kin.vars[0].uid.to_string(),
                            "position": target_j0,
                        })
                        .to_string(),
                    );
                    placed.changed.extend(ch.changed);
                }
            }
            let (ik_ans, ch) = posing.handle(
                &scene,
                &json!({
                    "op": "ik",
                    "robot": r_str,
                    "tool": t_str,
                    "position": [at.x, at.y, at.z],
                    "rotation": [1.0, 0.0, 0.0, 0.0],
                    "restarts": 30,
                })
                .to_string(),
            );
            placed.changed.extend(ch.changed);
            let ik_val: Value = serde_json::from_str(&ik_ans).unwrap_or_default();
            let reached = ik_val["reached"] == true;
            let (t_ans, ch2) = posing.handle(
                &scene,
                &json!({
                    "op": "teach",
                    "robot": r_str,
                    "tool": t_str,
                    "kind": kind,
                })
                .to_string(),
            );
            placed.changed.extend(ch2.changed);
            let t_val: Value = serde_json::from_str(&t_ans).unwrap_or_default();
            if t_val["ok"] != true {
                return Err(t_val["error"].as_str().unwrap_or("지점 티칭 실패").into());
            }
            Ok(reached)
        };

        let add_act = |posing: &mut crate::pose::Posing, step: Value| -> Result<(), String> {
            let (ans, _) = posing.handle(
                &scene,
                &json!({
                    "op": "add",
                    "robot": r_str,
                    "tool": t_str,
                    "step": step,
                })
                .to_string(),
            );
            let v: Value = serde_json::from_str(&ans).unwrap_or_default();
            if v["ok"] != true {
                return Err(v["error"].as_str().unwrap_or("동작 추가 실패").into());
            }
            Ok(())
        };

        let up = DVec3::Z * approach;

        // 1) Pick from source (skip for injection molder unload-only when source == machine)
        let molder_unload_only = machine_info.as_ref().is_some_and(|(m_uid, m_kind, _)| {
            m_kind == "molder" && same_item_or_uid(*m_uid, src_uid)
        });

        if !molder_unload_only {
            if src_kind == "conveyor" {
                add_act(
                    &mut self.posing,
                    json!({ "type": "wait", "machine": src_uid.to_string(), "signal": "part_at_end" }),
                )?;
                steps_added += 1;
            }
            for (pt, kind) in [(pick_at + up, "joint"), (pick_at, "linear")] {
                if !teach_pt(&mut self.posing, &mut self.placed, pt, kind)? {
                    missed += 1;
                }
                steps_added += 1;
            }
            if let Some(g) = active_gripper {
                add_act(
                    &mut self.posing,
                    json!({ "type": "grip", "gripper": g.to_string() }),
                )?;
                steps_added += 1;
            }
            if !teach_pt(&mut self.posing, &mut self.placed, pick_at + up, "linear")? {
                missed += 1;
            }
            steps_added += 1;
        }

        // 2) Optional machine tending (`cnc` load+cycle+unload, or `molder` cycle+unload)
        if let Some((m_uid, m_kind, seat)) = machine_info {
            let m_str = m_uid.to_string();
            let to_robot = DVec3::new(base_pos.x - seat.x, base_pos.y - seat.y, 0.0);
            let outward = if to_robot.length_squared() > 1e-6 {
                to_robot.normalize() * 0.55
            } else {
                DVec3::new(0.0, -0.55, 0.0)
            };
            let stand_clear = seat + outward + up;

            if m_kind == "cnc" {
                add_act(
                    &mut self.posing,
                    json!({ "type": "command", "machine": m_str, "command": "open" }),
                )?;
                add_act(
                    &mut self.posing,
                    json!({ "type": "wait", "machine": m_str, "signal": "door_open" }),
                )?;
                steps_added += 2;

                for (pt, kind) in [(seat + up, "joint"), (seat, "linear")] {
                    if !teach_pt(&mut self.posing, &mut self.placed, pt, kind)? {
                        missed += 1;
                    }
                    steps_added += 1;
                }
                if let Some(g) = active_gripper {
                    add_act(
                        &mut self.posing,
                        json!({ "type": "release", "gripper": g.to_string() }),
                    )?;
                    steps_added += 1;
                }
                for (pt, kind) in [(seat + up, "linear"), (stand_clear, "linear")] {
                    if !teach_pt(&mut self.posing, &mut self.placed, pt, kind)? {
                        missed += 1;
                    }
                    steps_added += 1;
                }

                for act in [
                    json!({ "type": "command", "machine": m_str, "command": "clamp" }),
                    json!({ "type": "command", "machine": m_str, "command": "close" }),
                    json!({ "type": "wait", "machine": m_str, "signal": "door_closed" }),
                    json!({ "type": "command", "machine": m_str, "command": "start" }),
                    json!({ "type": "wait", "machine": m_str, "signal": "done" }),
                    json!({ "type": "command", "machine": m_str, "command": "open" }),
                    json!({ "type": "wait", "machine": m_str, "signal": "door_open" }),
                    json!({ "type": "command", "machine": m_str, "command": "unclamp" }),
                ] {
                    add_act(&mut self.posing, act)?;
                    steps_added += 1;
                }

                let finished_seat =
                    seat + DVec3::Z * ((crate::cell::FINISHED.1 - crate::cell::RAW.1) * 0.5);
                for (pt, kind) in [(seat + up, "linear"), (finished_seat, "linear")] {
                    if !teach_pt(&mut self.posing, &mut self.placed, pt, kind)? {
                        missed += 1;
                    }
                    steps_added += 1;
                }
                if let Some(g) = active_gripper {
                    add_act(
                        &mut self.posing,
                        json!({ "type": "grip", "gripper": g.to_string() }),
                    )?;
                    steps_added += 1;
                }
                for (pt, kind) in [(seat + up, "linear"), (stand_clear, "linear")] {
                    if !teach_pt(&mut self.posing, &mut self.placed, pt, kind)? {
                        missed += 1;
                    }
                    steps_added += 1;
                }
            } else {
                // Injection molder: close guard -> mold -> open guard -> pick molded part
                if !molder_unload_only {
                    add_act(
                        &mut self.posing,
                        json!({ "type": "command", "machine": m_str, "command": "open" }),
                    )?;
                    add_act(
                        &mut self.posing,
                        json!({ "type": "wait", "machine": m_str, "signal": "door_open" }),
                    )?;
                    steps_added += 2;
                    for (pt, kind) in [(seat + up, "joint"), (seat, "linear")] {
                        if !teach_pt(&mut self.posing, &mut self.placed, pt, kind)? {
                            missed += 1;
                        }
                        steps_added += 1;
                    }
                    if let Some(g) = active_gripper {
                        add_act(
                            &mut self.posing,
                            json!({ "type": "release", "gripper": g.to_string() }),
                        )?;
                        steps_added += 1;
                    }
                    for (pt, kind) in [(seat + up, "linear"), (stand_clear, "linear")] {
                        if !teach_pt(&mut self.posing, &mut self.placed, pt, kind)? {
                            missed += 1;
                        }
                        steps_added += 1;
                    }
                } else {
                    if !teach_pt(&mut self.posing, &mut self.placed, stand_clear, "joint")? {
                        missed += 1;
                    }
                    steps_added += 1;
                }

                for act in [
                    json!({ "type": "command", "machine": m_str, "command": "close" }),
                    json!({ "type": "wait", "machine": m_str, "signal": "door_closed" }),
                    json!({ "type": "command", "machine": m_str, "command": "start" }),
                    json!({ "type": "wait", "machine": m_str, "signal": "done" }),
                    json!({ "type": "command", "machine": m_str, "command": "open" }),
                    json!({ "type": "wait", "machine": m_str, "signal": "door_open" }),
                ] {
                    add_act(&mut self.posing, act)?;
                    steps_added += 1;
                }
                for (pt, kind) in [(seat + up, "linear"), (seat, "linear")] {
                    if !teach_pt(&mut self.posing, &mut self.placed, pt, kind)? {
                        missed += 1;
                    }
                    steps_added += 1;
                }
                if let Some(g) = active_gripper {
                    add_act(
                        &mut self.posing,
                        json!({ "type": "grip", "gripper": g.to_string() }),
                    )?;
                    steps_added += 1;
                }
                for (pt, kind) in [(seat + up, "linear"), (stand_clear, "linear")] {
                    if !teach_pt(&mut self.posing, &mut self.placed, pt, kind)? {
                        missed += 1;
                    }
                    steps_added += 1;
                }
            }
        }

        // 3) Place at target
        for (pt, kind) in [(place_at + up, "joint"), (place_at, "linear")] {
            if !teach_pt(&mut self.posing, &mut self.placed, pt, kind)? {
                missed += 1;
            }
            steps_added += 1;
        }
        if let Some(g) = active_gripper {
            add_act(
                &mut self.posing,
                json!({ "type": "release", "gripper": g.to_string() }),
            )?;
            steps_added += 1;
        }
        if !teach_pt(&mut self.posing, &mut self.placed, place_at + up, "linear")? {
            missed += 1;
        }
        steps_added += 1;

        // 4) Advance pallet indices & enable cyclic playback
        if !molder_unload_only && matches!(src_kind, "infeed" | "outfeed") {
            add_act(
                &mut self.posing,
                json!({ "type": "next", "pallet": src_uid.to_string() }),
            )?;
            steps_added += 1;
        }
        if matches!(dst_kind, "infeed" | "outfeed") && dst_uid != src_uid {
            add_act(
                &mut self.posing,
                json!({ "type": "next", "pallet": dst_uid.to_string() }),
            )?;
            steps_added += 1;
        }
        let _ = self.posing.handle(
            &scene,
            &json!({ "op": "close", "robot": r_str, "close": close }).to_string(),
        );

        Ok(json!({
            "ok": true,
            "steps": steps_added,
            "missed": missed,
            "gripper": active_gripper.map(|g| g.to_string()),
        }))
    }

    // ---- 3. Standard Line & Cell Blueprint Wizard (`wizard`) ---------------

    fn free_origin(&self, req: &Value) -> (f64, f64) {
        if let (Some(x), Some(y)) = (req["x"].as_f64(), req["y"].as_f64()) {
            if x.is_finite() && y.is_finite() {
                return (x, y);
            }
        }
        if self.library.items().is_empty() {
            return (0.0, 0.0);
        }
        let min_y = self
            .library
            .items()
            .iter()
            .map(|i| i.at.y)
            .fold(0.0_f64, f64::min);
        (0.0, (min_y - 7.0).floor())
    }

    fn place_item(
        &mut self,
        doc: &Document,
        template: &str,
        at: [f64; 3],
        yaw: f64,
        params: Value,
    ) -> Result<u64, String> {
        let mut req = json!({
            "op": "place",
            "template": template,
            "at": at,
            "yaw": yaw,
            "snap": false,
            "settle": false,
        });
        if params.is_object() {
            req["params"] = params;
        }
        let ans: Value = serde_json::from_str(&self.library_op(doc, &req.to_string()))
            .map_err(|e| e.to_string())?;
        if ans["ok"] != true {
            return Err(ans["error"].as_str().unwrap_or("설비 배치 실패").into());
        }
        parse_uid(&ans["root"]).ok_or_else(|| "배치된 설비 ID를 찾지 못했습니다".into())
    }

    fn wizard_op(&mut self, doc: &Document, req: &Value) -> Result<Value, String> {
        let blueprint = req["blueprint"].as_str().unwrap_or("serial_line");
        let (ox, oy) = self.free_origin(req);
        let cycle = req["cycle"].as_f64().unwrap_or(20.0).clamp(0.5, 86400.0);
        let feed = req["feed"].as_f64().unwrap_or(cycle).clamp(0.5, 86400.0);

        match blueprint {
            "serial_line" => {
                let count = (req["stations"].as_u64().unwrap_or(3) as usize).clamp(1, 12);
                let machine_tpl = req["machine_tpl"].as_str().unwrap_or("flow_station");
                let with_belts = req["conveyors"] != false;
                let with_buffer = req["buffer"] != false;
                if library::template(machine_tpl).is_none() {
                    return Err(format!("알 수 없는 설비 템플릿: {machine_tpl}"));
                }

                let mut roots = Vec::new();
                let mut chain = Vec::new();
                let mut x = ox;

                let src = self.place_item(doc, "flow_source", [x, oy, 0.0], 0.0, json!({}))?;
                roots.push(src);
                chain.push(src);
                {
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": src.to_string(),
                            "kind": "source",
                            "props": { "feed": feed },
                        })
                        .to_string(),
                    );
                }

                for i in 0..count {
                    if with_belts {
                        x += 1.9;
                        let belt = self.place_item(
                            doc,
                            "conveyor",
                            [x, oy, 0.0],
                            0.0,
                            json!({ "length": 1.8 }),
                        )?;
                        roots.push(belt);
                        chain.push(belt);
                        x += 1.9;
                    } else {
                        x += 2.6;
                    }

                    let st = self.place_item(doc, machine_tpl, [x, oy, 0.0], 0.0, json!({}))?;
                    roots.push(st);
                    chain.push(st);
                    let st_flow = self.resolve_for_flow(doc, st, true).unwrap_or(st);
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": st_flow.to_string(),
                            "kind": "station",
                            "props": { "cycle": cycle },
                        })
                        .to_string(),
                    );

                    if with_buffer && count >= 2 && i + 2 == count {
                        x += 2.2;
                        let buf =
                            self.place_item(doc, "flow_buffer", [x, oy, 0.0], 0.0, json!({}))?;
                        roots.push(buf);
                        chain.push(buf);
                    }
                }

                if with_belts {
                    x += 1.9;
                    let belt = self.place_item(
                        doc,
                        "conveyor",
                        [x, oy, 0.0],
                        0.0,
                        json!({ "length": 1.8 }),
                    )?;
                    roots.push(belt);
                    chain.push(belt);
                    x += 1.9;
                } else {
                    x += 2.4;
                }
                let sink = self.place_item(doc, "flow_sink", [x, oy, 0.0], 0.0, json!({}))?;
                roots.push(sink);
                chain.push(sink);

                for pair in chain.windows(2) {
                    self.auto_link_flow(doc, pair[0], pair[1]);
                }
                let _ = self.cell.take_changed();
                Ok(json!({
                    "ok": true,
                    "blueprint": blueprint,
                    "roots": roots.iter().map(u64::to_string).collect::<Vec<_>>(),
                }))
            }

            "parallel_cell" => {
                let branches = (req["branches"].as_u64().unwrap_or(3) as usize).clamp(2, 8);
                let machine_tpl = req["machine_tpl"].as_str().unwrap_or("cnc_vmc");
                if library::template(machine_tpl).is_none() {
                    return Err(format!("알 수 없는 설비 템플릿: {machine_tpl}"));
                }

                let mut roots = Vec::new();
                let src = self.place_item(doc, "flow_source", [ox, oy, 0.0], 0.0, json!({}))?;
                roots.push(src);
                {
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": src.to_string(),
                            "kind": "source",
                            "props": { "feed": feed, "rule": 1 },
                        })
                        .to_string(),
                    );
                }

                let spacing = 3.0;
                let y0 = oy - (branches as f64 - 1.0) * spacing * 0.5;
                let mut stations = Vec::new();
                for i in 0..branches {
                    let y = y0 + i as f64 * spacing;
                    let st =
                        self.place_item(doc, machine_tpl, [ox + 4.0, y, 0.0], 0.0, json!({}))?;
                    roots.push(st);
                    stations.push(st);
                    let st_flow = self.resolve_for_flow(doc, st, true).unwrap_or(st);
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": st_flow.to_string(),
                            "kind": "station",
                            "props": { "cycle": cycle },
                        })
                        .to_string(),
                    );
                }

                let buf =
                    self.place_item(doc, "flow_buffer", [ox + 8.0, oy, 0.0], 0.0, json!({}))?;
                let sink =
                    self.place_item(doc, "flow_sink", [ox + 10.6, oy, 0.0], 0.0, json!({}))?;
                roots.push(buf);
                roots.push(sink);

                for st in &stations {
                    self.auto_link_flow(doc, src, *st);
                    self.auto_link_flow(doc, *st, buf);
                }
                self.auto_link_flow(doc, buf, sink);
                let _ = self.cell.take_changed();
                Ok(json!({
                    "ok": true,
                    "blueprint": blueprint,
                    "roots": roots.iter().map(u64::to_string).collect::<Vec<_>>(),
                }))
            }

            "robot_tending" => {
                let robot_tpl = req["robot_tpl"].as_str().unwrap_or("ur10e_tending");
                let machine_tpl = req["machine_tpl"].as_str().unwrap_or("cnc_lathe");
                let teach = req["auto_teach"] != false;
                if library::template(robot_tpl).is_none()
                    || library::template(machine_tpl).is_none()
                {
                    return Err("로봇 또는 가공기 템플릿을 찾지 못했습니다".into());
                }

                let is_molder = machine_tpl == "injection_molder";
                let machine_y = if is_molder { 1.15 } else { 0.78 };
                let ped = self.place_item(doc, "pedestal", [ox, oy, 0.0], 0.0, json!({}))?;
                let rob = self.place_item(doc, robot_tpl, [ox, oy, 0.7], 0.0, json!({}))?;
                let mach =
                    self.place_item(doc, machine_tpl, [ox, oy + machine_y, 0.0], 0.0, json!({}))?;
                let inf = self.place_item(
                    doc,
                    "infeed_station",
                    [ox - 0.82, oy + 0.05, 0.0],
                    0.0,
                    json!({}),
                )?;
                let outf =
                    self.place_item(doc, "outfeed_station", [ox, oy - 0.82, 0.0], 0.0, json!({}))?;

                {
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let role_kind = if is_molder { "molder" } else { "cnc" };
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": mach.to_string(),
                            "kind": role_kind,
                            "props": { "cycle": cycle },
                        })
                        .to_string(),
                    );
                }

                let mut taught_steps = 0u64;
                if teach {
                    // Find actual robot root UID inside `[rob, rob + PER_ITEM)`
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let robot_uid = kynex_model::robots(scene)
                        .into_iter()
                        .find(|r| same_item_or_uid(r.root, rob))
                        .map(|r| r.root)
                        .unwrap_or(rob);
                    let src_for_teach = if is_molder { mach } else { inf };
                    if let Ok(res) = self.auto_teach_op(
                        doc,
                        &json!({
                            "robot": robot_uid.to_string(),
                            "source": src_for_teach.to_string(),
                            "machine": mach.to_string(),
                            "target": outf.to_string(),
                            "approach": 0.15,
                            "clear": true,
                            "close": true,
                        }),
                    ) {
                        taught_steps = res["steps"].as_u64().unwrap_or(0);
                    }
                }
                let _ = self.cell.take_changed();
                let roots: Vec<String> = [ped, rob, mach, inf, outf]
                    .into_iter()
                    .map(|u| u.to_string())
                    .collect();
                Ok(json!({
                    "ok": true,
                    "blueprint": blueprint,
                    "taught_steps": taught_steps,
                    "roots": roots,
                }))
            }

            "amr_loop" => {
                let amr_count = (req["amrs"].as_u64().unwrap_or(2) as usize).clamp(1, 8);
                let st_count = (req["stations"].as_u64().unwrap_or(2) as usize).clamp(1, 6);
                let mut roots = Vec::new();

                let span = (st_count as f64 + 1.0) * 4.0;
                let src =
                    self.place_item(doc, "flow_source", [ox, oy + 1.6, 0.0], 0.0, json!({}))?;
                roots.push(src);
                {
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": src.to_string(),
                            "kind": "source",
                            "props": { "feed": feed },
                        })
                        .to_string(),
                    );
                }

                let mut flow_nodes = vec![src];
                let mut top_stops = Vec::new();
                let s0 = self.place_item(doc, "amr_stop", [ox, oy, 0.0], 0.0, json!({}))?;
                roots.push(s0);
                top_stops.push(s0);

                for i in 1..=st_count {
                    let x = ox + i as f64 * 4.0;
                    let st =
                        self.place_item(doc, "flow_station", [x, oy + 1.6, 0.0], 0.0, json!({}))?;
                    let stop = self.place_item(doc, "amr_stop", [x, oy, 0.0], 0.0, json!({}))?;
                    roots.push(st);
                    roots.push(stop);
                    flow_nodes.push(st);
                    top_stops.push(stop);
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": st.to_string(),
                            "kind": "station",
                            "props": { "cycle": cycle },
                        })
                        .to_string(),
                    );
                }

                let sink =
                    self.place_item(doc, "flow_sink", [ox + span, oy + 1.6, 0.0], 0.0, json!({}))?;
                let s_end =
                    self.place_item(doc, "amr_stop", [ox + span, oy, 0.0], 0.0, json!({}))?;
                roots.push(sink);
                roots.push(s_end);
                flow_nodes.push(sink);
                top_stops.push(s_end);

                // Return leg along `oy - 2.6` with a charging stop in the middle.
                let ret_right =
                    self.place_item(doc, "amr_stop", [ox + span, oy - 2.6, 0.0], 0.0, json!({}))?;
                let charger = self.place_item(
                    doc,
                    "amr_stop",
                    [ox + span * 0.5, oy - 2.6, 0.0],
                    0.0,
                    json!({}),
                )?;
                let ret_left =
                    self.place_item(doc, "amr_stop", [ox, oy - 2.6, 0.0], 0.0, json!({}))?;
                roots.extend([ret_right, charger, ret_left]);

                {
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": charger.to_string(),
                            "kind": "amr_stop",
                            "props": { "charger": 1 },
                        })
                        .to_string(),
                    );
                }

                // Wire closed one-way loop: top left->right, then ret_right -> charger -> ret_left -> s0.
                let mut loop_stops = top_stops.clone();
                loop_stops.extend([ret_right, charger, ret_left]);
                for i in 0..loop_stops.len() {
                    let a = loop_stops[i];
                    let b = loop_stops[(i + 1) % loop_stops.len()];
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "amr_lanes",
                            "object": a.to_string(),
                            "next": [b.to_string()],
                            "oneway": true,
                        })
                        .to_string(),
                    );
                }

                // Place AMRs evenly along the loop stops.
                for i in 0..amr_count {
                    let stop_idx = (i * loop_stops.len()) / amr_count;
                    let stop_uid = loop_stops[stop_idx];
                    let pos = self
                        .library
                        .items()
                        .iter()
                        .find(|it| it.root_uid() == stop_uid)
                        .map(|it| [it.at.x, it.at.y, 0.0])
                        .unwrap_or([ox, oy - 2.6, 0.0]);
                    let amr = self.place_item(doc, "amr", pos, 0.0, json!({}))?;
                    roots.push(amr);
                }

                // Link process flow with AMR carrier (`by: 1`).
                for pair in flow_nodes.windows(2) {
                    self.auto_link_flow(doc, pair[0], pair[1]);
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "flow_carrier",
                            "object": pair[0].to_string(),
                            "to": pair[1].to_string(),
                            "by": 1,
                        })
                        .to_string(),
                    );
                }
                let _ = self.cell.take_changed();
                Ok(json!({
                    "ok": true,
                    "blueprint": blueprint,
                    "roots": roots.iter().map(u64::to_string).collect::<Vec<_>>(),
                }))
            }

            other => Err(format!("알 수 없는 마법사 템플릿: {other}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kreate_scene::Document;

    fn test_stage(name: &str) -> (Stage, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "kynex-conv-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("test.json");
        let stage = Stage::open(Some(file)).unwrap();
        (stage, dir)
    }

    #[test]
    fn conveyor_snap_and_linear_array_auto_link_flow() {
        let (mut stage, dir) = test_stage("snap");
        let doc = Document::new();
        let a1: Value = serde_json::from_str(&stage.library_op(
            &doc,
            &json!({"op": "place", "template": "conveyor", "at": [0.0, 0.0, 0.0], "snap": true, "auto_link": true}).to_string(),
        )).unwrap();
        assert_eq!(a1["ok"], true);
        // Place second conveyor near the outlet end of the first (`length=2.0`, outlet ~ x=1.05, new center ~ x=2.1).
        let a2: Value = serde_json::from_str(&stage.library_op(
            &doc,
            &json!({"op": "place", "template": "conveyor", "at": [2.12, 0.02, 0.0], "snap": true, "auto_link": true}).to_string(),
        )).unwrap();
        assert_eq!(a2["ok"], true);
        assert!(a2["snapped"].is_string(), "{a2}");
        assert!(a2["snapped_flow"].is_array(), "{a2}");

        let scene = stage.base.as_ref().unwrap_or(&doc);
        let cell: Value = serde_json::from_str(&stage.cell.to_json(scene)).unwrap();
        let linked = cell["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["flow"]["next"].as_array().is_some_and(|n| !n.is_empty()))
            .count();
        assert_eq!(
            linked, 1,
            "first conveyor should auto-link to second: {cell}"
        );

        // Linear array of 3 stations with `chain_flow: true` links s1 -> s2 -> s3.
        let s1: Value = serde_json::from_str(&stage.library_op(
            &doc,
            &json!({"op": "place", "template": "flow_station", "at": [0.0, 4.0, 0.0]}).to_string(),
        ))
        .unwrap();
        let id = s1["item"].as_u64().unwrap();
        let dup: Value = serde_json::from_str(
            &stage.library_op(
                &doc,
                &json!({
                    "op": "duplicate",
                    "chain_flow": true,
                    "copies": [
                        {"item": id, "at": [2.5, 4.0, 0.0], "yaw": 0.0},
                        {"item": id, "at": [5.0, 4.0, 0.0], "yaw": 0.0},
                    ]
                })
                .to_string(),
            ),
        )
        .unwrap();
        assert_eq!(dup["ok"], true);

        let scene = stage.base.as_ref().unwrap_or(&doc);
        let cell: Value = serde_json::from_str(&stage.cell.to_json(scene)).unwrap();
        let st_links = cell["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| {
                c["kind"] == "station"
                    && c["flow"]["next"].as_array().is_some_and(|n| !n.is_empty())
            })
            .count();
        assert_eq!(st_links, 2, "s1->s2 and s2->s3 should be chained: {cell}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wizard_robot_tending_auto_teaches_and_machines_a_part() {
        let (mut stage, dir) = test_stage("tending");
        let doc = Document::new();
        let ans: Value = serde_json::from_str(
            &stage.convenience_op(
                &doc,
                "wizard",
                &json!({
                    "op": "wizard",
                    "blueprint": "robot_tending",
                    "robot_tpl": "ur10e_tending",
                    "machine_tpl": "cnc_lathe",
                    "cycle": 6.0,
                    "auto_teach": true,
                })
                .to_string(),
            ),
        )
        .unwrap();
        assert_eq!(ans["ok"], true, "{ans}");
        assert!(ans["taught_steps"].as_u64().unwrap_or(0) >= 18, "{ans}");

        let scene = stage.base.clone().unwrap();
        let robot = kynex_model::robots(&scene)[0].root;
        let mut program = stage.posing.program(robot).unwrap().clone();
        program.close = false;
        let mut runner = crate::run::Runner::new(robot, program, &scene, 0.0).unwrap();
        let start = std::time::Instant::now();
        let mut t = 0.0;
        while t < 90.0 && !runner.stopped() {
            let now = start + std::time::Duration::from_secs_f64(t);
            runner.tick(t, now, &mut stage.posing, &mut stage.cell, &scene);
            stage.cell.tick(&scene, t, now);
            t += 0.05;
        }
        assert_eq!(runner.to_json(t)["state"], "done", "{}", runner.to_json(t));
        let cell: Value = serde_json::from_str(&stage.cell.to_json(&scene)).unwrap();
        let finished = cell["parts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["finished"] == true)
            .count();
        assert_eq!(finished, 1, "one machined part should land on outfeed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wizard_serial_amr_parallel_and_role_many_work() {
        let (mut stage, dir) = test_stage("wizards");
        let doc = Document::new();

        for bp in ["serial_line", "parallel_cell", "amr_loop"] {
            let ans: Value = serde_json::from_str(&stage.convenience_op(
                &doc,
                "wizard",
                &json!({ "op": "wizard", "blueprint": bp, "cycle": 5.0, "feed": 5.0 }).to_string(),
            ))
            .unwrap();
            assert_eq!(ans["ok"], true, "{bp}: {ans}");
        }

        // Bulk edit station cycle times via `role_many`.
        let scene = stage.base.as_ref().unwrap().clone();
        let cell: Value = serde_json::from_str(&stage.cell.to_json(&scene)).unwrap();
        let stations: Vec<String> = cell["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "station")
            .filter_map(|c| c["object"].as_str().map(str::to_string))
            .collect();
        assert!(stations.len() >= 5);

        let bulk: Value = serde_json::from_str(
            &stage.convenience_op(
                &doc,
                "role_many",
                &json!({
                    "op": "role_many",
                    "objects": stations,
                    "props": { "cycle": 12.5 },
                })
                .to_string(),
            ),
        )
        .unwrap();
        assert_eq!(bulk["ok"], true, "{bulk}");
        assert_eq!(bulk["updated"].as_u64(), Some(stations.len() as u64));

        let cell_after: Value = serde_json::from_str(&stage.cell.to_json(&scene)).unwrap();
        for c in cell_after["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "station")
        {
            assert_eq!(c["props"]["cycle"].as_f64(), Some(12.5));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
