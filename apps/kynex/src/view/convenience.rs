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
    /// Returns `true` when at least one new `flow_next` edge was created.
    pub(super) fn after_library_op(&mut self, doc: &Document, body: &str, reply: &str) -> bool {
        let Ok(req) = serde_json::from_str::<Value>(body) else {
            return false;
        };
        let Ok(ans) = serde_json::from_str::<Value>(reply) else {
            return false;
        };
        if ans["ok"] != true {
            return false;
        }
        let mut linked = false;
        match req["op"].as_str().unwrap_or("") {
            "place" if req["auto_link"] == true => {
                if let Some([from, to]) = ans["snapped_flow"]
                    .as_array()
                    .and_then(|a| Some([parse_uid(a.first()?)?, parse_uid(a.get(1)?)?]))
                {
                    linked |= self.auto_link_flow(doc, from, to);
                } else if let (Some(from), Some(to)) =
                    (parse_uid(&req["link_from"]), parse_uid(&ans["root"]))
                {
                    linked |= self.auto_link_flow(doc, from, to);
                }
            }
            "move" if req["auto_link"] == true => {
                if let Some([from, to]) = ans["snapped_flow"]
                    .as_array()
                    .and_then(|a| Some([parse_uid(a.first()?)?, parse_uid(a.get(1)?)?]))
                {
                    linked |= self.auto_link_flow(doc, from, to);
                }
            }
            "duplicate" if req["chain_flow"] == true => {
                let (Some(copies), Some(made)) = (req["copies"].as_array(), ans["made"].as_array())
                else {
                    return false;
                };
                if copies.len() != made.len() {
                    return false;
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
                        linked |= self.auto_link_flow(doc, pair[0], pair[1]);
                    }
                }
            }
            _ => {}
        }
        linked
    }

    fn find_item_child_mesh(scene: &Document, root: u64, names: &[&str]) -> Option<u64> {
        scene
            .objects()
            .find(|(_, o)| {
                let u = o.uid.raw();
                same_item_or_uid(u, root)
                    && o.mesh().is_some()
                    && names.iter().any(|n| o.name.eq_ignore_ascii_case(n))
            })
            .map(|(_, o)| o.uid.raw())
    }

    /// Resolves `uid` (an object or equipment root) to a flow component UID,
    /// assigning `conveyor` to `bottle_conveyor`'s `"chain"` mesh or `station`
    /// when the target is an unroled processing machine. Existing `cnc` /
    /// `molder` robot-cell roles are only converted to `station` when
    /// `convert_machines` is explicitly requested (e.g. DES line wizards).
    fn resolve_for_flow(
        &mut self,
        doc: &Document,
        uid: u64,
        as_sender: bool,
        convert_machines: bool,
    ) -> Option<u64> {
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
                                | "infeed"
                                | "outfeed"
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
                "cnc" | "molder" if convert_machines => {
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

        // Check if `uid` belongs to a library item that can become a conveyor or station.
        if let Some(root) = item_root_of(uid) {
            let item = self.library.items().iter().find(|i| i.root_uid() == root)?;
            if STRUCTURE_TEMPLATES.contains(&item.template.as_str()) {
                return None;
            }
            if library::template(&item.template).is_some_and(|t| t.group == "로봇")
                || crate::cell::Cell::robot_for(scene, root).is_some()
            {
                return None;
            }
            if item.template == "bottle_conveyor" {
                let target = Self::find_item_child_mesh(scene, root, &["chain"]).unwrap_or(root);
                let req = json!({
                    "op": "role",
                    "object": target.to_string(),
                    "kind": "conveyor",
                    "props": {},
                });
                let ans: Value =
                    serde_json::from_str(&self.cell.handle(scene, &req.to_string())).ok()?;
                return (ans["ok"] == true).then_some(target);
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
        let Some(from) = self.resolve_for_flow(doc, from_raw, true, false) else {
            return false;
        };
        let Some(to) = self.resolve_for_flow(doc, to_raw, false, false) else {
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
            return false;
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
            let root_uid = item_root_of(raw_uid);
            let is_item_root = root_uid == Some(raw_uid);
            // Only expand to descendants when the caller selected the item root itself
            // (preserving `Alt+click` child-part targeting).
            let existing = comps.and_then(|list| {
                list.iter()
                    .find(|c| parse_uid(&c["object"]) == Some(raw_uid))
                    .or_else(|| {
                        if !is_item_root {
                            return None;
                        }
                        list.iter().find(|c| {
                            parse_uid(&c["object"]).is_some_and(|u| same_item_or_uid(u, raw_uid))
                                && !matches!(
                                    c["kind"].as_str().unwrap_or(""),
                                    "door" | "gripper" | "connector"
                                )
                        })
                    })
            });
            let cur_kind = existing.and_then(|c| c["kind"].as_str()).unwrap_or("");
            let next_kind = match explicit_kind {
                Some("" | "none") => None,
                Some(k) => Some(k),
                None if !cur_kind.is_empty() => Some(cur_kind),
                None => continue,
            };

            // Guard incompatible bulk role assignments.
            if let Some(nk) = next_kind {
                if is_item_root && matches!(nk, "gripper" | "door" | "connector") {
                    continue;
                }
                if crate::cell::Cell::robot_for(scene, raw_uid).is_some()
                    && (is_item_root || nk != "gripper")
                {
                    continue;
                }
                if let Some(r) = root_uid {
                    let tpl = self
                        .library
                        .items()
                        .iter()
                        .find(|i| i.root_uid() == r)
                        .map(|i| i.template.as_str())
                        .unwrap_or("");
                    if STRUCTURE_TEMPLATES.contains(&tpl)
                        && !(tpl == "amr_stop" && nk == "amr_stop")
                    {
                        continue;
                    }
                }
            }

            let target_uid = existing
                .and_then(|c| parse_uid(&c["object"]))
                .or_else(|| {
                    if !is_item_root {
                        return None;
                    }
                    let r = root_uid?;
                    match next_kind? {
                        "conveyor" => Self::find_item_child_mesh(scene, r, &["belt", "chain"]),
                        "infeed" | "outfeed" => Self::find_item_child_mesh(scene, r, &["pallet"]),
                        _ => None,
                    }
                })
                .unwrap_or(raw_uid);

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

        // Resolve gripper TCP on this robot. Always solve IK for the gripper
        // jaw TCP rather than bare wrist flange (`tool0`) so grip/release
        // steps land directly on the workpiece.
        let gripper_uid = comps
            .iter()
            .find(|c| c["kind"] == "gripper" && parse_uid(&c["robot"]) == Some(robot))
            .and_then(|c| parse_uid(&c["object"]))
            .filter(|g| kin.contains(*g));
        let requested_tool = parse_uid(&req["tool"]).filter(|t| kin.contains(*t));
        let active_gripper = requested_tool
            .filter(|t| {
                comps
                    .iter()
                    .any(|c| c["kind"] == "gripper" && parse_uid(&c["object"]) == Some(*t))
            })
            .or(gripper_uid)
            .ok_or("로봇에 그리퍼가 장착되어 있지 않습니다. 먼저 로봇 툴을 그리퍼로 설정하세요")?;
        let tool_uid = active_gripper;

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

        // Injection molders mold parts directly inside the mould without an infeed load step.
        let molder_unload_only = machine_info
            .as_ref()
            .is_some_and(|(_, m_kind, _)| m_kind == "molder");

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
        let pick_at = if molder_unload_only {
            DVec3::ZERO
        } else {
            src_comp
                .and_then(|c| {
                    c["slots"]
                        .as_array()
                        .and_then(|s| s.first())
                        .and_then(vec3_of)
                        .or_else(|| vec3_of(&c["seat"]))
                        .or_else(|| vec3_of(&c["flow"]["at"]))
                })
                .or_else(|| object_top(source_raw))
                .ok_or("공급 설비의 작업 위치를 찾지 못했습니다")?
        };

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

        if !molder_unload_only && same_item_or_uid(src_uid, dst_uid) {
            return Err("공급 설비와 배출 설비는 서로 다른 설비여야 합니다".into());
        }
        if let Some((m_uid, _, _)) = &machine_info {
            if same_item_or_uid(*m_uid, dst_uid)
                || (!molder_unload_only && same_item_or_uid(*m_uid, src_uid))
            {
                return Err("가공 설비는 공급·배출 설비와 다른 설비여야 합니다".into());
            }
        }

        // Ensure an infeed pallet has stock ready so pressing Play immediately works.
        if !molder_unload_only && src_kind == "infeed" {
            let _ = self.cell.handle(
                &scene,
                &json!({ "op": "fill", "object": src_uid.to_string() }).to_string(),
            );
            let _ = self.cell.take_changed();
        }

        let tool_ref = kin
            .tool(tool_uid, DAffine3::IDENTITY)
            .ok_or("툴 프레임을 구성하지 못했습니다")?;
        let base_pos = scene
            .object_by_uid(Uid::from_raw(robot))
            .map(|id| scene.world_transform(id).translation)
            .unwrap_or(DVec3::ZERO);

        let j0_z_sign = (!kin.vars[0].kind.slides())
            .then(|| {
                let id = scene.object_by_uid(Uid::from_raw(kin.vars[0].uid))?;
                let axis = scene
                    .world_transform(id)
                    .matrix3
                    .mul_vec3(DVec3::Z)
                    .normalize_or_zero();
                (axis.z.abs() > 0.9).then_some(axis.z.signum())
            })
            .flatten();

        let src_meta = if matches!(src_kind, "infeed" | "outfeed") {
            Some(("pallet", src_uid))
        } else if scene.object_by_uid(Uid::from_raw(src_uid)).is_some() {
            Some(("frame", src_uid))
        } else {
            None
        };
        let dst_meta = if matches!(dst_kind, "infeed" | "outfeed") {
            Some(("pallet", dst_uid))
        } else if scene.object_by_uid(Uid::from_raw(dst_uid)).is_some() {
            Some(("frame", dst_uid))
        } else {
            None
        };

        let saved_held = self.posing.held_now();
        let r_str = robot.to_string();
        let t_str = tool_uid.to_string();

        let result = (|| -> Result<Value, String> {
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

            let mut missed = 0usize;
            let mut steps_added = 0usize;

            let teach_pt = |posing: &mut crate::pose::Posing,
                            placed: &mut kreate_scene::Changes,
                            at: DVec3,
                            kind: &str,
                            meta: Option<(&str, u64)>|
             -> Result<bool, String> {
                if kind == "joint" {
                    if let Some(sign) = j0_z_sign {
                        let q = posing.positions(&kin, robot);
                        let now_xy = kin.pose(&q, &tool_ref).translation - base_pos;
                        let want_xy = at - base_pos;
                        if now_xy.truncate().length_squared() > 1e-6
                            && want_xy.truncate().length_squared() > 1e-6
                        {
                            let turn = ((want_xy.y.atan2(want_xy.x) - now_xy.y.atan2(now_xy.x)
                                + std::f64::consts::PI)
                                .rem_euclid(std::f64::consts::TAU)
                                - std::f64::consts::PI)
                                * sign;
                            let target_j0 = kin.vars[0].clamp(q[0] + turn);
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
                let mut reached = ik_val["reached"] == true;
                if !reached {
                    let (ik_pos, ch_pos) = posing.handle(
                        &scene,
                        &json!({
                            "op": "ik",
                            "robot": r_str,
                            "tool": t_str,
                            "position": [at.x, at.y, at.z],
                            "rotation": Value::Null,
                            "restarts": 30,
                        })
                        .to_string(),
                    );
                    placed.changed.extend(ch_pos.changed);
                    let pos_val: Value = serde_json::from_str(&ik_pos).unwrap_or_default();
                    reached = pos_val["reached"] == true;
                }

                let step_idx = posing.active_step_count(robot);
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
                if let Some((meta_key, obj_uid)) = meta {
                    let mut edit_req = json!({
                        "op": "edit",
                        "robot": r_str,
                        "index": step_idx,
                    });
                    edit_req[meta_key] = Value::String(obj_uid.to_string());
                    let _ = posing.handle(&scene, &edit_req.to_string());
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
            let g_str = active_gripper.to_string();

            // 1) Pick from source (skipped for injection molder unload-only cycle)
            if !molder_unload_only {
                if src_kind == "conveyor" {
                    add_act(
                        &mut self.posing,
                        json!({ "type": "wait", "machine": src_uid.to_string(), "signal": "part_at_end" }),
                    )?;
                    steps_added += 1;
                }
                for (pt, kind) in [(pick_at + up, "joint"), (pick_at, "linear")] {
                    if !teach_pt(&mut self.posing, &mut self.placed, pt, kind, src_meta)? {
                        missed += 1;
                    }
                    steps_added += 1;
                }
                add_act(
                    &mut self.posing,
                    json!({ "type": "grip", "gripper": g_str }),
                )?;
                steps_added += 1;
                if !teach_pt(
                    &mut self.posing,
                    &mut self.placed,
                    pick_at + up,
                    "linear",
                    src_meta,
                )? {
                    missed += 1;
                }
                steps_added += 1;
            }

            // 2) Optional machine tending (`cnc` load+cycle+unload, or `molder` cycle+unload)
            if let Some((m_uid, m_kind, seat)) = machine_info {
                let m_str = m_uid.to_string();
                let mach_meta = scene
                    .object_by_uid(Uid::from_raw(m_uid))
                    .map(|_| ("frame", m_uid));
                let to_robot = DVec3::new(base_pos.x - seat.x, base_pos.y - seat.y, 0.0);
                let outward = if to_robot.length_squared() > 1e-6 {
                    to_robot.normalize() * 0.55
                } else {
                    DVec3::new(0.0, -0.55, 0.0)
                };
                let stand_clear = seat + outward + up;
                let finished_seat =
                    seat + DVec3::Z * ((crate::cell::FINISHED.1 - crate::cell::RAW.1) * 0.5);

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
                        if !teach_pt(&mut self.posing, &mut self.placed, pt, kind, mach_meta)? {
                            missed += 1;
                        }
                        steps_added += 1;
                    }
                    add_act(
                        &mut self.posing,
                        json!({ "type": "release", "gripper": g_str }),
                    )?;
                    steps_added += 1;
                    for (pt, kind) in [(seat + up, "linear"), (stand_clear, "linear")] {
                        if !teach_pt(&mut self.posing, &mut self.placed, pt, kind, mach_meta)? {
                            missed += 1;
                        }
                        steps_added += 1;
                    }

                    for act in [
                        json!({ "type": "command", "machine": m_str, "command": "clamp" }),
                        json!({ "type": "wait", "machine": m_str, "signal": "clamped" }),
                        json!({ "type": "command", "machine": m_str, "command": "close" }),
                        json!({ "type": "wait", "machine": m_str, "signal": "door_closed" }),
                        json!({ "type": "command", "machine": m_str, "command": "start" }),
                        json!({ "type": "wait", "machine": m_str, "signal": "done" }),
                        json!({ "type": "command", "machine": m_str, "command": "open" }),
                        json!({ "type": "wait", "machine": m_str, "signal": "door_open" }),
                        json!({ "type": "command", "machine": m_str, "command": "unclamp" }),
                        json!({ "type": "wait", "machine": m_str, "signal": "unclamped" }),
                    ] {
                        add_act(&mut self.posing, act)?;
                        steps_added += 1;
                    }

                    for (pt, kind) in [(seat + up, "linear"), (finished_seat, "linear")] {
                        if !teach_pt(&mut self.posing, &mut self.placed, pt, kind, mach_meta)? {
                            missed += 1;
                        }
                        steps_added += 1;
                    }
                    add_act(
                        &mut self.posing,
                        json!({ "type": "grip", "gripper": g_str }),
                    )?;
                    steps_added += 1;
                    for (pt, kind) in [(seat + up, "linear"), (stand_clear, "linear")] {
                        if !teach_pt(&mut self.posing, &mut self.placed, pt, kind, mach_meta)? {
                            missed += 1;
                        }
                        steps_added += 1;
                    }
                } else {
                    // Injection molder: stand clear -> close guard -> mold -> open guard -> pick molded part
                    if !teach_pt(
                        &mut self.posing,
                        &mut self.placed,
                        stand_clear,
                        "joint",
                        mach_meta,
                    )? {
                        missed += 1;
                    }
                    steps_added += 1;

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
                    for (pt, kind) in [(seat + up, "linear"), (finished_seat, "linear")] {
                        if !teach_pt(&mut self.posing, &mut self.placed, pt, kind, mach_meta)? {
                            missed += 1;
                        }
                        steps_added += 1;
                    }
                    add_act(
                        &mut self.posing,
                        json!({ "type": "grip", "gripper": g_str }),
                    )?;
                    steps_added += 1;
                    for (pt, kind) in [(seat + up, "linear"), (stand_clear, "linear")] {
                        if !teach_pt(&mut self.posing, &mut self.placed, pt, kind, mach_meta)? {
                            missed += 1;
                        }
                        steps_added += 1;
                    }
                }
            }

            // 3) Place at target
            for (pt, kind) in [(place_at + up, "joint"), (place_at, "linear")] {
                if !teach_pt(&mut self.posing, &mut self.placed, pt, kind, dst_meta)? {
                    missed += 1;
                }
                steps_added += 1;
            }
            add_act(
                &mut self.posing,
                json!({ "type": "release", "gripper": g_str }),
            )?;
            steps_added += 1;
            if !teach_pt(
                &mut self.posing,
                &mut self.placed,
                place_at + up,
                "linear",
                dst_meta,
            )? {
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
            if matches!(dst_kind, "infeed" | "outfeed")
                && (molder_unload_only || dst_uid != src_uid)
            {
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
                "gripper": active_gripper.to_string(),
            }))
        })();

        // Restore the robot's pre-teaching pose so the arm does not remain stuck at the last taught waypoint.
        let moved = self.posing.hold_again(&scene, saved_held);
        self.placed.changed.extend(moved.changed);
        result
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

    fn item_component(&self, doc: &Document, item_root: u64, kind: &str) -> Option<u64> {
        let scene = self.base.as_ref().unwrap_or(doc);
        let cell: Value = serde_json::from_str(&self.cell.to_json(scene)).ok()?;
        cell["components"].as_array()?.iter().find_map(|comp| {
            let u = parse_uid(&comp["object"])?;
            (same_item_or_uid(u, item_root) && comp["kind"].as_str() == Some(kind)).then_some(u)
        })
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
                let src_comp = self.item_component(doc, src, "source").unwrap_or(src);
                roots.push(src);
                chain.push(src_comp);
                {
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": src_comp.to_string(),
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
                    let st_flow = self.resolve_for_flow(doc, st, true, true).unwrap_or(st);
                    chain.push(st_flow);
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
                let src_comp = self.item_component(doc, src, "source").unwrap_or(src);
                roots.push(src);
                {
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": src_comp.to_string(),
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
                    let st_flow = self.resolve_for_flow(doc, st, true, true).unwrap_or(st);
                    stations.push(st_flow);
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
                    self.auto_link_flow(doc, src_comp, *st);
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
                // For `injection_molder`, raise the tending pedestal to `1.0 m` (matching the
                // `1.31 m` mould height) and use a `1.12 m`-wide press at `[ox + 1.20, oy + 0.20]`
                // so the mould sits at `(ox, oy + 0.76, 1.315)` clear of the pedestal and
                // comfortably within reach of compact tending arms (`LR Mate 200iD/7L`) as well
                // as larger 6-axis robots (`UR10e`, `IRB 1600`, `M1013`).
                let (ped_params, rob_z, mach_pos, mach_params, outf_pos, outf_params) = if is_molder
                {
                    (
                        json!({ "height": 1.0, "size": 0.34 }),
                        1.0,
                        [ox + 1.20, oy + 0.20, 0.0],
                        json!({ "width": 1.12 }),
                        [ox, oy - 0.62, 0.0],
                        json!({ "height": 1.0 }),
                    )
                } else {
                    (
                        json!({}),
                        0.7,
                        [ox, oy + 0.78, 0.0],
                        json!({}),
                        [ox, oy - 0.72, 0.0],
                        json!({}),
                    )
                };
                let ped = self.place_item(doc, "pedestal", [ox, oy, 0.0], 0.0, ped_params)?;
                let rob = self.place_item(doc, robot_tpl, [ox, oy, rob_z], 0.0, json!({}))?;
                let mach = self.place_item(doc, machine_tpl, mach_pos, 0.0, mach_params)?;
                let mut roots = vec![ped, rob, mach];
                let inf = if is_molder {
                    None
                } else {
                    let u = self.place_item(
                        doc,
                        "infeed_station",
                        [ox - 0.72, oy + 0.05, 0.0],
                        0.0,
                        json!({}),
                    )?;
                    roots.push(u);
                    Some(u)
                };
                let outf = self.place_item(doc, "outfeed_station", outf_pos, 0.0, outf_params)?;
                roots.push(outf);

                // Update cycle time on the existing `"machine"` child component rather than
                // creating a duplicate role on the item root `Empty`.
                {
                    let role_kind = if is_molder { "molder" } else { "cnc" };
                    let mach_comp = self.item_component(doc, mach, role_kind).unwrap_or(mach);
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": mach_comp.to_string(),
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
                    let src_for_teach = inf.unwrap_or(mach);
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
                Ok(json!({
                    "ok": true,
                    "blueprint": blueprint,
                    "taught_steps": taught_steps,
                    "roots": roots.iter().map(u64::to_string).collect::<Vec<_>>(),
                }))
            }

            "amr_loop" => {
                let raw_amrs = (req["amrs"].as_u64().unwrap_or(2) as usize).clamp(1, 8);
                let st_count = (req["stations"].as_u64().unwrap_or(2) as usize).clamp(1, 6);
                let mut roots = Vec::new();

                let span = (st_count as f64 + 1.0) * 4.0;
                let src =
                    self.place_item(doc, "flow_source", [ox, oy + 1.6, 0.0], 0.0, json!({}))?;
                let src_comp = self.item_component(doc, src, "source").unwrap_or(src);
                roots.push(src);
                {
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": src_comp.to_string(),
                            "kind": "source",
                            "props": { "feed": feed },
                        })
                        .to_string(),
                    );
                }

                let mut flow_nodes = vec![src_comp];
                let mut top_stops: Vec<(u64, u64)> = Vec::new();
                let s0 = self.place_item(doc, "amr_stop", [ox, oy, 0.0], 0.0, json!({}))?;
                let s0_comp = self.item_component(doc, s0, "amr_stop").unwrap_or(s0);
                roots.push(s0);
                top_stops.push((s0, s0_comp));

                for i in 1..=st_count {
                    let x = ox + i as f64 * 4.0;
                    let st =
                        self.place_item(doc, "flow_station", [x, oy + 1.6, 0.0], 0.0, json!({}))?;
                    let st_comp = self.item_component(doc, st, "station").unwrap_or(st);
                    let stop = self.place_item(doc, "amr_stop", [x, oy, 0.0], 0.0, json!({}))?;
                    let stop_comp = self.item_component(doc, stop, "amr_stop").unwrap_or(stop);
                    roots.push(st);
                    roots.push(stop);
                    flow_nodes.push(st_comp);
                    top_stops.push((stop, stop_comp));
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": st_comp.to_string(),
                            "kind": "station",
                            "props": { "cycle": cycle },
                        })
                        .to_string(),
                    );
                }

                let sink =
                    self.place_item(doc, "flow_sink", [ox + span, oy + 1.6, 0.0], 0.0, json!({}))?;
                let sink_comp = self.item_component(doc, sink, "sink").unwrap_or(sink);
                let s_end =
                    self.place_item(doc, "amr_stop", [ox + span, oy, 0.0], 0.0, json!({}))?;
                let s_end_comp = self.item_component(doc, s_end, "amr_stop").unwrap_or(s_end);
                roots.push(sink);
                roots.push(s_end);
                flow_nodes.push(sink_comp);
                top_stops.push((s_end, s_end_comp));

                // Return leg along `oy - 2.6` with a charging stop in the middle.
                let ret_right =
                    self.place_item(doc, "amr_stop", [ox + span, oy - 2.6, 0.0], 0.0, json!({}))?;
                let ret_right_comp = self
                    .item_component(doc, ret_right, "amr_stop")
                    .unwrap_or(ret_right);
                let charger = self.place_item(
                    doc,
                    "amr_stop",
                    [ox + span * 0.5, oy - 2.6, 0.0],
                    0.0,
                    json!({}),
                )?;
                let charger_comp = self
                    .item_component(doc, charger, "amr_stop")
                    .unwrap_or(charger);
                let ret_left =
                    self.place_item(doc, "amr_stop", [ox, oy - 2.6, 0.0], 0.0, json!({}))?;
                let ret_left_comp = self
                    .item_component(doc, ret_left, "amr_stop")
                    .unwrap_or(ret_left);
                roots.extend([ret_right, charger, ret_left]);

                {
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": charger_comp.to_string(),
                            "kind": "amr_stop",
                            "props": { "charger": 1 },
                        })
                        .to_string(),
                    );
                }

                // Wire closed one-way loop: top left->right, then ret_right -> charger -> ret_left -> s0.
                let mut loop_stops = top_stops;
                loop_stops.extend([
                    (ret_right, ret_right_comp),
                    (charger, charger_comp),
                    (ret_left, ret_left_comp),
                ]);
                for i in 0..loop_stops.len() {
                    let a = loop_stops[i].1;
                    let b = loop_stops[(i + 1) % loop_stops.len()].1;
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

                // Always leave at least one free stop in the one-way ring so
                // AMRs can advance without saturating every node in the loop.
                let amr_count = raw_amrs.min(loop_stops.len().saturating_sub(1).max(1));

                // Place AMRs evenly along unique loop stops with battery enabled.
                for i in 0..amr_count {
                    let stop_idx = (i * loop_stops.len()) / amr_count;
                    let stop_root = loop_stops[stop_idx].0;
                    let pos = self
                        .library
                        .items()
                        .iter()
                        .find(|it| it.root_uid() == stop_root)
                        .map(|it| [it.at.x, it.at.y, 0.0])
                        .unwrap_or([ox, oy - 2.6, 0.0]);
                    let amr = self.place_item(doc, "amr", pos, 0.0, json!({}))?;
                    roots.push(amr);
                    let amr_comp = self.item_component(doc, amr, "amr").unwrap_or(amr);
                    let scene = self.base.as_ref().unwrap_or(doc);
                    let _ = self.cell.handle(
                        scene,
                        &json!({
                            "op": "role",
                            "object": amr_comp.to_string(),
                            "kind": "amr",
                            "props": { "battery": 120.0 },
                        })
                        .to_string(),
                    );
                }

                // Link process flow with AMR carrier (`by: 1`).
                for pair in flow_nodes.windows(2) {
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
        assert!(a1.get("auto_linked").is_none(), "no upstream yet: {a1}");
        // Place second conveyor near the outlet end of the first (`length=2.0`, outlet ~ x=1.05, new center ~ x=2.1).
        let a2: Value = serde_json::from_str(&stage.library_op(
            &doc,
            &json!({"op": "place", "template": "conveyor", "at": [2.12, 0.02, 0.0], "snap": true, "auto_link": true}).to_string(),
        )).unwrap();
        assert_eq!(a2["ok"], true);
        assert!(a2["snapped"].is_string(), "{a2}");
        assert!(a2["snapped_flow"].is_array(), "{a2}");
        assert_eq!(a2["auto_linked"], true, "{a2}");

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

        // Passive auto_link must NEVER convert a CNC lathe's `"cnc"` role into `"station"`.
        let cnc: Value = serde_json::from_str(
            &stage.library_op(
                &doc,
                &json!({
                    "op": "place",
                    "template": "cnc_lathe",
                    "at": [5.0, 0.0, 0.0],
                    "auto_link": true,
                    "link_from": a2["root"],
                })
                .to_string(),
            ),
        )
        .unwrap();
        assert_eq!(cnc["ok"], true);
        assert!(
            cnc.get("auto_linked").is_none(),
            "CNC stays a robot-cell machine: {cnc}"
        );
        let scene = stage.base.as_ref().unwrap_or(&doc);
        let cell: Value = serde_json::from_str(&stage.cell.to_json(scene)).unwrap();
        assert!(
            cell["components"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["kind"] == "cnc"),
            "cnc role preserved: {cell}"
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
        assert_eq!(dup["auto_linked"], true);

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
    fn wizard_robot_tending_machines_multiple_cycles_with_cnc_and_molder() {
        // 1) CNC lathe multi-cycle tending (including explicit `tool: tool0` flange from UI).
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
                    "cycle": 3.0,
                    "auto_teach": true,
                })
                .to_string(),
            ),
        )
        .unwrap();
        assert_eq!(ans["ok"], true, "{ans}");
        assert!(ans["taught_steps"].as_u64().unwrap_or(0) >= 20, "{ans}");

        let scene = stage.base.clone().unwrap();
        // Verify no duplicate `"cnc"` component was created on the root Empty.
        let cell0: Value = serde_json::from_str(&stage.cell.to_json(&scene)).unwrap();
        let cnc_count = cell0["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "cnc")
            .count();
        assert_eq!(cnc_count, 1, "exactly one cnc component: {cell0}");

        // Re-run `auto_teach` passing bare wrist flange `tool0` (as the UI does)
        // and verify gripper TCP is still selected and robot resting pose is preserved.
        let rob_info = &kynex_model::robots(&scene)[0];
        let robot = rob_info.root;
        let flange = rob_info.tool.unwrap();
        let roots: Vec<String> = ans["roots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let re_teach: Value = serde_json::from_str(
            &stage.convenience_op(
                &doc,
                "auto_teach",
                &json!({
                    "op": "auto_teach",
                    "robot": robot.to_string(),
                    "tool": flange.to_string(),
                    "source": roots[3],
                    "machine": roots[2],
                    "target": roots[4],
                    "clear": true,
                    "close": true,
                })
                .to_string(),
            ),
        )
        .unwrap();
        assert_eq!(re_teach["ok"], true, "{re_teach}");
        assert_eq!(
            stage.posing.held_json(),
            json!({}),
            "pose restored after auto_teach"
        );

        // Run cyclic program (`close = true`) across 2 full cycles so pallet advancing (`Next`)
        // picks from Slot 1 on Cycle 2 and places a second finished part on outfeed Slot 1.
        let program = stage.posing.program(robot).unwrap().clone();
        assert!(program.close);
        let mut runner = crate::run::Runner::new(robot, program, &scene, 0.0).unwrap();
        let start = std::time::Instant::now();
        let mut t = 0.0;
        let mut finished = 0usize;
        while t < 160.0 && !runner.stopped() {
            let now = start + std::time::Duration::from_secs_f64(t);
            runner.tick(t, now, &mut stage.posing, &mut stage.cell, &scene);
            stage.cell.tick(&scene, t, now);
            let c: Value = serde_json::from_str(&stage.cell.to_json(&scene)).unwrap();
            finished = c["parts"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p["finished"] == true && p["held"].is_null())
                .count();
            if finished >= 2 {
                break;
            }
            t += 0.05;
        }
        assert!(
            !runner.stopped(),
            "runner must not alarm on cycle 2: {}",
            runner.to_json(t)
        );
        assert!(
            finished >= 2,
            "2 machined parts should land on outfeed slots 0 & 1, got {finished}"
        );
        let _ = std::fs::remove_dir_all(&dir);

        // 2) Injection molder tending with FANUC LR Mate 200iD/7L across 2 molded cycles.
        let (mut m_stage, m_dir) = test_stage("molder-tending");
        let m_ans: Value = serde_json::from_str(
            &m_stage.convenience_op(
                &doc,
                "wizard",
                &json!({
                    "op": "wizard",
                    "blueprint": "robot_tending",
                    "robot_tpl": "lrmate200id7l_tending",
                    "machine_tpl": "injection_molder",
                    "cycle": 2.5,
                    "auto_teach": true,
                })
                .to_string(),
            ),
        )
        .unwrap();
        assert_eq!(m_ans["ok"], true, "{m_ans}");
        assert_eq!(
            m_ans["roots"].as_array().unwrap().len(),
            4,
            "molder wizard skips unused infeed_station: {m_ans}"
        );
        let m_scene = m_stage.base.clone().unwrap();
        let m_robot = kynex_model::robots(&m_scene)[0].root;
        let m_prog = m_stage.posing.program(m_robot).unwrap().clone();
        let mut m_runner = crate::run::Runner::new(m_robot, m_prog, &m_scene, 0.0).unwrap();
        let mut mt = 0.0;
        let mut molded = 0usize;
        while mt < 140.0 && !m_runner.stopped() {
            let now = start + std::time::Duration::from_secs_f64(mt);
            m_runner.tick(mt, now, &mut m_stage.posing, &mut m_stage.cell, &m_scene);
            m_stage.cell.tick(&m_scene, mt, now);
            let c: Value = serde_json::from_str(&m_stage.cell.to_json(&m_scene)).unwrap();
            molded = c["parts"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p["finished"] == true && p["held"].is_null())
                .count();
            if molded >= 2 {
                break;
            }
            mt += 0.05;
        }
        assert!(
            !m_runner.stopped(),
            "molder runner must not alarm: {}",
            m_runner.to_json(mt)
        );
        assert!(
            molded >= 2,
            "2 molded parts should land on outfeed, got {molded}"
        );
        let _ = std::fs::remove_dir_all(&m_dir);
    }

    #[test]
    fn wizard_serial_amr_parallel_and_role_many_work() {
        let (mut stage, dir) = test_stage("wizards");
        let doc = Document::new();

        for bp in ["serial_line", "parallel_cell"] {
            let ans: Value = serde_json::from_str(&stage.convenience_op(
                &doc,
                "wizard",
                &json!({ "op": "wizard", "blueprint": bp, "cycle": 5.0, "feed": 5.0 }).to_string(),
            ))
            .unwrap();
            assert_eq!(ans["ok"], true, "{bp}: {ans}");
        }

        // High-density AMR loop (`stations: 1, amrs: 6` on a 6-stop one-way ring)
        // clamps AMRs to `stops - 1` (`5`) and delivers parts without deadlocking.
        let (mut amr_stage, amr_dir) = test_stage("amr-dense");
        let amr_ans: Value = serde_json::from_str(
            &amr_stage.convenience_op(
                &doc,
                "wizard",
                &json!({
                    "op": "wizard",
                    "blueprint": "amr_loop",
                    "stations": 1,
                    "amrs": 6,
                    "cycle": 3.0,
                    "feed": 4.0,
                })
                .to_string(),
            ),
        )
        .unwrap();
        assert_eq!(amr_ans["ok"], true, "{amr_ans}");
        let amr_scene = amr_stage.base.clone().unwrap();
        let _ = amr_stage
            .cell
            .handle(&amr_scene, r#"{"op":"flow","action":"start"}"#);
        let start = std::time::Instant::now();
        for step in 1..=600 {
            let t = step as f64 * 0.2;
            amr_stage
                .cell
                .tick(&amr_scene, t, start + std::time::Duration::from_secs_f64(t));
        }
        let amr_cell: Value = serde_json::from_str(&amr_stage.cell.to_json(&amr_scene)).unwrap();
        assert!(
            amr_cell["flow"]["problem"].is_null(),
            "dense 1-station AMR loop must not report deadlock: {amr_cell}"
        );
        let delivered = amr_cell["flow"]["sunk"].as_u64().unwrap_or(0);
        assert!(
            delivered >= 2,
            "dense 1-station AMR loop should deliver parts without ring deadlock: {amr_cell}"
        );
        let _ = std::fs::remove_dir_all(&amr_dir);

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
