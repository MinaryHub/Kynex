//! The library: equipment to place in a cell — robots, CNC machines,
//! injection moulding machines, pallet tables, conveyors, AMRs, pedestals,
//! fences — each made from a template for the sizes it is given, as Visual
//! Components' catalogue does. Each template comes with a thumbnail: the
//! piece at its usual size, as triangles, for the page to draw.
//!
//! Placed equipment is KYNEX's own, as the cell's parts are: it is added to
//! the scene KYNEX shows, under identities of its own (see [`EQUIPMENT`]),
//! and kept in the project file. The session's scene is not changed; a
//! cell can be laid out with no Kreate session at all (`kynex view
//! --empty`).
//!
//! Equipment arrives with its roles: a CNC machine is a CNC machine to the
//! cell, a pallet table's plate a pallet, a tending robot's grip points
//! grippers.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use kreate_io::ir::{ImportScene, SourceMetadata};
use kreate_math::{DAffine3, DQuat, DVec3, SceneRgb};
use kreate_scene::robot::RobotPart;
use kreate_scene::{
    Changes, DatablockKind, Document, Material, MaterialId, Object, ObjectData, ObjectId, Uid,
};
use serde_json::{json, Value};

use crate::cell::Kind;

/// The first identity of placed equipment. Kreate numbers a participant's
/// datablocks from `site << 48`; this site is never a participant, nor is
/// the cell's parts' (`0xFFFF`).
pub const EQUIPMENT: u64 = 0xFFFE << 48;

/// Identities each placed item has room for: its objects, meshes and
/// materials each count from its own start.
pub(crate) const PER_ITEM: u64 = 1 << 24;

/// A size a template is made for.
pub struct Param {
    pub key: &'static str,
    pub label: &'static str,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    /// A choice rather than a size: what each number names.
    pub choices: &'static [&'static str],
    /// What it is in: `m` a length (shown in millimetres), or as shown —
    /// `s`, `°`, `개`.
    pub unit: &'static str,
}

/// A kind of equipment.
pub struct Template {
    pub key: &'static str,
    pub name: &'static str,
    pub group: &'static str,
    pub params: &'static [Param],
}

const fn p(key: &'static str, label: &'static str, default: f64, min: f64, max: f64) -> Param {
    Param {
        key,
        label,
        default,
        min,
        max,
        choices: &[],
        unit: "m",
    }
}

/// A parameter that is not a length: in `unit`, shown as it is.
const fn q(
    key: &'static str,
    label: &'static str,
    default: f64,
    min: f64,
    max: f64,
    unit: &'static str,
) -> Param {
    Param {
        key,
        label,
        default,
        min,
        max,
        choices: &[],
        unit,
    }
}

/// A choice among `choices`, by number.
const fn c(
    key: &'static str,
    label: &'static str,
    default: f64,
    choices: &'static [&'static str],
) -> Param {
    Param {
        key,
        label,
        default,
        min: 0.0,
        max: (choices.len() - 1) as f64,
        choices,
        unit: "",
    }
}

/// What a flow piece stands as: a table its parts are set out on, a mark
/// on the floor — where something as big as a car body stands, or one
/// rides into a booth, a jig or onto a line placed over it — or a tool's
/// load port, where an overhead hoist sets a FOUP down; or a jig, a
/// small fixture on a post beside a bench, its top at the bench's height.
const BASES: &[&str] = &["작업대", "바닥 표시", "로드 포트", "지그"];

/// What a rack of shelves is: a pallet rack, or a slide (flow) rack.
const RACKS: &[&str] = &["팔레트 랙", "슬라이드 랙"];

/// What an AMR carries on it besides its load: nothing, or a jointed arm.
const ARMS: &[&str] = &["없음", "다관절 로봇"];

/// The tools a robot can carry on its flange, by number (see [`tool_urdf`]).
pub const TOOLS: &[&str] = &[
    "없음",
    "2지 그리퍼",
    "이중 그리퍼",
    "진공 그리퍼",
    "디버링 스핀들",
    "용접 토치",
];

/// The tool on a robot's flange: none for a bare arm, the dual gripper for
/// one made for tending.
const fn tool(default: usize) -> Param {
    Param {
        key: "tool",
        label: "툴",
        default: default as f64,
        min: 0.0,
        max: (TOOLS.len() - 1) as f64,
        choices: TOOLS,
        unit: "",
    }
}

/// Everything the library holds. Sizes start at the roadmap's
/// industry-typical values (docs/roadmap-vs-visual-components.md §4).
pub const TEMPLATES: &[Template] = &[
    Template {
        key: "ur10e_tending",
        name: "UR10e",
        group: "로봇",
        params: &[tool(2)],
    },
    Template {
        key: "ur5e",
        name: "UR5e",
        group: "로봇",
        params: &[tool(0)],
    },
    Template {
        key: "ur3e",
        name: "UR3e",
        group: "로봇",
        params: &[tool(0)],
    },
    Template {
        key: "ur16e",
        name: "UR16e",
        group: "로봇",
        params: &[tool(0)],
    },
    Template {
        key: "glass_robot",
        name: "유리 이송 로봇 (대형)",
        group: "로봇",
        params: &[],
    },
    Template {
        key: "irb1600_tending",
        name: "ABB IRB 1600",
        group: "로봇",
        params: &[tool(2)],
    },
    Template {
        key: "irb1600_track",
        name: "ABB IRB 1600 + 주행 트랙",
        group: "로봇",
        params: &[tool(2)],
    },
    Template {
        key: "m1013_tending",
        name: "Doosan M1013",
        group: "로봇",
        params: &[tool(2)],
    },
    Template {
        key: "lrmate200id7l_tending",
        name: "FANUC LR Mate 200iD/7L",
        group: "로봇",
        params: &[tool(2)],
    },
    Template {
        key: "cnc_lathe",
        name: "CNC 선반",
        group: "공작기계",
        params: &[
            p("width", "폭", 1.8, 1.0, 4.0),
            p("depth", "깊이", 1.6, 1.0, 4.0),
            p("height", "높이", 1.9, 1.2, 3.0),
            p("opening", "문 폭", 0.6, 0.3, 1.5),
        ],
    },
    Template {
        key: "cnc_vmc",
        name: "CNC 머시닝센터 (수직형)",
        group: "공작기계",
        // A vertical machining centre of the 800 mm-travel class.
        params: &[
            p("width", "폭", 2.4, 1.5, 4.0),
            p("depth", "깊이", 2.3, 1.5, 4.0),
            p("height", "높이", 2.6, 2.0, 3.5),
            p("opening", "문 폭", 0.9, 0.5, 1.8),
        ],
    },
    Template {
        key: "metal_3d_printer",
        name: "3D 메탈 프린터",
        group: "공작기계",
        // Industrial LPBF/DMLS metal additive manufacturing system.
        params: &[
            p("width", "폭", 2.5, 1.4, 4.0),
            p("depth", "깊이", 1.4, 1.0, 3.0),
            p("height", "높이", 2.3, 1.8, 3.2),
        ],
    },
    Template {
        key: "laser_cutter",
        name: "대형 레이저 컷팅기",
        group: "공작기계",
        // Enclosed industrial fiber laser cutting system with dual shuttle table.
        params: &[
            p("length", "길이", 9.5, 5.0, 16.0),
            p("width", "폭", 3.2, 2.0, 5.5),
            p("height", "높이", 2.3, 1.8, 3.2),
        ],
    },
    Template {
        key: "injection_molder",
        name: "사출 성형기",
        group: "성형기",
        // A 150 t machine: some 5 m long, 1.5 m wide, 2 m to its hopper.
        params: &[
            p("length", "길이", 5.0, 3.0, 9.0),
            p("width", "폭", 1.5, 1.0, 2.5),
            p("height", "높이", 2.0, 1.5, 3.0),
        ],
    },
    Template {
        key: "infeed_station",
        name: "투입 팔레트 테이블",
        group: "주변 장치",
        params: &[
            p("height", "높이", 0.77, 0.3, 1.5),
            p("plate_w", "판 폭", 0.55, 0.2, 2.0),
            p("plate_d", "판 깊이", 0.45, 0.2, 2.0),
        ],
    },
    Template {
        key: "outfeed_station",
        name: "배출 팔레트 테이블",
        group: "주변 장치",
        params: &[
            p("height", "높이", 0.77, 0.3, 1.5),
            p("plate_w", "판 폭", 0.55, 0.2, 2.0),
            p("plate_d", "판 깊이", 0.45, 0.2, 2.0),
        ],
    },
    Template {
        key: "conveyor",
        name: "벨트 컨베이어",
        group: "물류",
        params: &[
            p("length", "길이", 2.0, 0.5, 12.0),
            p("width", "벨트 폭", 0.5, 0.2, 1.5),
            p("height", "높이", 0.8, 0.3, 1.5),
        ],
    },
    Template {
        key: "corner_conveyor",
        name: "코너형 컨베이어",
        group: "물류",
        params: &[
            p("radius", "회전 반경", 0.8, 0.4, 3.0),
            p("width", "벨트 폭", 0.5, 0.2, 1.5),
            p("height", "높이", 0.8, 0.3, 1.5),
        ],
    },
    Template {
        key: "amr",
        name: "AMR (자율 이동 로봇)",
        group: "물류",
        // A 250 kg-class mobile base; or a mobile manipulator, a jointed
        // arm on its front that loads and unloads it.
        params: &[
            p("length", "길이", 0.9, 0.5, 2.0),
            p("width", "폭", 0.6, 0.4, 1.5),
            p("height", "높이", 0.35, 0.2, 0.8),
            c("arm", "로봇 팔", 0.0, ARMS),
        ],
    },
    Template {
        key: "positioner",
        name: "포지셔너 (턴테이블)",
        group: "주변 장치",
        // A two-station turntable: parts loaded on one side while the
        // robot works on the other.
        params: &[
            p("diameter", "지름", 1.2, 0.5, 2.5),
            p("height", "높이", 0.8, 0.4, 1.2),
        ],
    },
    Template {
        key: "flow_source",
        name: "소재 공급",
        group: "공정 흐름",
        params: &[
            q("feed", "공급 간격", 30.0, 1.0, 3600.0, "s"),
            c("look", "부품 모양", 0.0, crate::cell::LOOKS),
            c("base", "형태", 0.0, BASES),
        ],
    },
    Template {
        key: "flow_station",
        name: "공정 스테이션",
        group: "공정 흐름",
        // A workbench: one part in, a cycle, one out — more for an assembly
        // or a disassembly.
        params: &[
            q("cycle", "처리 시간", 45.0, 1.0, 36000.0, "s"),
            q("takes", "투입 수", 1.0, 1.0, 100.0, "개"),
            q("makes", "배출 수", 1.0, 1.0, 20.0, "개"),
            c("look", "부품 모양", 0.0, crate::cell::LOOKS),
            c("base", "형태", 0.0, BASES),
        ],
    },
    Template {
        key: "flow_buffer",
        name: "버퍼",
        group: "공정 흐름",
        params: &[
            q("capacity", "용량", 10.0, 1.0, 1000.0, "개"),
            c("base", "형태", 0.0, BASES),
        ],
    },
    Template {
        key: "flow_rack",
        name: "랙 창고",
        group: "공정 흐름",
        // A pallet rack of shelves, parts kept on them level by level; or a
        // slide rack, its shelves roller lanes that run down to its front.
        params: &[
            q("levels", "단 수", 3.0, 1.0, 8.0, "단"),
            q("capacity", "용량", 30.0, 1.0, 1000.0, "개"),
            c("style", "랙 형태", 0.0, RACKS),
            p("width", "폭", 1.2, 0.8, 3.0),
        ],
    },
    Template {
        key: "flow_sink",
        name: "배출",
        group: "공정 흐름",
        params: &[c("base", "형태", 0.0, BASES)],
    },
    Template {
        key: "operator",
        name: "작업자",
        group: "공정 흐름",
        params: &[q("speed", "걷는 속도", 1.2, 0.2, 3.0, "m/s")],
    },
    Template {
        key: "photo_sensor",
        name: "포토센서",
        group: "센서·동작축",
        // A through-beam across a conveyor, at a part's height over it.
        params: &[
            p("height", "빔 높이", 0.83, 0.1, 2.0),
            p("range", "빔 길이", 0.6, 0.05, 5.0),
        ],
    },
    Template {
        key: "stopper",
        name: "스토퍼",
        group: "센서·동작축",
        // A pin that rises through a belt to hold the parts behind it.
        params: &[
            p("height", "벨트 높이", 0.8, 0.3, 1.5),
            p("stroke", "행정", 0.04, 0.01, 0.2),
            q("time", "동작 시간", 0.3, 0.05, 10.0, "s"),
        ],
    },
    Template {
        key: "lifter",
        name: "리프터",
        group: "센서·동작축",
        // A table that lifts the parts on it from one level to another.
        params: &[
            p("height", "테이블 높이", 0.8, 0.2, 1.5),
            p("size", "테이블 크기", 0.5, 0.2, 1.5),
            p("stroke", "행정", 0.3, 0.02, 1.5),
            q("time", "동작 시간", 2.0, 0.1, 30.0, "s"),
        ],
    },
    Template {
        key: "linear_axis",
        name: "직선축 (셔틀)",
        group: "센서·동작축",
        // A carriage on a rail, carrying the parts on it along X.
        params: &[
            p("length", "레일 길이", 1.2, 0.3, 6.0),
            p("height", "캐리지 높이", 0.8, 0.2, 1.5),
            p("stroke", "행정", 0.8, 0.05, 5.5),
            q("time", "동작 시간", 2.0, 0.1, 30.0, "s"),
        ],
    },
    Template {
        key: "rotary_axis",
        name: "회전축 (인덱스 테이블)",
        group: "센서·동작축",
        params: &[
            p("diameter", "지름", 0.6, 0.2, 2.0),
            p("height", "높이", 0.8, 0.2, 1.5),
            q("angle", "회전 각도", 180.0, -360.0, 360.0, "°"),
            q("time", "동작 시간", 1.5, 0.1, 30.0, "s"),
        ],
    },
    Template {
        key: "amr_stop",
        name: "AMR 정지 위치",
        group: "물류",
        // The AMR's own footprint, to see where it will stand.
        params: &[
            p("length", "길이", 0.9, 0.5, 2.0),
            p("width", "폭", 0.6, 0.4, 1.5),
        ],
    },
    Template {
        key: "pedestal",
        name: "로봇 받침대",
        group: "주변 장치",
        params: &[
            p("height", "높이", 0.7, 0.1, 2.0),
            p("size", "폭", 0.4, 0.2, 1.5),
        ],
    },
    Template {
        key: "fence",
        name: "안전 펜스",
        group: "안전",
        params: &[
            p("length", "길이", 3.8, 1.0, 20.0),
            p("width", "폭", 3.8, 1.0, 20.0),
            p("height", "높이", 2.0, 1.0, 3.0),
        ],
    },
    Template {
        key: "guard_rail",
        name: "보호 가드레일",
        group: "안전",
        params: &[p("length", "길이", 4.0, 1.0, 30.0)],
    },
    // The factory around the cell (`interior`).
    Template {
        key: "factory_wall",
        name: "공장 벽체 (샌드위치 패널)",
        group: "공장 내부",
        params: &[
            p("length", "길이", 12.0, 1.0, 60.0),
            p("height", "높이", 7.0, 2.5, 15.0),
            c("windows", "창", 1.0, interior::WINDOWS),
        ],
    },
    Template {
        key: "factory_column",
        name: "H형강 기둥",
        group: "공장 내부",
        params: &[
            p("height", "높이", 8.0, 3.0, 20.0),
            p("size", "단면", 0.4, 0.2, 1.0),
        ],
    },
    Template {
        key: "floor_zone",
        name: "바닥 구역 표시",
        group: "공장 내부",
        params: &[
            p("length", "길이", 8.0, 0.5, 100.0),
            p("width", "폭", 3.0, 0.5, 50.0),
            p("line", "선 폭", 0.1, 0.03, 0.3),
            c("kind", "구역", 0.0, interior::ZONES),
        ],
    },
    Template {
        key: "overhead_crane",
        name: "천장 크레인",
        group: "공장 내부",
        // A double-girder bridge crane of a 10 t class.
        params: &[
            p("span", "스팬", 12.0, 4.0, 30.0),
            p("length", "주행 길이", 18.0, 4.0, 80.0),
            p("height", "레일 높이", 7.0, 4.0, 15.0),
        ],
    },
    Template {
        key: "ceiling_light",
        name: "천장 조명 (하이베이)",
        group: "공장 내부",
        params: &[
            q("count", "개수", 4.0, 1.0, 30.0, "개"),
            p("spacing", "간격", 4.0, 1.0, 12.0),
            p("height", "높이", 7.0, 3.0, 15.0),
        ],
    },
    Template {
        key: "roll_door",
        name: "셔터 도어",
        group: "공장 내부",
        params: &[
            p("width", "폭", 4.0, 2.0, 10.0),
            p("height", "높이", 4.5, 2.0, 8.0),
        ],
    },
    Template {
        key: "pipe_rack",
        name: "천장 배관",
        group: "공장 내부",
        params: &[
            p("length", "길이", 12.0, 2.0, 60.0),
            p("height", "높이", 5.0, 2.5, 12.0),
        ],
    },
    // Equipment of the shop floor besides robots and machines (`interior`).
    Template {
        key: "forklift",
        name: "지게차",
        group: "산업 장비",
        // A 2.5 t counterbalance truck.
        params: &[p("fork_height", "포크 높이", 0.1, 0.0, 1.9)],
    },
    Template {
        key: "pallet_rack",
        name: "파렛트 랙",
        group: "산업 장비",
        params: &[
            q("bays", "칸 수", 3.0, 1.0, 12.0, "칸"),
            q("levels", "단 수", 4.0, 1.0, 8.0, "단"),
            c("load", "적재", 1.0, interior::LOADS),
        ],
    },
    Template {
        key: "pallet_load",
        name: "파렛트 (박스 적재)",
        group: "산업 장비",
        params: &[q("layers", "단 수", 3.0, 1.0, 6.0, "단")],
    },
    Template {
        key: "drum_pallet",
        name: "드럼통 (파렛트)",
        group: "산업 장비",
        params: &[],
    },
    Template {
        key: "workbench",
        name: "작업대",
        group: "산업 장비",
        params: &[p("length", "길이", 1.8, 1.0, 3.0)],
    },
    Template {
        key: "tool_cabinet",
        name: "공구 캐비닛",
        group: "산업 장비",
        params: &[],
    },
    Template {
        key: "press",
        name: "프레스",
        group: "산업 장비",
        // A straight-side mechanical press of some 200 t.
        params: &[
            p("height", "높이", 3.6, 2.5, 6.0),
            p("width", "폭", 2.0, 1.2, 4.0),
        ],
    },
    Template {
        key: "air_compressor",
        name: "공기 압축기",
        group: "산업 장비",
        params: &[],
    },
    Template {
        key: "control_panel",
        name: "제어반",
        group: "산업 장비",
        params: &[
            p("width", "폭", 1.2, 0.6, 3.0),
            p("height", "높이", 2.0, 1.2, 2.4),
        ],
    },
    Template {
        key: "dust_collector",
        name: "집진기",
        group: "산업 장비",
        params: &[],
    },
    Template {
        key: "welding_machine",
        name: "용접기",
        group: "산업 장비",
        params: &[],
    },
    // A display fab's equipment (`display`).
    Template {
        key: "cluster_tool",
        name: "클러스터 장비 (증착·식각)",
        group: "디스플레이 공장",
        params: &[
            q("chambers", "챔버 수", 5.0, 2.0, 6.0, "개"),
            c("process", "공정", 0.0, display::PROCESSES),
        ],
    },
    Template {
        key: "track_tool",
        name: "트랙 (코터·현상기)",
        group: "디스플레이 공장",
        params: &[p("length", "길이", 14.0, 6.0, 30.0)],
    },
    Template {
        key: "exposure_tool",
        name: "노광기",
        group: "디스플레이 공장",
        params: &[],
    },
    Template {
        key: "wet_station",
        name: "습식 장비 (세정·식각·박리)",
        group: "디스플레이 공장",
        params: &[p("length", "길이", 12.0, 4.0, 30.0)],
    },
    Template {
        key: "stocker",
        name: "카세트 스토커",
        group: "디스플레이 공장",
        params: &[
            p("length", "길이", 10.0, 4.0, 40.0),
            p("height", "높이", 6.0, 3.0, 12.0),
        ],
    },
    Template {
        key: "inspection_tool",
        name: "검사 장비 (AOI·어레이 검사)",
        group: "디스플레이 공장",
        params: &[],
    },
    Template {
        key: "crane_rail",
        name: "스토커 크레인 레일",
        group: "디스플레이 공장",
        params: &[p("length", "길이", 40.0, 6.0, 200.0)],
    },
    Template {
        key: "oht_rail",
        name: "천장 반송 레일 (OHT)",
        group: "디스플레이 공장",
        params: &[
            p("length", "길이", 30.0, 6.0, 150.0),
            p("width", "폭", 8.0, 2.0, 40.0),
            p("height", "높이", 5.0, 3.0, 10.0),
        ],
    },
    // A semiconductor fab's own equipment (`semiconductor`): its deposition,
    // etch, photo and wet tools, stockers and hoist rail are the display
    // fab's.
    Template {
        key: "vertical_furnace",
        name: "종형 확산로 (산화·확산)",
        group: "반도체 공장",
        params: &[],
    },
    Template {
        key: "ion_implanter",
        name: "이온 주입기",
        group: "반도체 공장",
        params: &[],
    },
    Template {
        key: "cmp_tool",
        name: "CMP 연마기",
        group: "반도체 공장",
        params: &[],
    },
    Template {
        key: "wafer_prober",
        name: "웨이퍼 프로버 (EDS)",
        group: "반도체 공장",
        params: &[],
    },
    Template {
        key: "dicing_saw",
        name: "다이싱 쏘",
        group: "반도체 공장",
        params: &[],
    },
    Template {
        key: "bonder",
        name: "본더 (다이·와이어)",
        group: "반도체 공장",
        params: &[c("bond", "본딩", 0.0, semiconductor::BONDS)],
    },
    Template {
        key: "mold_press",
        name: "몰딩 프레스",
        group: "반도체 공장",
        params: &[],
    },
    Template {
        key: "test_handler",
        name: "테스트 핸들러",
        group: "반도체 공장",
        params: &[],
    },
    // A car plant's own equipment (`automotive`).
    Template {
        key: "car_body",
        name: "자동차 차체",
        group: "자동차 공장",
        params: &[
            c("stage", "단계", 2.0, automotive::STAGES),
            c("colour", "색상", 0.0, automotive::COLOURS),
        ],
    },
    Template {
        key: "welding_jig",
        name: "차체 용접 지그",
        group: "자동차 공장",
        params: &[],
    },
    Template {
        key: "paint_booth",
        name: "도장 부스",
        group: "자동차 공장",
        params: &[p("length", "길이", 16.0, 8.0, 40.0)],
    },
    Template {
        key: "curing_oven",
        name: "도장 건조로",
        group: "자동차 공장",
        params: &[p("length", "길이", 18.0, 6.0, 60.0)],
    },
    Template {
        key: "assembly_line",
        name: "의장 라인 (슬랫 컨베이어)",
        group: "자동차 공장",
        params: &[p("length", "길이", 24.0, 6.0, 100.0)],
    },
    Template {
        key: "light_tunnel",
        name: "검사 라이트 터널",
        group: "자동차 공장",
        params: &[p("length", "길이", 6.0, 3.0, 12.0)],
    },
    // An oil refinery's equipment (`refinery`).
    Template {
        key: "storage_tank",
        name: "저장 탱크 (부상 지붕)",
        group: "정유 공장",
        params: &[
            p("diameter", "지름", 30.0, 5.0, 80.0),
            p("height", "높이", 15.0, 4.0, 30.0),
        ],
    },
    Template {
        key: "distillation_column",
        name: "증류탑",
        group: "정유 공장",
        params: &[
            p("diameter", "지름", 5.0, 1.0, 12.0),
            p("height", "높이", 45.0, 10.0, 90.0),
        ],
    },
    Template {
        key: "fired_heater",
        name: "가열로",
        group: "정유 공장",
        params: &[
            p("length", "길이", 18.0, 5.0, 40.0),
            p("width", "폭", 9.0, 4.0, 20.0),
            p("height", "높이", 16.0, 6.0, 40.0),
        ],
    },
    Template {
        key: "reactor",
        name: "반응기",
        group: "정유 공장",
        params: &[
            p("diameter", "지름", 4.0, 1.0, 10.0),
            p("height", "높이", 18.0, 4.0, 50.0),
        ],
    },
    Template {
        key: "horizontal_vessel",
        name: "수평 압력 용기 (탈염기·드럼)",
        group: "정유 공장",
        params: &[
            p("diameter", "지름", 3.5, 1.0, 8.0),
            p("length", "길이", 16.0, 3.0, 40.0),
        ],
    },
    Template {
        key: "fcc_unit",
        name: "유동 접촉 분해 (FCC) 장치",
        group: "정유 공장",
        params: &[],
    },
    Template {
        key: "air_cooler",
        name: "공랭식 냉각기",
        group: "정유 공장",
        params: &[
            p("length", "길이", 24.0, 6.0, 80.0),
            p("width", "폭", 8.0, 3.0, 20.0),
            p("height", "높이", 9.0, 4.0, 20.0),
        ],
    },
    Template {
        key: "lpg_sphere",
        name: "구형 저장 탱크 (LPG)",
        group: "정유 공장",
        params: &[p("diameter", "지름", 16.0, 5.0, 30.0)],
    },
    Template {
        key: "flare_stack",
        name: "플레어 스택",
        group: "정유 공장",
        params: &[p("height", "높이", 80.0, 20.0, 150.0)],
    },
    Template {
        key: "control_room",
        name: "중앙 제어실",
        group: "정유 공장",
        params: &[
            p("length", "길이", 30.0, 5.0, 80.0),
            p("width", "폭", 15.0, 4.0, 40.0),
            p("height", "높이", 6.0, 3.0, 15.0),
        ],
    },
    // A block line's mock-up machine (`blocks`).
    Template {
        key: "mock_machine",
        name: "목업 장비",
        group: "주변 장치",
        params: &[c("band", "색상", 0.0, blocks::BANDS)],
    },
    Template {
        key: "vision_inspector",
        name: "비전 검사기",
        group: "주변 장치",
        params: &[],
    },
    // A beverage plant's own equipment (`beverage`).
    Template {
        key: "blow_molder",
        name: "블로 성형기",
        group: "음료 공장",
        params: &[],
    },
    Template {
        key: "filler_capper",
        name: "세척·충전·캡핑 모노블록",
        group: "음료 공장",
        params: &[],
    },
    Template {
        key: "bottle_inspector",
        name: "액면·캡 검사기",
        group: "음료 공장",
        params: &[],
    },
    Template {
        key: "labeler",
        name: "라벨러",
        group: "음료 공장",
        params: &[],
    },
    Template {
        key: "shrink_wrapper",
        name: "수축 포장기",
        group: "음료 공장",
        params: &[p("length", "길이", 8.0, 5.0, 16.0)],
    },
    Template {
        key: "palletizer",
        name: "팔레타이저",
        group: "음료 공장",
        params: &[],
    },
    Template {
        key: "stretch_wrapper",
        name: "팔레트 랩핑기",
        group: "음료 공장",
        params: &[],
    },
    Template {
        key: "process_tank",
        name: "공정 탱크 (시럽·조합·CIP)",
        group: "음료 공장",
        params: &[
            p("diameter", "지름", 2.0, 0.5, 5.0),
            p("height", "높이", 3.5, 1.0, 10.0),
        ],
    },
    Template {
        key: "bottle_conveyor",
        name: "병 컨베이어",
        group: "음료 공장",
        params: &[
            p("length", "길이", 6.0, 0.5, 60.0),
            p("height", "높이", 1.1, 0.3, 2.0),
        ],
    },
];

/// Templates that hang, or stand where they are put, not set down on what
/// is below them: a lamp, a crane, a rail overhead.
const HUNG: &[&str] = &["ceiling_light", "overhead_crane", "crane_rail", "oht_rail"];

pub fn template(key: &str) -> Option<&'static Template> {
    TEMPLATES.iter().find(|t| t.key == key)
}

/// Equipment of the user's own, saved from the scene: its objects, parents
/// first, each where it stands from the equipment's origin (on the floor,
/// under where it stood, turned as it was), with its shape and colour if it
/// has one, and its role in the cell if it had one.
#[derive(Clone, Debug, PartialEq)]
pub struct Custom {
    pub key: String,
    pub name: String,
    nodes: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
struct Node {
    name: String,
    parent: Option<usize>,
    /// From the equipment's origin.
    at: DAffine3,
    shape: Option<Shape>,
    role: Option<(Kind, Value)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Shape {
    positions: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    colour: [f32; 3],
}

impl Custom {
    fn to_json(&self) -> Value {
        use base64::Engine;
        let b64 = &base64::engine::general_purpose::STANDARD;
        json!({
            "key": self.key,
            "name": self.name,
            "nodes": self.nodes.iter().map(|n| json!({
                "name": n.name,
                "parent": n.parent,
                "at": n.at.to_cols_array(),
                "shape": n.shape.as_ref().map(|s| {
                    let mut p_bytes = Vec::with_capacity(s.positions.len() * 12);
                    for p in &s.positions {
                        for f in p {
                            p_bytes.extend_from_slice(&f.to_le_bytes());
                        }
                    }
                    let mut t_bytes = Vec::with_capacity(s.triangles.len() * 12);
                    for t in &s.triangles {
                        for idx in t {
                            t_bytes.extend_from_slice(&idx.to_le_bytes());
                        }
                    }
                    json!({
                        "pb": b64.encode(p_bytes),
                        "tb": b64.encode(t_bytes),
                        "c": s.colour,
                    })
                }),
                "role": n.role.as_ref().map(|(k, props)| json!({"kind": k.tag(), "props": props})),
            })).collect::<Vec<_>>(),
        })
    }

    fn of_json(v: &Value) -> Option<Self> {
        use base64::Engine;
        let b64 = &base64::engine::general_purpose::STANDARD;
        let nodes = v["nodes"]
            .as_array()?
            .iter()
            .map(|n| {
                let at: Vec<f64> = n["at"]
                    .as_array()?
                    .iter()
                    .filter_map(Value::as_f64)
                    .collect();
                let shape = match &n["shape"] {
                    Value::Null => None,
                    s => {
                        let positions: Vec<[f32; 3]> = if let Some(pb) = s["pb"].as_str() {
                            let raw = b64.decode(pb).ok()?;
                            let (chunks, rem) = raw.as_chunks::<12>();
                            if !rem.is_empty() {
                                return None;
                            }
                            chunks
                                .iter()
                                .map(|c| {
                                    [
                                        f32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                                        f32::from_le_bytes([c[4], c[5], c[6], c[7]]),
                                        f32::from_le_bytes([c[8], c[9], c[10], c[11]]),
                                    ]
                                })
                                .collect()
                        } else {
                            let floats: Vec<f32> = s["p"]
                                .as_array()?
                                .iter()
                                .filter_map(|x| Some(x.as_f64()? as f32))
                                .collect();
                            floats.as_chunks::<3>().0.to_vec()
                        };
                        let triangles: Vec<[u32; 3]> = if let Some(tb) = s["tb"].as_str() {
                            let raw = b64.decode(tb).ok()?;
                            let (chunks, rem) = raw.as_chunks::<12>();
                            if !rem.is_empty() {
                                return None;
                            }
                            chunks
                                .iter()
                                .map(|c| {
                                    [
                                        u32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                                        u32::from_le_bytes([c[4], c[5], c[6], c[7]]),
                                        u32::from_le_bytes([c[8], c[9], c[10], c[11]]),
                                    ]
                                })
                                .collect()
                        } else {
                            let ints: Vec<u32> = s["t"]
                                .as_array()?
                                .iter()
                                .filter_map(|x| Some(x.as_u64()? as u32))
                                .collect();
                            ints.as_chunks::<3>().0.to_vec()
                        };
                        let c: Vec<f32> = s["c"]
                            .as_array()?
                            .iter()
                            .filter_map(|x| Some(x.as_f64()? as f32))
                            .collect();
                        Some(Shape {
                            positions,
                            triangles,
                            colour: [*c.first()?, *c.get(1)?, *c.get(2)?],
                        })
                    }
                };
                let role = match &n["role"] {
                    Value::Null => None,
                    r => Some((Kind::of(r["kind"].as_str()?)?, r["props"].clone())),
                };
                Some(Node {
                    name: n["name"].as_str()?.to_string(),
                    parent: n["parent"].as_u64().map(|p| p as usize),
                    at: DAffine3::from_cols_array(&at.try_into().ok()?),
                    shape,
                    role,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            key: v["key"].as_str()?.to_string(),
            name: v["name"].as_str()?.to_string(),
            nodes,
        })
    }

    fn build(&self) -> Built {
        let mut doc = Document::new();
        let mut ids: Vec<ObjectId> = Vec::with_capacity(self.nodes.len());
        let mut roles = Vec::new();
        let mut props = Vec::new();
        let mut colours: Vec<([f32; 3], MaterialId)> = Vec::new();
        for n in &self.nodes {
            let id = match &n.shape {
                Some(s) => {
                    let positions = s
                        .positions
                        .iter()
                        .map(|p| kreate_math::Vec3::from_array(*p))
                        .collect();
                    let faces: Vec<Vec<u32>> = s.triangles.iter().map(|t| t.to_vec()).collect();
                    let id = doc.add_mesh_object(
                        &n.name,
                        kreate_mesh::MeshData::from_faces(positions, &faces),
                    );
                    let colour = match colours.iter().find(|(c, _)| *c == s.colour) {
                        Some((_, m)) => *m,
                        None => {
                            let m = doc.add_material(Material {
                                name: format!("custom {}", colours.len()),
                                base_color: SceneRgb::new(s.colour[0], s.colour[1], s.colour[2]),
                                ..Material::default()
                            });
                            colours.push((s.colour, m));
                            m
                        }
                    };
                    paint(&mut doc, id, colour);
                    id
                }
                None => doc.add_object(Object::new(n.name.clone(), ObjectData::Empty)),
            };
            let (scale, rotation, translation) = n.at.to_scale_rotation_translation();
            let o = doc.object_mut(id).unwrap();
            o.transform.translation = translation;
            o.transform.rotation = rotation;
            o.transform.scale = scale;
            // Where it stands is kept: set_parent keeps the world transform.
            if let Some(p) = n.parent.and_then(|p| ids.get(p).copied()) {
                let _ = doc.set_parent(id, Some(p));
            }
            if let Some((kind, v)) = &n.role {
                roles.push((id, *kind));
                props.push((id, v.clone()));
            }
            ids.push(id);
        }
        let order = doc.hierarchy().into_iter().map(|(id, _)| id).collect();
        Built {
            doc,
            order,
            roles,
            root_link: None,
            props,
        }
    }
}

/// A placed piece of equipment.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u64,
    pub template: String,
    /// Its name in the scene: the template's, numbered.
    pub name: String,
    pub params: BTreeMap<String, f64>,
    /// Where its origin stands, and its turn about Z, radians.
    pub at: DVec3,
    pub yaw: f64,
    /// Tilted about X, then Y (before its turn about Z), radians: a robot
    /// on a wall or upside down under a gantry. Mostly none.
    pub roll: f64,
    pub pitch: f64,
    /// Kept where it is: not moved, sized or removed until unlocked.
    pub locked: bool,
    /// What it costs to buy and install, ten thousand won (만원).
    pub price: f64,
}

impl Item {
    fn param(&self, key: &str) -> f64 {
        let t = template(&self.template);
        let spec = t.and_then(|t| t.params.iter().find(|p| p.key == key));
        let v = self
            .params
            .get(key)
            .copied()
            .or(spec.map(|p| p.default))
            .unwrap_or(0.0);
        spec.map_or(v, |p| v.clamp(p.min, p.max))
    }

    /// How it is turned: tilted about X, then Y, then turned about Z.
    fn turn(&self) -> DQuat {
        DQuat::from_euler(
            kreate_math::glam::EulerRot::ZYX,
            self.yaw,
            self.pitch,
            self.roll,
        )
    }

    /// Whether it stands upright, as connection points need.
    fn upright(&self) -> bool {
        self.roll == 0.0 && self.pitch == 0.0
    }

    pub(crate) fn root_uid(&self) -> u64 {
        EQUIPMENT + self.id * PER_ITEM
    }
}

// --- connection points ------------------------------------------------------

/// What a connection point takes: a robot's foot stands on a mount; a
/// conveyor's end feeds another's start.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Plug {
    /// Where a robot stands: a pedestal's top, an AMR's.
    Mount,
    /// A robot's foot: its base.
    Foot,
    /// A conveyor's start, and its end.
    BeltIn,
    BeltOut,
}

impl Plug {
    fn fits(self, other: Plug) -> bool {
        matches!(
            (self, other),
            (Plug::Foot, Plug::Mount)
                | (Plug::Mount, Plug::Foot)
                | (Plug::BeltIn, Plug::BeltOut)
                | (Plug::BeltOut, Plug::BeltIn)
        )
    }
}

/// How far apart, across the floor, two connection points snap together,
/// metres.
pub const SNAP: f64 = 0.25;

/// How many items one request may move, copy or remove.
const MOST_AT_ONCE: usize = 200;

/// Tilts `item` as request `v` says (`roll`, `pitch`, radians), if it does:
/// a number, within half a turn either way.
fn tilt(item: &mut Item, v: &Value) -> Result<(), String> {
    for (key, slot) in [("roll", &mut item.roll), ("pitch", &mut item.pitch)] {
        if v.get(key).is_none() {
            continue;
        }
        let a = v[key]
            .as_f64()
            .filter(|a| a.is_finite())
            .ok_or("기울기는 숫자입니다")?;
        // Kept within (−π, π], and exactly upright when near it.
        let a = (a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
        *slot = if a.abs() < 1e-9 { 0.0 } else { a };
    }
    Ok(())
}

/// The item ids `v` lists: some, not too many, none twice.
fn ids(v: &Value) -> Result<Vec<u64>, String> {
    let list: Vec<u64> = v
        .as_array()
        .ok_or("no items")?
        .iter()
        .map(|i| i.as_u64().ok_or("an item is a number"))
        .collect::<Result<_, _>>()?;
    if list.is_empty() || list.len() > MOST_AT_ONCE {
        return Err(format!("장비는 1–{MOST_AT_ONCE}개입니다"));
    }
    let mut seen = std::collections::BTreeSet::new();
    if !list.iter().all(|i| seen.insert(*i)) {
        return Err("같은 장비가 두 번 있습니다".into());
    }
    Ok(list)
}

impl Custom {
    /// Its connection points, from its origin: the connectors among its
    /// parts.
    fn plugs(&self) -> Vec<(Plug, DVec3)> {
        self.nodes
            .iter()
            .filter_map(|n| {
                let (Kind::Connector, v) = n.role.as_ref()? else {
                    return None;
                };
                let p: Vec<f64> = v["point"]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_f64).collect())
                    .unwrap_or_default();
                let point = match p.as_slice() {
                    [x, y, z] => DVec3::new(*x, *y, *z),
                    _ => DVec3::ZERO,
                };
                let plug = match crate::cell::PLUGS.get(v["plug"].as_u64().unwrap_or(0) as usize) {
                    Some(&"belt_in") => Plug::BeltIn,
                    Some(&"belt_out") => Plug::BeltOut,
                    Some(&"foot") => Plug::Foot,
                    _ => Plug::Mount,
                };
                Some((plug, n.at.transform_point3(point)))
            })
            .collect()
    }
}

impl Item {
    /// Its connection points, where it stands: what each takes, and where.
    /// The user's own equipment, `customs`, has those its connectors say.
    fn plugs(&self, customs: &[Custom]) -> Vec<(Plug, DVec3)> {
        let local: Vec<(Plug, DVec3)> = match self.template.as_str() {
            "pedestal" => vec![(Plug::Mount, DVec3::Z * self.param("height"))],
            "amr" => vec![(Plug::Mount, DVec3::Z * self.param("height"))],
            "conveyor" | "bottle_conveyor" => {
                let (l, h) = (self.param("length"), self.param("height"));
                // Past each end by the frame's overhang: ends meet frame to
                // frame.
                vec![
                    (Plug::BeltIn, DVec3::new(-l / 2.0 - 0.05, 0.0, h)),
                    (Plug::BeltOut, DVec3::new(l / 2.0 + 0.05, 0.0, h)),
                ]
            }
            "corner_conveyor" => {
                let c = self.corner();
                let h = self.param("height");
                let (a, b) = (c.point(0.0), c.point(1.0));
                let (da, db) = (c.heading(0.0), c.heading(1.0));
                vec![
                    (Plug::BeltIn, a - da * 0.05 + DVec3::Z * h),
                    (Plug::BeltOut, b + db * 0.05 + DVec3::Z * h),
                ]
            }
            t if template(t).is_some_and(|t| t.group == "로봇") => {
                vec![(Plug::Foot, DVec3::ZERO)]
            }
            t => customs
                .iter()
                .find(|c| c.key == t)
                .map(Custom::plugs)
                .unwrap_or_default(),
        };
        let turn = self.turn();
        local
            .into_iter()
            .map(|(plug, p)| (plug, self.at + turn * p))
            .collect()
    }

    /// A corner conveyor's way round, from its parameters.
    /// A corner turns left a quarter turn: neither is set in the inspector.
    /// A project that set them (`angle`, 30° to 180°; `turn`, 1 right)
    /// keeps them.
    fn corner(&self) -> Corner {
        let angle = self.params.get("angle").copied().unwrap_or(90.0);
        Corner {
            radius: self.param("radius"),
            angle: angle.clamp(30.0, 180.0).to_radians(),
            left: self.params.get("turn").copied().unwrap_or(0.0) < 0.5,
        }
    }

    /// Which way a belt's end runs, about Z from its own X: a corner's out
    /// end turned by its angle; a straight belt's ends and others' along X.
    fn belt_heading(&self, plug: Plug) -> f64 {
        match (self.template.as_str(), plug) {
            ("corner_conveyor", Plug::BeltOut) => {
                let c = self.corner();
                if c.left {
                    c.angle
                } else {
                    -c.angle
                }
            }
            _ => 0.0,
        }
    }

    /// Moved so its connection point `mine` stands on `at`, `other`'s: a
    /// robot on its mount, as it was turned; a conveyor on in line with
    /// the other, flowing the same way, its belt as high.
    fn snapped_to(&self, mine: Plug, other: &Item, at: DVec3, customs: &[Custom]) -> (DVec3, f64) {
        // A belt's end on another's, flowing on the way the other's goes
        // there (a corner's out end turned from its in end).
        let yaw = match mine {
            Plug::Foot => self.yaw,
            Plug::BeltIn => {
                other.yaw + other.belt_heading(Plug::BeltOut) - self.belt_heading(Plug::BeltIn)
            }
            Plug::BeltOut => {
                other.yaw + other.belt_heading(Plug::BeltIn) - self.belt_heading(Plug::BeltOut)
            }
            _ => other.yaw,
        };
        let mut moved = self.clone();
        moved.yaw = yaw;
        moved.at = DVec3::ZERO;
        let local = moved
            .plugs(customs)
            .into_iter()
            .find(|(p, _)| *p == mine)
            .map_or(DVec3::ZERO, |(_, p)| p);
        (at - local, yaw)
    }
}

/// An item made at the origin, in a document of its own: copied into the
/// scene each time it is shown.
struct Built {
    doc: Document,
    /// Its objects, parents first.
    order: Vec<ObjectId>,
    /// The objects that come with a role, and the robot's root link, which
    /// takes the item's name.
    roles: Vec<(ObjectId, Kind)>,
    root_link: Option<ObjectId>,
    /// The settings a role comes with, where it has its own: the user's
    /// equipment's.
    props: Vec<(ObjectId, Value)>,
}

/// What a request changed in the cell's roles: added with the equipment,
/// gone with it.
#[derive(Debug, Default, PartialEq)]
pub struct RoleChanges {
    pub added: Vec<(u64, String, Kind)>,
    pub removed: Vec<u64>,
    /// Objects of equipment made again that are other objects now: their
    /// roles go before the equipment's own are given again.
    pub stale: Vec<u64>,
    /// The settings roles added come with, where they have their own.
    pub props: Vec<(u64, Value)>,
    /// Equipment copied: each role's object in the original and in the
    /// copy, for the copy's roles to take the original's settings.
    pub copied: Vec<(u64, u64)>,
    /// Roles whose equipment was named anew: each object and its name now.
    pub renamed: Vec<(u64, String)>,
}

/// The placed equipment.
#[derive(Default)]
pub struct Library {
    items: Vec<Item>,
    /// The user's own equipment, as saved from the scene.
    customs: Vec<Custom>,
    /// The user's own robots, as imported (`model`).
    models: Vec<RobotModel>,
    /// Session-wide archive of custom equipment and robot models so undo/redo
    /// of `save_custom`, `delete_custom`, and `import` (and loading scenarios)
    /// can restore definitions in O(1) without duplicating base64 mesh/zip
    /// payloads in every history snapshot.
    archived_customs: BTreeMap<String, Custom>,
    archived_models: BTreeMap<String, RobotModel>,
    /// The `templates` event as last made: made again when the user's own
    /// equipment changes.
    thumbs: Option<String>,
    next: u64,
    /// Each item as made, with the parameters it was made for.
    built: HashMap<u64, (BTreeMap<String, f64>, Built)>,
    /// Each item's object identities as last shown.
    shown: HashMap<u64, Vec<u64>>,
    removed: Vec<u64>,
    /// The items changed since they were last saved.
    items_changed: bool,
}

/// Where a copy goes, and turned to what, if not where it was.
type Copied = (DVec3, Option<f64>);
impl Library {
    pub fn from_saved(saved: &[Value]) -> Self {
        let customs: Vec<Custom> = saved
            .iter()
            .filter_map(|v| Custom::of_json(&v["custom"]))
            .collect();
        let models: Vec<RobotModel> = saved
            .iter()
            .filter_map(|v| RobotModel::of_json(&v["robot_model"]))
            .collect();
        let archived_customs = customs.iter().map(|c| (c.key.clone(), c.clone())).collect();
        let archived_models = models.iter().map(|m| (m.key.clone(), m.clone())).collect();
        let mut library = Self {
            customs,
            models,
            archived_customs,
            archived_models,
            ..Self::default()
        };
        library.load_items(saved);
        library
    }

    fn load_items(&mut self, saved: &[Value]) {
        self.items.clear();
        self.next = 0;
        for v in saved {
            let (Some(id), Some(key)) = (v["id"].as_u64(), v["template"].as_str()) else {
                continue;
            };
            if template(key).is_none()
                && !self.customs.iter().any(|c| c.key == key)
                && !self.models.iter().any(|m| m.key == key)
            {
                if let Some(c) = self.archived_customs.get(key).cloned() {
                    self.customs.push(c);
                } else if let Some(m) = self.archived_models.get(key).cloned() {
                    self.models.push(m);
                } else {
                    continue;
                }
            }
            let at = match v["at"].as_array().map(Vec::as_slice) {
                Some([x, y, z]) => DVec3::new(
                    x.as_f64().unwrap_or(0.0),
                    y.as_f64().unwrap_or(0.0),
                    z.as_f64().unwrap_or(0.0),
                ),
                _ => DVec3::ZERO,
            };
            let params = v["params"]
                .as_object()
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_f64()?)))
                        .collect()
                })
                .unwrap_or_default();
            self.items.push(Item {
                id,
                template: key.to_string(),
                name: v["name"].as_str().unwrap_or(key).to_string(),
                params,
                at,
                yaw: v["yaw"].as_f64().unwrap_or(0.0),
                roll: v["roll"].as_f64().unwrap_or(0.0),
                pitch: v["pitch"].as_f64().unwrap_or(0.0),
                locked: v["locked"] == true,
                price: v["price"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0e9),
            });
            self.next = self.next.max(id);
        }
    }

    /// Restores placed items from `saved` while preserving this library's
    /// custom CAD equipment and imported URDF robot models (recovering any
    /// deleted custom asset referenced by `saved` from the in-memory archive).
    pub fn restore_items(&mut self, saved: &[Value]) {
        self.restore_snapshot(saved, None);
    }

    /// Restores placed items and (when `asset_keys` is provided from an
    /// undo/redo snapshot) the exact active custom equipment and robot model
    /// lists in O(1) without re-decoding base64 meshes or URDF zips.
    pub fn restore_snapshot(&mut self, saved: &[Value], asset_keys: Option<&Value>) {
        let mut gone = std::mem::take(&mut self.removed);
        gone.extend(self.shown.values().flatten().copied());
        self.shown.clear();
        self.built.clear();

        // Absorb any inline custom/model definitions from legacy scenarios.
        for v in saved {
            if let Some(c) = Custom::of_json(&v["custom"]) {
                self.archived_customs.insert(c.key.clone(), c.clone());
                if asset_keys.is_none() {
                    if let Some(pos) = self.customs.iter().position(|x| x.key == c.key) {
                        self.customs[pos] = c;
                    } else {
                        self.customs.push(c);
                    }
                }
            }
            if let Some(m) = RobotModel::of_json(&v["robot_model"]) {
                self.archived_models.insert(m.key.clone(), m.clone());
                if asset_keys.is_none() {
                    if let Some(pos) = self.models.iter().position(|x| x.key == m.key) {
                        self.models[pos] = m;
                    } else {
                        self.models.push(m);
                    }
                }
            }
        }

        if let Some(keys) = asset_keys {
            if let Some(ckeys) = keys["customs"].as_array() {
                self.customs = ckeys
                    .iter()
                    .filter_map(|v| v.as_str())
                    .filter_map(|k| self.archived_customs.get(k).cloned())
                    .collect();
            }
            if let Some(mkeys) = keys["models"].as_array() {
                self.models = mkeys
                    .iter()
                    .filter_map(|v| v.as_str())
                    .filter_map(|k| self.archived_models.get(k).cloned())
                    .collect();
            }
        }

        self.load_items(saved);
        self.thumbs = None;
        self.removed = gone;
        self.items_changed = true;
    }

    /// Lightweight list of active custom equipment and robot model keys for
    /// undo/redo snapshots.
    pub fn asset_keys_saved(&self) -> Value {
        json!({
            "customs": self.customs.iter().map(|c| &c.key).collect::<Vec<_>>(),
            "models": self.models.iter().map(|m| &m.key).collect::<Vec<_>>(),
        })
    }

    /// Only the heavy reusable asset definitions (custom CAD meshes and
    /// imported URDF robots), without item placements.
    pub fn assets_saved(&self) -> Vec<Value> {
        self.customs
            .iter()
            .map(|c| json!({ "custom": c.to_json() }))
            .chain(
                self.models
                    .iter()
                    .map(|m| json!({ "robot_model": m.to_json() })),
            )
            .collect()
    }

    /// All reusable asset definitions seen in this session (including archived
    /// ones) so background scenario comparisons can instantiate scenarios even
    /// if a custom asset was later deleted from the live palette.
    pub fn all_assets_saved(&self) -> Vec<Value> {
        self.archived_customs
            .values()
            .map(|c| json!({ "custom": c.to_json() }))
            .chain(
                self.archived_models
                    .values()
                    .map(|m| json!({ "robot_model": m.to_json() })),
            )
            .collect()
    }

    /// Only the placed equipment items (lightweight: no CAD meshes or URDF zips).
    pub fn items_saved(&self) -> Vec<Value> {
        self.items
            .iter()
            .map(|i| {
                json!({
                    "id": i.id,
                    "template": i.template,
                    "name": i.name,
                    "params": i.params,
                    "at": [i.at.x, i.at.y, i.at.z],
                    "yaw": i.yaw,
                    "roll": i.roll,
                    "pitch": i.pitch,
                    "locked": i.locked,
                    "price": i.price,
                })
            })
            .collect()
    }

    pub fn to_saved(&self) -> Vec<Value> {
        let mut out = self.assets_saved();
        out.extend(self.items_saved());
        out
    }

    /// What all the equipment placed costs, ten thousand won.
    pub fn investment(&self) -> f64 {
        self.items.iter().map(|i| i.price).sum()
    }

    pub fn take_items_changed(&mut self) -> bool {
        std::mem::take(&mut self.items_changed)
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// The name of template `key`: a catalogue's, or the user's own.
    fn template_name(&self, key: &str) -> Option<String> {
        template(key)
            .map(|t| t.name.to_string())
            .or_else(|| {
                self.customs
                    .iter()
                    .find(|c| c.key == key)
                    .map(|c| c.name.clone())
            })
            .or_else(|| {
                self.models
                    .iter()
                    .find(|m| m.key == key)
                    .map(|m| m.name.clone())
            })
    }

    /// A robot read (`RobotModel::from_file`) kept as a robot of the
    /// user's own, under a key of its own. Returns that key.
    pub fn add_model(&mut self, mut model: RobotModel) -> String {
        let key = (self.archived_models.len() + 1..)
            .map(|k| format!("robot_{k}"))
            .find(|k| {
                !self.models.iter().any(|m| m.key == *k) && !self.archived_models.contains_key(k)
            })
            .expect("a free key");
        model.key = key.clone();
        self.archived_models.insert(key.clone(), model.clone());
        self.models.push(model);
        self.thumbs = None;
        self.items_changed = true;
        key
    }

    /// `named` numbered with the first number no item's name has: names
    /// are what programs find objects by, so no two are alike.
    fn free_name(&self, named: &str) -> String {
        (1..)
            .map(|n| format!("{named} {n}"))
            .find(|name| !self.items.iter().any(|i| i.name == *name))
            .expect("a free number")
    }

    /// Takes one request from the page. Returns the answer, and the roles
    /// that came or went with the equipment.
    pub fn handle(&mut self, body: &str) -> (String, RoleChanges) {
        let mut roles = RoleChanges::default();
        let answer = match self.take(body, &mut roles) {
            Ok(v) => v,
            Err(e) => json!({ "ok": false, "error": e }),
        };
        (answer.to_string(), roles)
    }

    fn take(&mut self, body: &str, roles: &mut RoleChanges) -> Result<Value, String> {
        let req: Value = serde_json::from_str(body).map_err(|e| format!("not JSON: {e}"))?;
        let op = req["op"].as_str().ok_or("no op")?;
        let point = |v: &Value| match v.as_array().map(Vec::as_slice) {
            Some([x, y, z]) => Some(DVec3::new(x.as_f64()?, y.as_f64()?, z.as_f64()?)),
            _ => None,
        };
        let params = |v: &Value| -> BTreeMap<String, f64> {
            v.as_object()
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_f64()?)))
                        .collect()
                })
                .unwrap_or_default()
        };
        if op == "place" {
            let key = req["template"].as_str().ok_or("no template")?;
            let named = self.template_name(key).ok_or("no such template")?;
            // Named as the page says it, in its language — held to what a
            // rename takes, with room for the number `free_name` adds —;
            // else as the library has it.
            let named = req["name"]
                .as_str()
                .map(str::trim)
                .filter(|n| {
                    !n.is_empty() && n.chars().count() <= 50 && !n.chars().any(char::is_control)
                })
                .map_or(named, str::to_string);
            self.next += 1;
            let item = Item {
                id: self.next,
                template: key.to_string(),
                name: self.free_name(&named),
                params: params(&req["params"]),
                at: point(&req["at"]).unwrap_or(DVec3::ZERO),
                yaw: req["yaw"].as_f64().unwrap_or(0.0),
                roll: 0.0,
                pitch: 0.0,
                locked: false,
                price: 0.0,
            };
            let mut item = item;
            let (snapped, snapped_flow) = if req["snap"] == true {
                match self.snap(&mut item) {
                    Some((name, flow)) => (Some(name), flow),
                    None => (None, None),
                }
            } else {
                (None, None)
            };
            // Set down, when asked (placed or dragged on the page): not
            // where it is put exactly, as a height typed in or a plant
            // laid out by code is.
            if snapped.is_none() && req["settle"] == true {
                self.settle(&mut item);
            }
            let root = item.root_uid().to_string();
            let built = self.build(&item)?;
            roles.added = role_uids(&item, &built);
            roles.props = role_props(&item, &built);
            self.built.insert(item.id, (item.params.clone(), built));
            self.items.push(item);
            self.items_changed = true;
            return Ok(json!({
                "ok": true,
                "item": self.next,
                "root": root,
                "snapped": snapped,
                "snapped_flow": snapped_flow.map(|(a, b)| [a.to_string(), b.to_string()]),
            }));
        }
        // Items placed again beside themselves, `offset` along: of the same
        // template, size and turn. Their cell roles' settings go with them
        // (`roles.copied`); their wiring does not.
        // Or each copy where `copies` puts it: `{item, at, yaw}`, an item
        // copied as often as it is listed — an array, a mirrored copy.
        if op == "duplicate" {
            let placed: Vec<(u64, Option<Copied>)> = match req["copies"].as_array() {
                Some(copies) => {
                    if copies.is_empty() || copies.len() > MOST_AT_ONCE {
                        return Err(format!("복사본은 1–{MOST_AT_ONCE}개입니다"));
                    }
                    copies
                        .iter()
                        .map(|c| {
                            let id = c["item"].as_u64().ok_or("no item")?;
                            let at = point(&c["at"])
                                .filter(|p| p.is_finite() && p.abs().max_element() < 1e4)
                                .ok_or("no at")?;
                            Ok((id, Some((at, c["yaw"].as_f64().filter(|y| y.is_finite())))))
                        })
                        .collect::<Result<_, String>>()?
                }
                None => ids(&req["items"])?
                    .into_iter()
                    .map(|id| (id, None))
                    .collect(),
            };
            let offset = point(&req["offset"]).unwrap_or(DVec3::new(0.5, 0.5, 0.0));
            let mut made = Vec::new();
            for (id, place) in placed {
                let from = self
                    .items
                    .iter()
                    .find(|i| i.id == id)
                    .cloned()
                    .ok_or("no such item")?;
                let named = self
                    .template_name(&from.template)
                    .ok_or("no such template")?;
                let (at, yaw) = match place {
                    Some((at, yaw)) => (at, yaw.unwrap_or(from.yaw)),
                    None => (from.at + offset, from.yaw),
                };
                self.next += 1;
                let item = Item {
                    id: self.next,
                    name: self.free_name(&named),
                    at,
                    yaw,
                    locked: false,
                    price: 0.0,
                    ..from.clone()
                };
                let built = self.build(&item)?;
                let new_roles = role_uids(&item, &built);
                roles.props.extend(role_props(&item, &built));
                if let Some((_, old)) = self.built.get(&from.id) {
                    let old_roles = role_uids(&from, old);
                    roles.copied.extend(
                        old_roles
                            .iter()
                            .zip(&new_roles)
                            .map(|((a, _, _), (b, _, _))| (*a, *b)),
                    );
                }
                roles.added.extend(new_roles);
                self.built.insert(item.id, (item.params.clone(), built));
                made.push(json!({ "item": item.id, "root": item.root_uid().to_string() }));
                self.items.push(item);
            }
            self.items_changed = true;
            return Ok(json!({ "ok": true, "made": made }));
        }
        // Several items moved and turned at once: one edit.
        if op == "move_many" {
            let moves = req["moves"].as_array().ok_or("no moves")?;
            if moves.len() > MOST_AT_ONCE {
                return Err(format!("한 번에 {MOST_AT_ONCE}개까지입니다"));
            }
            let mut next = self.items.clone();
            for m in moves {
                let id = m["item"].as_u64().ok_or("no item")?;
                let item = next.iter_mut().find(|i| i.id == id).ok_or("no such item")?;
                if item.locked {
                    return Err(format!("{}은(는) 잠겨 있습니다", item.name));
                }
                item.at = point(&m["at"]).ok_or("no at")?;
                if let Some(yaw) = m["yaw"].as_f64() {
                    item.yaw = yaw;
                }
                tilt(item, m)?;
            }
            self.items = next;
            // Each set down where it now is, when asked.
            let moved: Vec<u64> = moves.iter().filter_map(|m| m["item"].as_u64()).collect();
            for id in moved.into_iter().filter(|_| req["settle"] == true) {
                if let Some(k) = self.items.iter().position(|i| i.id == id) {
                    let mut item = self.items[k].clone();
                    self.settle(&mut item);
                    self.items[k] = item;
                }
            }
            self.items_changed = true;
            return Ok(json!({ "ok": true }));
        }
        // Several removed at once.
        if op == "remove" && req["items"].is_array() {
            let ids = ids(&req["items"])?;
            if ids.iter().any(|id| !self.items.iter().any(|i| i.id == *id)) {
                return Err("no such item".into());
            }
            if let Some(i) = self.items.iter().find(|i| i.locked && ids.contains(&i.id)) {
                return Err(format!("{}은(는) 잠겨 있습니다", i.name));
            }
            for id in ids {
                let at = self.items.iter().position(|i| i.id == id).expect("checked");
                let item = self.items.remove(at);
                self.built.remove(&item.id);
                if let Some(gone) = self.shown.remove(&item.id) {
                    roles.removed.extend(gone.iter().copied());
                    self.removed.extend(gone);
                }
            }
            self.items_changed = true;
            return Ok(json!({ "ok": true }));
        }
        // What an item costs.
        if op == "price" {
            let id = req["item"].as_u64().ok_or("no item")?;
            let price = req["price"].as_f64().ok_or("no price")?.clamp(0.0, 1.0e9);
            let item = self
                .items
                .iter_mut()
                .find(|i| i.id == id)
                .ok_or("no such item")?;
            item.price = price;
            self.items_changed = true;
            return Ok(json!({ "ok": true }));
        }
        // Items kept where they are, or let go again.
        if op == "lock" {
            let ids = ids(&req["items"])?;
            let locked = req["locked"].as_bool().ok_or("locked is true or false")?;
            if ids.iter().any(|id| !self.items.iter().any(|i| i.id == *id)) {
                return Err("no such item".into());
            }
            for item in self.items.iter_mut().filter(|i| ids.contains(&i.id)) {
                item.locked = locked;
            }
            self.items_changed = true;
            return Ok(json!({ "ok": true }));
        }
        // An item named anew: a name no other item has. Its roles take it.
        if op == "rename" {
            let id = req["item"].as_u64().ok_or("no item")?;
            let name = req["name"].as_str().map(str::trim).unwrap_or("");
            if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
                return Err("이름은 1–60자입니다".into());
            }
            if self.items.iter().any(|i| i.id != id && i.name == name) {
                return Err("같은 이름의 장비가 있습니다".into());
            }
            let item = self
                .items
                .iter_mut()
                .find(|i| i.id == id)
                .ok_or("no such item")?;
            item.name = name.to_string();
            let item = item.clone();
            if let Some((_, built)) = self.built.get(&item.id) {
                roles.renamed = role_uids(&item, built)
                    .into_iter()
                    .map(|(uid, name, _)| (uid, name))
                    .collect();
            }
            self.items_changed = true;
            return Ok(json!({ "ok": true }));
        }
        // Equipment of the user's own taken out of the library, if none
        // placed is of it.
        if op == "delete_custom" {
            let key = req["key"].as_str().ok_or("no key")?;
            if self.items.iter().any(|i| i.template == key) {
                return Err("놓여 있는 장비가 있습니다: 먼저 지우세요".into());
            }
            let before = self.customs.len() + self.models.len();
            self.customs.retain(|c| c.key != key);
            self.models.retain(|m| m.key != key);
            if self.customs.len() + self.models.len() == before {
                return Err("no such equipment".into());
            }
            self.thumbs = None;
            self.items_changed = true;
            return Ok(json!({ "ok": true }));
        }
        let id = req["item"].as_u64().ok_or("no item")?;
        let at = self
            .items
            .iter()
            .position(|i| i.id == id)
            .ok_or("no such item")?;
        // Locked: kept where it is, as it is.
        if self.items[at].locked {
            return Err(format!("{}은(는) 잠겨 있습니다", self.items[at].name));
        }
        match op {
            "move" => {
                let mut item = self.items[at].clone();
                if let Some(p) = point(&req["at"]) {
                    item.at = p;
                }
                if let Some(yaw) = req["yaw"].as_f64() {
                    item.yaw = yaw;
                }
                tilt(&mut item, &req)?;
                let (snapped, snapped_flow) = if req["snap"] == true {
                    match self.snap(&mut item) {
                        Some((name, flow)) => (Some(name), flow),
                        None => (None, None),
                    }
                } else {
                    (None, None)
                };
                if snapped.is_none() && req["settle"] == true {
                    self.settle(&mut item);
                }
                self.items[at] = item;
                self.items_changed = true;
                return Ok(json!({
                    "ok": true,
                    "snapped": snapped,
                    "snapped_flow": snapped_flow.map(|(a, b)| [a.to_string(), b.to_string()]),
                }));
            }
            "resize" => {
                let mut item = self.items[at].clone();
                let before = self.made(&item).map(|b| named_uids(&item, b));
                for (k, v) in params(&req["params"]) {
                    item.params.insert(k, v);
                }
                self.items[at] = item.clone();
                // Settings the template gives its roles — a station's time, a
                // stopper's stroke — follow its parameters.
                if let Ok(built) = self.made(&item) {
                    roles.props.extend(role_props(&item, built));
                }
                // Made again, an identity may name another object now: a
                // grip point where a tool's working point is. Its role goes.
                if let (Ok(before), Ok(after)) =
                    (before, self.made(&item).map(|b| named_uids(&item, b)))
                {
                    roles.stale.extend(
                        before
                            .into_iter()
                            .filter(|old| !after.contains(old))
                            .map(|(uid, _)| uid),
                    );
                }
            }
            "remove" => {
                let item = self.items.remove(at);
                self.built.remove(&item.id);
                if let Some(gone) = self.shown.remove(&item.id) {
                    roles.removed.extend(gone.iter().copied());
                    self.removed.extend(gone);
                }
            }
            other => return Err(format!("unknown op {other:?}")),
        }
        self.items_changed = true;
        Ok(json!({ "ok": true }))
    }

    /// `item` set down: its lowest point on the top of what bears at least
    /// half of its footprint — another item whose top is no higher than its own
    /// bottom now, the highest such —, or else on the floor; lifted up to
    /// the floor if it was below it. What hangs (a lamp, a crane's rail)
    /// and what is tilted stay where they are.
    fn settle(&mut self, item: &mut Item) {
        if HUNG.contains(&item.template.as_str()) || !item.upright() {
            return;
        }
        if item.template == "amr_stop" {
            item.at.z = 0.0;
            return;
        }
        let Some((lo, hi)) = self.local_box(item) else {
            return;
        };
        let bottom = item.at.z + lo.z;
        // Its footprint on the floor, turned as it stands.
        let turn = DQuat::from_rotation_z(item.yaw);
        let (mut flo, mut fhi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
        for x in [lo.x, hi.x] {
            for y in [lo.y, hi.y] {
                let v = item.at + turn * DVec3::new(x, y, 0.0);
                flo = flo.min(v);
                fhi = fhi.max(v);
            }
        }
        let area = ((fhi.x - flo.x) * (fhi.y - flo.y)).max(1e-9);
        let others: Vec<Item> = self
            .items
            .iter()
            .filter(|o| {
                o.id != item.id
                    && o.upright()
                    && !HUNG.contains(&o.template.as_str())
                    && o.template != "floor_zone"
                    && o.template != "amr_stop"
            })
            .cloned()
            .collect();
        let mut ground = 0.0_f64;
        for o in &others {
            let Some((olo, ohi)) = self.world_box(o) else {
                continue;
            };
            // Stood on only what bears at least half of it — a pedestal, a
            // table —, not a conveyor running through it.
            let w = (fhi.x.min(ohi.x) - flo.x.max(olo.x)).max(0.0);
            let d = (fhi.y.min(ohi.y) - flo.y.max(olo.y)).max(0.0);
            if w * d >= area * 0.5 && ohi.z <= bottom + 0.05 {
                ground = ground.max(ohi.z);
            }
        }
        item.at.z = ground - lo.z;
    }

    /// `item`'s box in its own frame, as made.
    fn local_box(&mut self, item: &Item) -> Option<(DVec3, DVec3)> {
        let built = self.made(item).ok()?;
        let doc = &built.doc;
        let mut lo = DVec3::splat(f64::INFINITY);
        let mut hi = DVec3::splat(f64::NEG_INFINITY);
        for (id, o) in doc.objects() {
            let Some(mesh) = o.mesh().and_then(|m| doc.mesh(m)) else {
                continue;
            };
            let world = doc.world_transform(id);
            for p in mesh.positions() {
                let v = world.transform_point3(p.as_dvec3());
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        (lo.x <= hi.x).then_some((lo, hi))
    }

    /// `item`'s box where it stands, turned as it is about Z.
    fn world_box(&mut self, item: &Item) -> Option<(DVec3, DVec3)> {
        let (lo, hi) = self.local_box(item)?;
        let turn = DQuat::from_rotation_z(item.yaw);
        let mut wlo = DVec3::splat(f64::INFINITY);
        let mut whi = DVec3::splat(f64::NEG_INFINITY);
        for x in [lo.x, hi.x] {
            for y in [lo.y, hi.y] {
                for z in [lo.z, hi.z] {
                    let v = item.at + turn * DVec3::new(x, y, z);
                    wlo = wlo.min(v);
                    whi = whi.max(v);
                }
            }
        }
        Some((wlo, whi))
    }

    /// Moves `item` onto the connection point of another it is nearest,
    /// across the floor, if one fits within [`SNAP`]; returns that one's
    /// name and, for belt connectors, the `(upstream, downstream)` root UIDs.
    fn snap(&self, item: &mut Item) -> Option<(String, Option<(u64, u64)>)> {
        let flat = |v: DVec3| DVec3::new(v.x, v.y, 0.0).length();
        let customs = &self.customs;
        // Tilted, it meets nothing as it stands.
        if !item.upright() {
            return None;
        }
        let (mine, other, theirs, _) = item
            .plugs(customs)
            .into_iter()
            .flat_map(|(mine, here)| {
                self.items
                    .iter()
                    .filter(|o| o.id != item.id && o.upright())
                    .flat_map(move |o| {
                        o.plugs(customs)
                            .into_iter()
                            .filter(move |(theirs, _)| mine.fits(*theirs))
                            .map(move |(_, there)| (mine, o, there, flat(there - here)))
                    })
            })
            .filter(|(.., gap)| *gap <= SNAP)
            .min_by(|a, b| a.3.total_cmp(&b.3))?;
        let (at, yaw) = item.snapped_to(mine, other, theirs, customs);
        item.at = at;
        item.yaw = yaw;
        let flow = match mine {
            Plug::BeltIn => Some((other.root_uid(), item.root_uid())),
            Plug::BeltOut => Some((item.root_uid(), other.root_uid())),
            Plug::Mount | Plug::Foot => None,
        };
        Some((other.name.clone(), flow))
    }

    /// Every item's roles, by the identities its objects have in the scene:
    /// for roles that are to be there whatever was saved.
    pub fn roles(&mut self) -> Vec<(u64, String, Kind)> {
        let mut out = Vec::new();
        for item in self.items.clone() {
            if let Ok(built) = self.made(&item) {
                out.extend(role_uids(&item, built));
            }
        }
        out
    }

    /// The item as made for its parameters now: made again if they changed.
    fn made(&mut self, item: &Item) -> Result<&Built, String> {
        let fresh = self
            .built
            .get(&item.id)
            .is_some_and(|(params, _)| *params == item.params);
        if !fresh {
            let built = self.build(item)?;
            self.built.insert(item.id, (item.params.clone(), built));
        }
        Ok(&self.built[&item.id].1)
    }

    /// Adds every item to `doc`, the scene as shown, and returns what the
    /// viewers need to look at again.
    pub fn apply(&mut self, doc: &mut Document) -> Changes {
        let mut changes = Changes::default();
        changes
            .removed
            .extend(self.removed.drain(..).map(Uid::from_raw));
        for item in self.items.clone() {
            let Ok(built) = self.made(&item) else {
                continue;
            };
            let uids = graft(&item, built, doc);
            if let Some(before) = self.shown.get(&item.id) {
                // Made smaller: what it no longer has goes.
                changes.removed.extend(
                    before
                        .iter()
                        .filter(|u| !uids.contains(u))
                        .map(|u| Uid::from_raw(*u)),
                );
            }
            changes.changed.extend(
                uids.iter()
                    .map(|u| (DatablockKind::Object, Uid::from_raw(*u))),
            );
            self.shown.insert(item.id, uids);
        }
        // Gone and back again, as equipment taken back from a scenario is:
        // only changed.
        let kept: Vec<Uid> = changes.changed.iter().map(|(_, u)| *u).collect();
        changes.removed.retain(|u| !kept.contains(u));
        changes
    }

    /// The `templates` event: each template at its usual size, as coloured
    /// triangles, for the page to draw its thumbnail by — the library's
    /// made once, the user's own as they are.
    pub fn thumbnails(&mut self) -> &str {
        let customs = &self.customs;
        let models = &self.models;
        self.thumbs.get_or_insert_with(|| {
            let mut out = Self::builtin_thumbnails().clone();
            for c in customs {
                out.insert(c.key.clone(), triangles(&c.build().doc));
            }
            for m in models {
                if let Ok(built) = m.build() {
                    out.insert(m.key.clone(), triangles(&built.doc));
                }
            }
            Value::Object(out).to_string()
        })
    }

    fn builtin_thumbnails() -> &'static serde_json::Map<String, Value> {
        static THUMBNAILS: std::sync::OnceLock<serde_json::Map<String, Value>> =
            std::sync::OnceLock::new();
        THUMBNAILS.get_or_init(|| {
            let mut out = serde_json::Map::new();
            for t in TEMPLATES {
                let item = Item {
                    id: 0,
                    template: t.key.to_string(),
                    name: t.name.to_string(),
                    params: BTreeMap::new(),
                    at: DVec3::ZERO,
                    yaw: 0.0,
                    roll: 0.0,
                    pitch: 0.0,
                    locked: false,
                    price: 0.0,
                };
                if let Ok(built) = build(&item) {
                    out.insert(t.key.to_string(), triangles(&built.doc));
                }
            }
            out
        })
    }

    /// Item `item` as made: from the library's template, or the user's.
    fn build(&self, item: &Item) -> Result<Built, String> {
        if let Some(m) = self.models.iter().find(|m| m.key == item.template) {
            return m.build();
        }
        match self.customs.iter().find(|c| c.key == item.template) {
            Some(c) => Ok(c.build()),
            None => build(item),
        }
    }

    /// Saves object `object` of `doc` and everything below it as equipment
    /// of the user's own, named `name`, with the roles `roles` they have
    /// (by object, with their settings). Returns its template's key.
    pub fn save_custom(
        &mut self,
        doc: &Document,
        object: u64,
        name: &str,
        roles: &[(ObjectId, Kind, Value)],
    ) -> Result<String, String> {
        let root = doc
            .object_by_uid(Uid::from_raw(object))
            .ok_or("no such object")?;
        let name = name.trim();
        if name.is_empty() {
            return Err("이름을 정하세요".into());
        }
        let under: Vec<ObjectId> = doc
            .hierarchy()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| *id == root || crate::cell::is_below(doc, *id, root))
            .collect();
        if under
            .iter()
            .any(|id| doc.object(*id).is_some_and(|o| o.robot.is_some()))
        {
            return Err("로봇이 들어 있는 물체는 내 장비로 저장할 수 없습니다".into());
        }
        // Its origin: on the floor under where it stands, turned as it is.
        let world = doc.world_transform(root);
        let x = world.matrix3.x_axis;
        let origin = DAffine3::from_rotation_translation(
            DQuat::from_rotation_z(x.y.atan2(x.x)),
            DVec3::new(world.translation.x, world.translation.y, 0.0),
        );
        let mut nodes = Vec::new();
        for id in &under {
            let o = doc.object(*id).ok_or("no such object")?;
            let shape = o.mesh().and_then(|m| doc.mesh(m)).map(|mesh| Shape {
                positions: mesh.positions().iter().map(|p| p.to_array()).collect(),
                triangles: mesh.triangulate().indices.as_chunks::<3>().0.to_vec(),
                colour: doc.material_at(*id, 0).map_or([0.7, 0.72, 0.75], |m| {
                    [m.base_color.r, m.base_color.g, m.base_color.b]
                }),
            });
            let parent = o.parent.and_then(|p| under.iter().position(|u| *u == p));
            let role = roles
                .iter()
                .find(|(r, ..)| r == id)
                .map(|(_, kind, props)| (*kind, props.clone()));
            nodes.push(Node {
                name: o.name.clone(),
                parent: if *id == root { None } else { parent },
                at: origin.inverse() * doc.world_transform(*id),
                shape,
                role,
            });
        }
        let n = self.archived_customs.len() + 1;
        let key = (n..)
            .map(|k| format!("custom_{k}"))
            .find(|k| {
                !self.customs.iter().any(|c| c.key == *k) && !self.archived_customs.contains_key(k)
            })
            .unwrap();
        let custom = Custom {
            key: key.clone(),
            name: name.chars().take(40).collect(),
            nodes,
        };
        self.archived_customs.insert(key.clone(), custom.clone());
        self.customs.push(custom);
        self.thumbs = None;
        self.items_changed = true;
        Ok(key)
    }

    /// The `library` event: what can be placed, and what is.
    pub fn to_json(&self) -> String {
        json!({
            "templates": TEMPLATES.iter().map(|t| json!({
                "key": t.key,
                "name": t.name,
                "group": t.group,
                "params": t.params.iter().map(|p| json!({
                    "key": p.key, "label": p.label, "default": p.default, "min": p.min, "max": p.max, "choices": p.choices, "unit": p.unit,
                })).collect::<Vec<_>>(),
            })).chain(self.customs.iter().map(|c| json!({
                "key": c.key,
                "name": c.name,
                "group": "내 장비",
                "params": [],
                "custom": true,
            }))).chain(self.models.iter().map(|m| json!({
                "key": m.key,
                "name": m.name,
                "group": "내 로봇",
                "params": [],
                "custom": true,
            }))).collect::<Vec<_>>(),
            "items": self.items.iter().map(|i| json!({
                "id": i.id,
                "template": i.template,
                "name": i.name,
                "root": i.root_uid().to_string(),
                "params": i.params,
                "at": [i.at.x, i.at.y, i.at.z],
                "yaw": i.yaw,
                "roll": i.roll,
                "pitch": i.pitch,
                "locked": i.locked,
                "price": i.price,
            })).collect::<Vec<_>>(),
        })
        .to_string()
    }
}

/// Every mesh of `doc` where it stands, as `[{"c": [r, g, b], "p": [x, y,
/// z, …]}]`: a colour, and three corners a triangle, to the millimetre.
fn triangles(doc: &Document) -> Value {
    let mut parts = Vec::new();
    for (id, object) in doc.objects() {
        let Some(mesh) = object.mesh().and_then(|m| doc.mesh(m)) else {
            continue;
        };
        let world = doc.world_transform(id);
        let colour = doc.material_at(id, 0).map_or([0.7, 0.72, 0.75], |m| {
            [m.base_color.r, m.base_color.g, m.base_color.b]
        });
        let at: Vec<DVec3> = mesh
            .positions()
            .iter()
            .map(|p| world.transform_point3(p.as_dvec3()))
            .collect();
        let corners: Vec<f64> = mesh
            .triangulate()
            .indices
            .iter()
            .flat_map(|i| {
                let p = at[*i as usize];
                [p.x, p.y, p.z].map(|v| (v * 1000.0).round() / 1000.0)
            })
            .collect();
        parts.push(json!({ "c": colour, "p": corners }));
    }
    Value::Array(parts)
}

/// The settings the roles `built` comes with carry, by the identities their
/// objects take in the scene.
fn role_props(item: &Item, built: &Built) -> Vec<(u64, Value)> {
    let uids = role_uids(item, built);
    built
        .props
        .iter()
        .filter_map(|(id, v)| {
            let i = built.roles.iter().position(|(r, _)| r == id)?;
            Some((uids.get(i)?.0, v.clone()))
        })
        .collect()
}

/// The roles `built` comes with, by the identities its objects take in the
/// scene.
fn role_uids(item: &Item, built: &Built) -> Vec<(u64, String, Kind)> {
    built
        .roles
        .iter()
        .filter_map(|(id, kind)| {
            // A machine, an AMR, a stop is the item as a whole: its root,
            // under its name.
            if matches!(
                kind,
                Kind::Cnc
                    | Kind::Molder
                    | Kind::Amr
                    | Kind::Stop
                    | Kind::Source
                    | Kind::Station
                    | Kind::Buffer
                    | Kind::Sink
                    | Kind::Operator
            ) {
                return Some((item.root_uid(), item.name.clone(), *kind));
            }
            let k = built.order.iter().position(|o| o == id)? as u64;
            let name = built.doc.object(*id)?.name.clone();
            Some((item.root_uid() + 1 + k, name, *kind))
        })
        .collect()
}

/// Each object of `item` as made, by the identity it has in the scene, with
/// its name.
fn named_uids(item: &Item, built: &Built) -> Vec<(u64, String)> {
    built
        .order
        .iter()
        .enumerate()
        .filter_map(|(k, id)| {
            Some((
                item.root_uid() + 1 + k as u64,
                built.doc.object(*id)?.name.clone(),
            ))
        })
        .collect()
}

/// Copies `built` into `doc` as `item`, under its own identities: the
/// item's root (an empty, where it stands), then every object of it.
fn graft(item: &Item, built: &Built, doc: &mut Document) -> Vec<u64> {
    let base = item.root_uid();
    let mut root = Object::new(item.name.clone(), ObjectData::Empty);
    root.transform.translation = item.at;
    root.transform.rotation = item.turn();
    let root_id = doc.restore_object(root, Uid::from_raw(base));
    let mut uids = vec![base];

    let mut materials: HashMap<MaterialId, MaterialId> = HashMap::new();
    let mut meshes = HashMap::new();
    let mut ids: HashMap<ObjectId, ObjectId> = HashMap::new();
    let mut next_mesh = base;
    let mut next_material = base;
    for (k, &src) in built.order.iter().enumerate() {
        let Some(o) = built.doc.object(src) else {
            continue;
        };
        let data = match o.data {
            ObjectData::Mesh(m) => {
                let Some(mesh) = built.doc.mesh(m) else {
                    continue;
                };
                let id = *meshes.entry(m).or_insert_with(|| {
                    next_mesh += 1;
                    let id = doc.restore_mesh(mesh.clone(), Uid::from_raw(next_mesh));
                    for (slot, material) in built.doc.mesh_slots(m).iter().enumerate() {
                        let copied = material.map(|mat| {
                            *materials.entry(mat).or_insert_with(|| {
                                next_material += 1;
                                let m = built.doc.material(mat).cloned().unwrap_or_default();
                                doc.restore_material(m, Uid::from_raw(next_material))
                            })
                        });
                        doc.set_mesh_slot(id, slot, copied);
                    }
                    id
                });
                ObjectData::Mesh(id)
            }
            _ => ObjectData::Empty,
        };
        let name = if Some(src) == built.root_link {
            item.name.clone()
        } else {
            o.name.clone()
        };
        let mut copy = Object::new(name, data);
        copy.transform = o.transform;
        copy.visible = o.visible;
        copy.robot = o.robot.clone();
        match o.parent.and_then(|p| ids.get(&p)) {
            Some(parent) => {
                copy.parent = Some(*parent);
                copy.parent_inverse = o.parent_inverse;
            }
            // Its top: under the item's root, where the root stands.
            None => copy.parent = Some(root_id),
        }
        let uid = base + 1 + k as u64;
        ids.insert(src, doc.restore_object(copy, Uid::from_raw(uid)));
        uids.push(uid);
    }
    uids
}

// --- making equipment -------------------------------------------------------

/// A UR's joints at rest, the tool down.
const UR_REST: &[(&str, f64)] = &[
    ("shoulder_lift_joint", -1.75),
    ("elbow_joint", 1.75),
    ("wrist_1_joint", -1.571),
    ("wrist_2_joint", -1.571),
];

/// Tool `n` of [`TOOLS`] as URDF, hung from the flange `tool0`, in plain
/// shapes at industry-typical sizes. A gripper's grip points are links
/// named `grip_a` (and `grip_b`), where a part is held; a process tool's
/// working point is a link named `tcp`, its Z the way it points.
fn tool_urdf(n: usize) -> String {
    let body = r#"<material name="tool_body"><color rgba="0.40 0.42 0.46 1"/></material>
  <material name="tool_jaw"><color rgba="0.88 0.55 0.15 1"/></material>
  <material name="tool_cup"><color rgba="0.15 0.16 0.18 1"/></material>"#;
    let shapes = match TOOLS.get(n).copied() {
        // A parallel two-finger gripper, some 100 mm long, 85 mm stroke.
        Some("2지 그리퍼") => {
            r#"
  <joint name="tool0-gripper" type="fixed"><parent link="tool0"/><child link="gripper"/></joint>
  <link name="gripper">
    <visual><origin xyz="0 0 0.045"/><geometry><box size="0.08 0.12 0.09"/></geometry><material name="tool_body"/></visual>
    <visual><origin xyz="0 0.035 0.115"/><geometry><box size="0.03 0.015 0.05"/></geometry><material name="tool_jaw"/></visual>
    <visual><origin xyz="0 -0.035 0.115"/><geometry><box size="0.03 0.015 0.05"/></geometry><material name="tool_jaw"/></visual>
  </link>
  <joint name="gripper-grip_a" type="fixed"><parent link="gripper"/><child link="grip_a"/><origin xyz="0 0 0.125"/></joint>
  <link name="grip_a"/>"#
        }
        // Two grippers side by side: a raw part in, a finished one out, in
        // one visit to the machine.
        Some("이중 그리퍼") => {
            r#"
  <joint name="tool0-gripper" type="fixed"><parent link="tool0"/><child link="gripper"/></joint>
  <link name="gripper">
    <visual><origin xyz="0 0 0.04"/><geometry><box size="0.09 0.24 0.08"/></geometry><material name="tool_body"/></visual>
    <visual><origin xyz="0 0.07 0.105"/><geometry><box size="0.07 0.07 0.05"/></geometry><material name="tool_body"/></visual>
    <visual><origin xyz="0 -0.07 0.105"/><geometry><box size="0.07 0.07 0.05"/></geometry><material name="tool_body"/></visual>
    <visual><origin xyz="0.045 0.07 0.165"/><geometry><box size="0.015 0.03 0.07"/></geometry><material name="tool_jaw"/></visual>
    <visual><origin xyz="-0.045 0.07 0.165"/><geometry><box size="0.015 0.03 0.07"/></geometry><material name="tool_jaw"/></visual>
    <visual><origin xyz="0.045 -0.07 0.165"/><geometry><box size="0.015 0.03 0.07"/></geometry><material name="tool_jaw"/></visual>
    <visual><origin xyz="-0.045 -0.07 0.165"/><geometry><box size="0.015 0.03 0.07"/></geometry><material name="tool_jaw"/></visual>
  </link>
  <joint name="gripper-grip_a" type="fixed"><parent link="gripper"/><child link="grip_a"/><origin xyz="0 0.07 0.17"/></joint>
  <link name="grip_a"/>
  <joint name="gripper-grip_b" type="fixed"><parent link="gripper"/><child link="grip_b"/><origin xyz="0 -0.07 0.17"/></joint>
  <link name="grip_b"/>"#
        }
        // A plate with four suction cups, for flat parts and boxes.
        Some("진공 그리퍼") => {
            r#"
  <joint name="tool0-gripper" type="fixed"><parent link="tool0"/><child link="gripper"/></joint>
  <link name="gripper">
    <visual><origin xyz="0 0 0.03"/><geometry><cylinder radius="0.03" length="0.06"/></geometry><material name="tool_body"/></visual>
    <visual><origin xyz="0 0 0.0675"/><geometry><box size="0.2 0.15 0.015"/></geometry><material name="tool_body"/></visual>
    <visual><origin xyz="0.07 0.05 0.09"/><geometry><cylinder radius="0.02" length="0.03"/></geometry><material name="tool_cup"/></visual>
    <visual><origin xyz="-0.07 0.05 0.09"/><geometry><cylinder radius="0.02" length="0.03"/></geometry><material name="tool_cup"/></visual>
    <visual><origin xyz="0.07 -0.05 0.09"/><geometry><cylinder radius="0.02" length="0.03"/></geometry><material name="tool_cup"/></visual>
    <visual><origin xyz="-0.07 -0.05 0.09"/><geometry><cylinder radius="0.02" length="0.03"/></geometry><material name="tool_cup"/></visual>
  </link>
  <joint name="gripper-grip_a" type="fixed"><parent link="gripper"/><child link="grip_a"/><origin xyz="0 0 0.105"/></joint>
  <link name="grip_a"/>"#
        }
        // A compliant deburring spindle on the flange's axis, its burr's
        // tip 250 mm out.
        Some("디버링 스핀들") => {
            r#"
  <joint name="tool0-spindle" type="fixed"><parent link="tool0"/><child link="spindle"/></joint>
  <link name="spindle">
    <visual><origin xyz="0 0 0.01"/><geometry><cylinder radius="0.045" length="0.02"/></geometry><material name="tool_body"/></visual>
    <visual><origin xyz="0 0 0.12"/><geometry><cylinder radius="0.035" length="0.2"/></geometry><material name="tool_body"/></visual>
    <visual><origin xyz="0 0 0.235"/><geometry><cylinder radius="0.004" length="0.03"/></geometry><material name="tool_jaw"/></visual>
  </link>
  <joint name="spindle-tcp" type="fixed"><parent link="spindle"/><child link="tcp"/><origin xyz="0 0 0.25"/></joint>
  <link name="tcp"/>"#
        }
        // An arc welding torch: a neck on the flange, the gooseneck bent
        // 22° off it, 15 mm wire stick-out past the nozzle.
        Some("용접 토치") => {
            r#"
  <joint name="tool0-torch" type="fixed"><parent link="tool0"/><child link="torch"/></joint>
  <link name="torch">
    <visual><origin xyz="0 0 0.06"/><geometry><cylinder radius="0.025" length="0.12"/></geometry><material name="tool_body"/></visual>
    <visual><origin xyz="0.0468 0 0.2359" rpy="0 0.384 0"/><geometry><cylinder radius="0.015" length="0.25"/></geometry><material name="tool_body"/></visual>
    <visual><origin xyz="0.0993 0 0.3657" rpy="0 0.384 0"/><geometry><cylinder radius="0.009" length="0.03"/></geometry><material name="tool_jaw"/></visual>
  </link>
  <joint name="torch-tcp" type="fixed"><parent link="torch"/><child link="tcp"/><origin xyz="0.1105 0 0.3935" rpy="0 0.384 0"/></joint>
  <link name="tcp"/>"#
        }
        _ => "",
    };
    if shapes.is_empty() {
        String::new()
    } else {
        format!("  {body}{shapes}\n")
    }
}

fn build(item: &Item) -> Result<Built, String> {
    let mut doc = Document::new();
    let mut roles = Vec::new();
    let mut props: Vec<(ObjectId, Value)> = Vec::new();
    let mut root_link = None;
    match item.template.as_str() {
        "ur10e_tending"
        | "ur5e"
        | "ur3e"
        | "ur16e"
        | "glass_robot"
        | "irb1600_tending"
        | "irb1600_track"
        | "m1013_tending"
        | "lrmate200id7l_tending" => {
            // Each at rest, the tool down: the pose a tending robot waits in.
            let (urdf, rest): (&str, &[(&str, f64)]) = match item.template.as_str() {
                "ur5e" => (include_str!("../library/ur5e.urdf"), UR_REST),
                "ur3e" => (include_str!("../library/ur3e.urdf"), UR_REST),
                "ur16e" => (include_str!("../library/ur16e.urdf"), UR_REST),
                // The fab's glass robot: the arms folded back over its column.
                "glass_robot" => (
                    include_str!("../library/glass_robot.urdf"),
                    &[("joint_3", -1.45), ("joint_4", 2.9), ("joint_5", -1.45)],
                ),
                "irb1600_tending" => (
                    include_str!("../library/irb1600_tending.urdf"),
                    &[("joint_5", std::f64::consts::FRAC_PI_2)],
                ),
                "irb1600_track" => (
                    include_str!("../library/irb1600_track.urdf"),
                    &[("joint_5", std::f64::consts::FRAC_PI_2)],
                ),
                // Doosan's: the forearm level, the tool down.
                "m1013_tending" => (
                    include_str!("../library/m1013_tending.urdf"),
                    &[
                        ("joint_3", std::f64::consts::FRAC_PI_2),
                        ("joint_5", std::f64::consts::FRAC_PI_2),
                    ],
                ),
                // FANUC's: the forearm level, the faceplate down.
                "lrmate200id7l_tending" => (
                    include_str!("../library/lrmate200id7l.urdf"),
                    &[("joint_5", -std::f64::consts::FRAC_PI_2)],
                ),
                _ => (include_str!("../library/ur10e_tending.urdf"), UR_REST),
            };
            // Its tool on its flange, `tool0`.
            let tool = tool_urdf(item.param("tool").round() as usize);
            let urdf = urdf.replacen("</robot>", &format!("{tool}</robot>"), 1);
            let urdf = urdf.as_str();
            let none = |_: &Path| -> Result<ImportScene, String> {
                Ok(ImportScene::new(SourceMetadata::new("none")))
            };
            let robot = kreate_io::urdf::parse_urdf(urdf, Path::new("."), &none)
                .map_err(|e| e.to_string())?;
            kreate_io::build::build_into(&robot, &mut doc);
            let named = |doc: &Document, n: &str| {
                doc.objects().find(|(_, o)| o.name == n).map(|(id, _)| id)
            };
            // The robot's root: its track's, if it rides one.
            root_link = named(&doc, "track_base").or_else(|| named(&doc, "base_link"));
            for grip in ["grip_a", "grip_b"] {
                if let Some(id) = named(&doc, grip) {
                    roles.push((id, Kind::Gripper));
                }
            }
            for &(joint, q) in rest {
                if let Some(id) = named(&doc, joint) {
                    if let Some(RobotPart::Joint(j)) = doc.object(id).and_then(|o| o.robot.clone())
                    {
                        doc.object_mut(id).unwrap().transform = j.place(q);
                    }
                }
            }
            // A glass robot's sheet, shown only while it carries one.
            if let Some(id) = named(&doc, "glass") {
                doc.object_mut(id).unwrap().transform.scale = DVec3::splat(crate::cell::NO_GLASS);
            }
        }
        "cnc_lathe" | "cnc_vmc" => {
            let c = Colours::new(&mut doc);
            let machine = cnc(&mut doc, &c, item, item.template == "cnc_vmc");
            roles.push((machine, Kind::Cnc));
        }
        "infeed_station" | "outfeed_station" => {
            let c = Colours::new(&mut doc);
            let (h, w, d) = (
                item.param("height"),
                item.param("plate_w"),
                item.param("plate_d"),
            );
            // A steel table: its top, four legs, a shelf low down.
            let (tw, td) = (w + 0.05, d + 0.05);
            block(
                &mut doc,
                "table",
                [tw, td, 0.05],
                [0.0, 0.0, h - 0.045],
                c.table,
                None,
            );
            for (k, (sx, sy)) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
                .into_iter()
                .enumerate()
            {
                block(
                    &mut doc,
                    &format!("leg{k}"),
                    [0.05, 0.05, h - 0.07],
                    [
                        sx * (tw / 2.0 - 0.04),
                        sy * (td / 2.0 - 0.04),
                        (h - 0.07) / 2.0,
                    ],
                    c.steel,
                    None,
                );
            }
            block(
                &mut doc,
                "shelf",
                [tw - 0.04, td - 0.04, 0.02],
                [0.0, 0.0, 0.2],
                c.table,
                None,
            );
            let plate = block(
                &mut doc,
                "pallet",
                [w, d, 0.02],
                [0.0, 0.0, h - 0.01],
                c.pallet,
                None,
            );
            let kind = if item.template == "infeed_station" {
                Kind::Infeed
            } else {
                Kind::Outfeed
            };
            roles.push((plate, kind));
        }
        "conveyor" => {
            let c = Colours::new(&mut doc);
            let belt = conveyor(
                &mut doc,
                &c,
                item.param("length"),
                item.param("width"),
                item.param("height"),
            );
            roles.push((belt, Kind::Conveyor));
        }
        "corner_conveyor" => {
            let c = Colours::new(&mut doc);
            let belt = corner_conveyor(
                &mut doc,
                &c,
                item.corner(),
                item.param("width"),
                item.param("height"),
            );
            roles.push((belt, Kind::Conveyor));
        }
        "injection_molder" => {
            let c = Colours::new(&mut doc);
            let machine = molder(
                &mut doc,
                &c,
                item.param("length"),
                item.param("width"),
                item.param("height"),
            );
            roles.push((machine, Kind::Molder));
        }
        "amr" => {
            let c = Colours::new(&mut doc);
            let amr = amr(
                &mut doc,
                &c,
                item.param("length"),
                item.param("width"),
                item.param("height"),
            );
            if item.param("arm").round() as usize == 1 {
                amr_arm(
                    &mut doc,
                    &c,
                    item.param("length"),
                    item.param("height"),
                    amr,
                );
            }
            roles.push((amr, Kind::Amr));
        }
        "positioner" => {
            let c = Colours::new(&mut doc);
            let positioner = turntable(&mut doc, &c, item.param("diameter"), item.param("height"));
            roles.push((positioner, Kind::Positioner));
        }
        "operator" => {
            // A person at work, 1.75 m, facing +X (`interior::person`).
            let person = doc.add_object(Object::new("operator", ObjectData::Empty));
            interior::person(&mut doc, Some(person));
            roles.push((person, Kind::Operator));
            props.push((person, json!({ "speed": item.param("speed") })));
        }
        "flow_rack" => {
            let c = Colours::new(&mut doc);
            let rack = doc.add_object(Object::new("rack", ObjectData::Empty));
            let m = Some(rack);
            let levels = item.param("levels").round().clamp(1.0, 8.0) as usize;
            let slide = item.param("style").round() as usize == 1;
            // A slide rack's shelves further apart, the lowest at a waist's
            // height, where it is picked from.
            // As wide as asked: a slide rack's five lanes in its middle,
            // its posts as far out as it is wide — clear of a robot's arm
            // swinging past.
            let (w, d) = (item.param("width"), 0.5);
            let (first, step, top) = if slide {
                (0.6, 0.7, 0.3)
            } else {
                (0.1, 0.45, 0.45)
            };
            let h = first + step * (levels - 1) as f64 + top;
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                block(
                    &mut doc,
                    &format!("post_{x}{y}"),
                    [0.04, 0.04, h],
                    [x * (w / 2.0 - 0.02), y * (d / 2.0 - 0.02), h / 2.0],
                    c.steel,
                    m,
                );
            }
            for k in 0..levels {
                let z = first + step * k as f64;
                block(
                    &mut doc,
                    &format!("shelf_{k}"),
                    [w, d, 0.03],
                    [0.0, 0.0, z],
                    if slide { c.steel } else { c.pallet },
                    m,
                );
                if !slide {
                    continue;
                }
                // A slide rack's shelf: five roller lanes front to back,
                // guides between them, a stop along its front (−Y) and its
                // side rails' blue.
                for g in 0..6 {
                    let x = (g as f64 - 2.5) * crate::cell::flow::BLOCK_PITCH;
                    block(
                        &mut doc,
                        &format!("guide_{k}_{g}"),
                        [0.012, d - 0.04, 0.012],
                        [x, 0.0, z + 0.021],
                        c.dark,
                        m,
                    );
                }
                block(
                    &mut doc,
                    &format!("stop_{k}"),
                    [w - 0.08, 0.015, 0.02],
                    [0.0, -d / 2.0 + 0.01, z + 0.025],
                    c.accent,
                    m,
                );
                for y in [-1.0, 1.0] {
                    block(
                        &mut doc,
                        &format!("rail_{k}_{y}"),
                        [w, 0.03, 0.05],
                        [0.0, y * (d / 2.0 - 0.015), z - 0.01],
                        c.body,
                        m,
                    );
                }
            }
            roles.push((rack, Kind::Buffer));
            props.push((rack, json!({ "capacity": item.param("capacity") })));
        }
        "flow_source" | "flow_station" | "flow_buffer" | "flow_sink" => {
            let c = Colours::new(&mut doc);
            // A table of its own size and colour; its top where parts stand.
            // Or a mark on the floor, a car body's size, 2 cm thick; or a
            // tool's load port, where a FOUP is set down, 0.9 m up; or a
            // jig, 0.3 m square and as high, of steel.
            let (name, mut size, mut colour, kind) = match item.template.as_str() {
                "flow_source" => ("source", [0.6, 0.6, 0.8], c.accent, Kind::Source),
                "flow_station" => ("station", [1.0, 0.8, 0.9], c.machine, Kind::Station),
                "flow_buffer" => ("buffer", [1.2, 0.5, 0.6], c.pallet, Kind::Buffer),
                _ => ("sink", [0.6, 0.6, 0.7], c.dark, Kind::Sink),
            };
            let base = item.param("base").round() as usize;
            match base {
                1 => size = [5.0, 2.4, 0.02],
                2 => size = [0.5, 0.5, 0.9],
                3 => {
                    size = [0.3, 0.3, 0.9];
                    colour = c.steel;
                }
                _ => {}
            }
            let table = if base == 0 {
                // A table: its top, of its colour, where parts stand; what
                // holds it up beside it, not below it, so the top is still
                // where they stand (see `Cell::dock`).
                let top = block(
                    &mut doc,
                    name,
                    [size[0], size[1], 0.05],
                    [0.0, 0.0, size[2] - 0.025],
                    colour,
                    None,
                );
                flow_table(&mut doc, &c, kind, size);
                top
            } else {
                block(
                    &mut doc,
                    name,
                    size,
                    [0.0, 0.0, size[2] / 2.0],
                    colour,
                    None,
                )
            };
            roles.push((table, kind));
            let settings = match kind {
                Kind::Source => json!({ "feed": item.param("feed"), "look": item.param("look") }),
                Kind::Station => json!({
                    "cycle": item.param("cycle"),
                    "takes": item.param("takes"),
                    "makes": item.param("makes"),
                    "look": item.param("look"),
                }),
                Kind::Buffer => json!({ "capacity": item.param("capacity") }),
                _ => json!({}),
            };
            props.push((table, settings));
        }
        "photo_sensor" => {
            let c = Colours::new(&mut doc);
            let h = item.param("height");
            // The sensor's head at the beam's height, the beam along its X.
            let sensor = doc.add_object(Object::new("photo_sensor", ObjectData::Empty));
            doc.object_mut(sensor).unwrap().transform.translation = DVec3::new(0.0, 0.0, h);
            let s = Some(sensor);
            block(
                &mut doc,
                "head",
                [0.03, 0.04, 0.05],
                [0.0, 0.0, 0.0],
                c.accent,
                s,
            );
            post(
                &mut doc,
                "pole",
                0.01,
                h - 0.025,
                [0.0, 0.0, -0.025 - (h - 0.025) / 2.0],
                c.steel,
                s,
            );
            roles.push((sensor, Kind::Sensor));
            props.push((sensor, json!({ "axis": 0, "travel": item.param("range") })));
        }
        "stopper" => {
            let c = Colours::new(&mut doc);
            let h = item.param("height");
            // Its body under the belt; the pin's top just below the belt's
            // top, rising through it.
            block(
                &mut doc,
                "stopper_body",
                [0.06, 0.12, h - 0.07],
                [0.0, 0.0, (h - 0.07) / 2.0],
                c.dark,
                None,
            );
            let pin = block(
                &mut doc,
                "pin",
                [0.02, 0.1, 0.04],
                [0.0, 0.0, h - 0.025],
                c.accent,
                None,
            );
            roles.push((pin, Kind::Actuator));
            props.push((
                pin,
                json!({ "axis": 2, "travel": item.param("stroke"), "door": item.param("time") }),
            ));
        }
        "lifter" => {
            let c = Colours::new(&mut doc);
            let (h, size) = (item.param("height"), item.param("size"));
            block(
                &mut doc,
                "lifter_base",
                [size * 0.6, size * 0.6, h - 0.06],
                [0.0, 0.0, (h - 0.06) / 2.0],
                c.dark,
                None,
            );
            let table = block(
                &mut doc,
                "lift_table",
                [size, size, 0.04],
                [0.0, 0.0, h - 0.02],
                c.table,
                None,
            );
            roles.push((table, Kind::Actuator));
            props.push((
                table,
                json!({ "axis": 2, "travel": item.param("stroke"), "door": item.param("time") }),
            ));
        }
        "linear_axis" => {
            let c = Colours::new(&mut doc);
            let (l, h) = (item.param("length"), item.param("height"));
            let stroke = item.param("stroke").min(l - 0.2).max(0.05);
            block(
                &mut doc,
                "rail",
                [l, 0.2, h - 0.06],
                [0.0, 0.0, (h - 0.06) / 2.0],
                c.steel,
                None,
            );
            // The carriage at the rail's start, travelling towards +X.
            let carriage = block(
                &mut doc,
                "carriage",
                [0.3, 0.3, 0.06],
                [-l / 2.0 + 0.15, 0.0, h - 0.03],
                c.accent,
                None,
            );
            roles.push((carriage, Kind::Actuator));
            props.push((
                carriage,
                json!({ "axis": 0, "travel": stroke, "door": item.param("time") }),
            ));
        }
        "rotary_axis" => {
            let c = Colours::new(&mut doc);
            let (d, h) = (item.param("diameter"), item.param("height"));
            post(
                &mut doc,
                "rotary_base",
                d * 0.3,
                h - 0.04,
                [0.0, 0.0, (h - 0.04) / 2.0],
                c.dark,
                None,
            );
            let disc = post(
                &mut doc,
                "disc",
                d / 2.0,
                0.04,
                [0.0, 0.0, h - 0.02],
                c.table,
                None,
            );
            // A mark on the disc, to see it turn.
            block(
                &mut doc,
                "mark",
                [d * 0.4, 0.03, 0.005],
                [d * 0.2, 0.0, 0.0225],
                c.accent,
                Some(disc),
            );
            roles.push((disc, Kind::Actuator));
            props.push((
                disc,
                json!({
                    "swing": 1,
                    "axis": 2,
                    "angle": item.param("angle").to_radians(),
                    "point": [0.0, 0.0, 0.0],
                    "door": item.param("time"),
                }),
            ));
        }
        "amr_stop" => {
            let c = Colours::new(&mut doc);
            let stop = amr_stop(&mut doc, &c, item.param("length"), item.param("width"));
            roles.push((stop, Kind::Stop));
        }
        "pedestal" => {
            let c = Colours::new(&mut doc);
            let (h, s) = (item.param("height"), item.param("size"));
            // A column on a base plate bolted down, a plate on top for the
            // robot.
            block(
                &mut doc,
                "pedestal",
                [s * 0.75, s * 0.75, h - 0.05],
                [0.0, 0.0, h / 2.0],
                c.trim,
                None,
            );
            block(
                &mut doc,
                "plate_top",
                [s, s, 0.025],
                [0.0, 0.0, h - 0.0125],
                c.steel,
                None,
            );
            block(
                &mut doc,
                "plate_base",
                [s + 0.12, s + 0.12, 0.025],
                [0.0, 0.0, 0.0125],
                c.steel,
                None,
            );
            for (k, (sx, sy)) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
                .into_iter()
                .enumerate()
            {
                let at = (s + 0.12) / 2.0 - 0.04;
                post(
                    &mut doc,
                    &format!("bolt{k}"),
                    0.012,
                    0.04,
                    [sx * at, sy * at, 0.045],
                    c.dark,
                    None,
                );
            }
        }
        "fence" => {
            let c = Colours::new(&mut doc);
            let (l, w, h) = (
                item.param("length"),
                item.param("width"),
                item.param("height"),
            );
            fence(&mut doc, &c, l, w, h);
        }
        key if interior::KEYS.contains(&key) => interior::build(&mut doc, item),
        key if automotive::KEYS.contains(&key) => automotive::build(&mut doc, item),
        key if beverage::KEYS.contains(&key) => beverage::build(&mut doc, item),
        key if blocks::KEYS.contains(&key) => blocks::build(&mut doc, item),
        key if refinery::KEYS.contains(&key) => refinery::build(&mut doc, item),
        key if display::KEYS.contains(&key) => display::build(&mut doc, item),
        key if semiconductor::KEYS.contains(&key) => semiconductor::build(&mut doc, item),
        other => return Err(format!("no template {other:?}")),
    }
    let order = doc.hierarchy().into_iter().map(|(id, _)| id).collect();
    Ok(Built {
        doc,
        order,
        roles,
        root_link,
        props,
    })
}

struct Colours {
    machine: MaterialId,
    door: MaterialId,
    steel: MaterialId,
    table: MaterialId,
    pallet: MaterialId,
    dark: MaterialId,
    fence: MaterialId,
    belt: MaterialId,
    body: MaterialId,
    accent: MaterialId,
    /// A machine's darker trim: its plinth, its upper band.
    trim: MaterialId,
    /// Window glass, dark and glossy.
    glass: MaterialId,
    /// A signal tower's lamps, and an emergency stop.
    red: MaterialId,
    amber: MaterialId,
    green: MaterialId,
}

impl Colours {
    fn new(doc: &mut Document) -> Self {
        // Each its colour, how metallic and how rough: paint a satin sheen,
        // machined steel bright, rubber and cast iron dull.
        let mut colour = |name: &str, rgb: [f32; 3], metallic: f32, roughness: f32| {
            doc.add_material(Material {
                name: name.into(),
                base_color: SceneRgb::new(rgb[0], rgb[1], rgb[2]),
                metallic,
                roughness,
                ..Material::default()
            })
        };
        Self {
            machine: colour("machine", [0.86, 0.87, 0.88], 0.0, 0.42),
            door: colour("door", [0.32, 0.40, 0.50], 0.2, 0.35),
            steel: colour("steel", [0.72, 0.74, 0.78], 0.9, 0.3),
            table: colour("table", [0.28, 0.30, 0.33], 0.5, 0.55),
            pallet: colour("pallet", [0.20, 0.45, 0.75], 0.0, 0.5),
            dark: colour("dark", [0.12, 0.13, 0.15], 0.0, 0.6),
            fence: colour("fence", [0.95, 0.75, 0.10], 0.0, 0.45),
            belt: colour("belt", [0.06, 0.06, 0.07], 0.0, 0.9),
            body: colour("body", [0.93, 0.93, 0.91], 0.0, 0.45),
            accent: colour("accent", [0.95, 0.45, 0.12], 0.0, 0.45),
            trim: colour("trim", [0.30, 0.33, 0.37], 0.1, 0.5),
            glass: colour("glass", [0.12, 0.16, 0.20], 0.5, 0.1),
            red: colour("red", [0.80, 0.08, 0.06], 0.0, 0.35),
            amber: colour("amber", [0.95, 0.55, 0.05], 0.0, 0.35),
            green: colour("green", [0.10, 0.65, 0.20], 0.0, 0.35),
        }
    }
}

/// What holds a process flow table's top up, the top `size` across and
/// `size[2]` high: four legs and a shelf low down; on castors, a cart, for
/// a source or a sink; rollers across a buffer's top; a signal light at a
/// station's back corner.
fn flow_table(doc: &mut Document, c: &Colours, kind: Kind, size: [f64; 3]) {
    let [w, d, h] = size;
    let cart = matches!(kind, Kind::Source | Kind::Sink);
    let lift = if cart { 0.12 } else { 0.0 };
    for (k, (sx, sy)) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
        .into_iter()
        .enumerate()
    {
        let (x, y) = (sx * (w / 2.0 - 0.04), sy * (d / 2.0 - 0.04));
        block(
            doc,
            &format!("leg{k}"),
            [0.04, 0.04, h - 0.05 - lift],
            [x, y, lift + (h - 0.05 - lift) / 2.0],
            c.steel,
            None,
        );
        if cart {
            block(
                doc,
                &format!("castor_mount{k}"),
                [0.06, 0.06, 0.02],
                [x, y, lift - 0.01],
                c.steel,
                None,
            );
            bar(
                doc,
                &format!("castor{k}"),
                0.045,
                0.03,
                [x, y, 0.045],
                true,
                c.belt,
                None,
            );
        }
    }
    block(
        doc,
        "shelf",
        [w - 0.04, d - 0.04, 0.02],
        [0.0, 0.0, lift + 0.15],
        c.table,
        None,
    );
    match kind {
        Kind::Buffer => {
            // Rollers across the top, a hand apart, flush with it.
            let n = ((w / 0.1).floor() as usize).max(2);
            for i in 0..n {
                let x = -w / 2.0 + w * (i as f64 + 0.5) / n as f64;
                block(
                    doc,
                    &format!("roller{i}"),
                    [0.03, d - 0.04, 0.002],
                    [x, 0.0, h + 0.001],
                    c.steel,
                    None,
                );
            }
        }
        Kind::Station => {
            let (x, y) = (w / 2.0 - 0.06, d / 2.0 - 0.06);
            post(doc, "tower", 0.012, 0.3, [x, y, h + 0.15], c.steel, None);
            for (k, (name, colour)) in [
                ("lamp_green", c.green),
                ("lamp_amber", c.amber),
                ("lamp_red", c.red),
            ]
            .into_iter()
            .enumerate()
            {
                post(
                    doc,
                    name,
                    0.03,
                    0.05,
                    [x, y, h + 0.325 + 0.052 * k as f64],
                    colour,
                    None,
                );
            }
        }
        _ => {}
    }
}

/// A box `size` across on `on`, its centre `offset` from `on`'s: it moves
/// with `on` — a window and a handle on a door that slides. Parented as
/// Kreate parents, the parent's place and scale then undone, so it keeps
/// its own size whatever `on` is scaled by.
fn block_on(
    doc: &mut Document,
    name: &str,
    size: [f64; 3],
    offset: [f64; 3],
    colour: MaterialId,
    on: ObjectId,
) -> ObjectId {
    let at = doc.world_transform(on).translation + DVec3::from_array(offset);
    block(doc, name, size, at.to_array(), colour, Some(on))
}

/// A box `size` across, its centre at `centre`, under `parent` if given.
fn block(
    doc: &mut Document,
    name: &str,
    size: [f64; 3],
    centre: [f64; 3],
    colour: MaterialId,
    parent: Option<ObjectId>,
) -> ObjectId {
    let id = doc.add_mesh_object(name, kreate_mesh::primitives::cube(1.0));
    paint(doc, id, colour);
    let o = doc.object_mut(id).unwrap();
    o.transform.scale = DVec3::from_array(size);
    o.transform.translation = DVec3::from_array(centre);
    if parent.is_some() {
        doc.set_parent(id, parent).unwrap();
    }
    id
}

/// An upright cylinder, its centre at `centre`.
fn post(
    doc: &mut Document,
    name: &str,
    radius: f64,
    height: f64,
    centre: [f64; 3],
    colour: MaterialId,
    parent: Option<ObjectId>,
) -> ObjectId {
    let id = doc.add_mesh_object(
        name,
        kreate_mesh::primitives::cylinder(radius as f32, height as f32, 32),
    );
    paint(doc, id, colour);
    doc.object_mut(id).unwrap().transform.translation = DVec3::from_array(centre);
    if parent.is_some() {
        doc.set_parent(id, parent).unwrap();
    }
    id
}

/// A cylinder lying along X (`along_x`) or else Y, its centre at `centre`.
#[allow(clippy::too_many_arguments)]
fn bar(
    doc: &mut Document,
    name: &str,
    radius: f64,
    length: f64,
    centre: [f64; 3],
    along_x: bool,
    colour: MaterialId,
    parent: Option<ObjectId>,
) -> ObjectId {
    let id = post(doc, name, radius, length, centre, colour, parent);
    doc.object_mut(id).unwrap().transform.rotation = if along_x {
        DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2)
    } else {
        DQuat::from_rotation_x(std::f64::consts::FRAC_PI_2)
    };
    id
}

fn paint(doc: &mut Document, id: ObjectId, colour: MaterialId) {
    if let Some(mesh) = doc.object(id).and_then(|o| o.mesh()) {
        doc.set_mesh_slot(mesh, 0, Some(colour));
    }
}

/// A small CNC machine, its front at y = 0 facing −Y, centred on x: a
/// cabinet with a working space open at the front behind a sliding door,
/// and a chuck on the working space's floor. The machine is the returned
/// empty; its door and chuck are named so (see `crate::cell`).
fn cnc(doc: &mut Document, c: &Colours, item: &Item, vise: bool) -> ObjectId {
    let machine = doc.add_object(Object::new("machine", ObjectData::Empty));
    let m = Some(machine);
    let (w, d, h) = (
        item.param("width"),
        item.param("depth"),
        item.param("height"),
    );
    let opening = item.param("opening").min(w - 0.2);
    let floor = 0.85;
    let roof = (h - 0.35).max(floor + 0.4);
    let side = (w - opening) / 2.0;
    let mid = (floor + roof) / 2.0;
    let tall = roof - floor;
    let space = (d - 0.7).max(0.4);
    block(
        doc,
        "base",
        [w, d, floor],
        [0.0, d / 2.0, floor / 2.0],
        c.machine,
        m,
    );
    block(
        doc,
        "top",
        [w, d, h - roof],
        [0.0, d / 2.0, (roof + h) / 2.0],
        c.machine,
        m,
    );
    block(
        doc,
        "left",
        [side, d, tall],
        [-(opening + side) / 2.0, d / 2.0, mid],
        c.machine,
        m,
    );
    block(
        doc,
        "right",
        [side, d, tall],
        [(opening + side) / 2.0, d / 2.0, mid],
        c.machine,
        m,
    );
    block(
        doc,
        "back",
        [opening, d - space, tall],
        [0.0, space + (d - space) / 2.0, mid],
        c.machine,
        m,
    );
    // Its front two-toned: a dark plinth at the floor, a band across the
    // top, as machine tools are painted.
    block(
        doc,
        "plinth",
        [w + 0.01, d + 0.01, 0.12],
        [0.0, d / 2.0, 0.06],
        c.trim,
        m,
    );
    block(
        doc,
        "band",
        [w + 0.01, 0.012, (h - roof) * 0.7],
        [0.0, -0.006, h - (h - roof) * 0.35],
        c.trim,
        m,
    );
    // The operator's panel on the right, hung on its arm from the top band,
    // in front of the door's way as it slides aside: a screen, its keys,
    // and a red stop.
    let (px, pz) = (opening / 2.0 + side / 2.0, (roof + floor) / 2.0 + 0.1);
    block(doc, "panel", [0.38, 0.08, 0.55], [px, -0.09, pz], c.trim, m);
    let (arm_lo, arm_hi) = (pz + 0.275, h - 0.05);
    post(
        doc,
        "arm",
        0.025,
        arm_hi - arm_lo,
        [px, -0.09, (arm_lo + arm_hi) / 2.0],
        c.steel,
        m,
    );
    block(
        doc,
        "arm_foot",
        [0.05, 0.09, 0.05],
        [px, -0.045, arm_hi],
        c.steel,
        m,
    );
    block(
        doc,
        "screen",
        [0.30, 0.01, 0.22],
        [px, -0.135, pz + 0.12],
        c.glass,
        m,
    );
    block(
        doc,
        "keys",
        [0.30, 0.01, 0.16],
        [px, -0.135, pz - 0.1],
        c.dark,
        m,
    );
    bar(
        doc,
        "estop",
        0.025,
        0.03,
        [px + 0.11, -0.15, pz - 0.22],
        false,
        c.red,
        m,
    );
    // A signal tower on the roof, at the back: green, amber, red.
    let (tx, ty) = (w / 2.0 - 0.15, d - 0.2);
    post(doc, "tower", 0.012, 0.12, [tx, ty, h + 0.06], c.steel, m);
    for (k, (name, colour)) in [
        ("lamp_green", c.green),
        ("lamp_amber", c.amber),
        ("lamp_red", c.red),
    ]
    .into_iter()
    .enumerate()
    {
        post(
            doc,
            name,
            0.035,
            0.06,
            [tx, ty, h + 0.15 + 0.062 * k as f64],
            colour,
            m,
        );
    }
    // The chip conveyor, out of its back, rising to a bin's height.
    block(
        doc,
        "chips",
        [0.35, 0.7, 0.9],
        [-w / 2.0 + 0.3, d + 0.35, 0.45],
        c.trim,
        m,
    );
    if vise {
        // A machining centre: its table, and the vise on it the part is
        // clamped in (where a lathe has its chuck); its spindle head over
        // them, up out of the way.
        let table = (opening - 0.1).min(0.9);
        block(
            doc,
            "table",
            [table, 0.45, 0.05],
            [0.0, 0.45, floor + 0.025],
            c.steel,
            m,
        );
        block(
            doc,
            "chuck",
            [0.25, 0.15, 0.1],
            [0.0, 0.45, floor + 0.1],
            c.dark,
            m,
        );
        block(
            doc,
            "head",
            [0.3, 0.35, 0.25],
            [0.0, 0.55, roof - 0.125],
            c.trim,
            m,
        );
        post(
            doc,
            "spindle",
            0.06,
            0.12,
            [0.0, 0.5, roof - 0.31],
            c.steel,
            m,
        );
    } else {
        post(
            doc,
            "chuck",
            0.09,
            0.12,
            [0.0, 0.35, floor + 0.06],
            c.steel,
            m,
        );
        // The turret, at the back, up out of the way.
        bar(
            doc,
            "turret",
            0.14,
            0.12,
            [0.0, space - 0.1, roof - 0.2],
            false,
            c.steel,
            m,
        );
    }
    // The sliding door: its window and its handle ride with it.
    let door = block(
        doc,
        "door",
        [opening + 0.04, 0.03, tall + 0.04],
        [0.0, -0.02, mid],
        c.door,
        m,
    );
    block_on(
        doc,
        "window",
        [(opening + 0.04) * 0.7, 0.01, tall * 0.55],
        [0.0, -0.016, tall * 0.1],
        c.glass,
        door,
    );
    block_on(
        doc,
        "handle",
        [0.03, 0.04, tall * 0.35],
        [-(opening + 0.04) / 2.0 + 0.06, -0.035, 0.0],
        c.steel,
        door,
    );
    machine
}

/// A belt conveyor `l` long along X, centred on the origin, its belt `w`
/// wide with its top at `h`: side frames, legs at most 1.5 m apart, and a
/// drum at each end. Returns the belt, which carries parts towards +X —
/// or the way its links run (see `Cell::belts`).
fn conveyor(doc: &mut Document, c: &Colours, l: f64, w: f64, h: f64) -> ObjectId {
    let belt = block(
        doc,
        "belt",
        [l, w, 0.02],
        [0.0, 0.0, h - 0.01],
        c.belt,
        None,
    );
    for (side, y) in [("left", -1.0), ("right", 1.0)] {
        let y = y * (w / 2.0 + 0.02);
        block(
            doc,
            &format!("frame_{side}"),
            [l + 0.1, 0.04, 0.14],
            [0.0, y, h - 0.06],
            c.steel,
            None,
        );
        let legs = ((l / 1.5).ceil() as usize).max(1);
        for i in 0..=legs {
            let x = -l / 2.0 + 0.05 + (l - 0.1) * i as f64 / legs as f64;
            block(
                doc,
                &format!("leg_{side}{i}"),
                [0.05, 0.05, h - 0.12],
                [x, y, (h - 0.12) / 2.0],
                c.steel,
                None,
            );
        }
    }
    for (end, x) in [("in", -1.0), ("out", 1.0)] {
        bar(
            doc,
            &format!("drum_{end}"),
            0.05,
            w + 0.02,
            [x * l / 2.0, 0.0, h - 0.05],
            false,
            c.dark,
            None,
        );
    }
    // Each pair of legs braced across low down, each leg on a foot.
    let legs = ((l / 1.5).ceil() as usize).max(1);
    for i in 0..=legs {
        let x = -l / 2.0 + 0.05 + (l - 0.1) * i as f64 / legs as f64;
        block(
            doc,
            &format!("brace{i}"),
            [0.03, w + 0.04, 0.03],
            [x, 0.0, 0.18],
            c.steel,
            None,
        );
        for (side, y) in [("left", -1.0), ("right", 1.0)] {
            block(
                doc,
                &format!("foot_{side}{i}"),
                [0.09, 0.09, 0.015],
                [x, y * (w / 2.0 + 0.02), 0.0075],
                c.dark,
                None,
            );
        }
    }
    // Low guides along the belt's edges, to keep what rides on it on.
    for (side, y) in [("left", -1.0), ("right", 1.0)] {
        block(
            doc,
            &format!("guide_{side}"),
            [l, 0.012, 0.03],
            [0.0, y * (w / 2.0 + 0.006), h + 0.015],
            c.steel,
            None,
        );
    }
    // Its drive at the out end, outside the right frame: a gearbox and its
    // motor hanging below.
    let y = w / 2.0 + 0.04;
    block(
        doc,
        "gearbox",
        [0.12, 0.1, 0.14],
        [l / 2.0 - 0.06, y + 0.05, h - 0.08],
        c.trim,
        None,
    );
    post(
        doc,
        "motor",
        0.055,
        0.22,
        [l / 2.0 - 0.06, y + 0.05, h - 0.26],
        c.trim,
        None,
    );
    belt
}

/// A corner conveyor's way round: the radius to its belt's middle, how far
/// it turns, and which way. Laid out about its own middle: in along +X, at
/// the start, turning left (towards +Y) or right.
#[derive(Clone, Copy, Debug)]
struct Corner {
    radius: f64,
    angle: f64,
    left: bool,
}

impl Corner {
    /// Which side it turns to: 1 left, −1 right.
    fn side(&self) -> f64 {
        if self.left {
            1.0
        } else {
            -1.0
        }
    }

    /// Where it turns about, the in end, before it is set about its middle.
    fn raw(&self, t: f64) -> DVec3 {
        let s = self.side();
        let a = t * self.angle;
        DVec3::new(
            self.radius * a.sin(),
            s * self.radius * (1.0 - a.cos()),
            0.0,
        )
    }

    /// Its middle: halfway between its ends, so it is placed by that.
    fn middle(&self) -> DVec3 {
        (self.raw(0.0) + self.raw(1.0)) / 2.0
    }

    /// The point on its belt's middle `t` of the way round, 0 to 1, on the
    /// floor.
    fn point(&self, t: f64) -> DVec3 {
        self.raw(t) - self.middle()
    }

    /// Where it turns about, on the floor.
    fn pivot(&self) -> DVec3 {
        DVec3::new(0.0, self.side() * self.radius, 0.0) - self.middle()
    }

    /// Which way it runs `t` of the way round.
    fn heading(&self, t: f64) -> DVec3 {
        let a = t * self.angle;
        DVec3::new(a.cos(), self.side() * a.sin(), 0.0)
    }
}

/// A corner conveyor, its belt's top at `h` and `w` wide, turning as
/// `corner` says: the curved belt — named for the way it turns, about its
/// own origin where it turns about (see `Cell::belt_arc`) —, a curved frame
/// each side, legs, and a drum at each end. Returns the belt.
fn corner_conveyor(doc: &mut Document, c: &Colours, corner: Corner, w: f64, h: f64) -> ObjectId {
    let pivot = corner.pivot();
    let steps = ((corner.angle.to_degrees() / 6.0).ceil() as usize).max(4);
    // A ring's sector between radii `r0` and `r1`, `z0` to `z1` high, about
    // the pivot.
    let sector = |r0: f64, r1: f64, z0: f64, z1: f64| {
        let mut positions = Vec::new();
        for k in 0..=steps {
            let t = k as f64 / steps as f64;
            // From the pivot, out to radius r the way the point lies.
            let rel = |r: f64| (corner.point(t) - pivot).normalize() * r;
            for (r, z) in [(r0, z0), (r1, z0), (r1, z1), (r0, z1)] {
                let q = rel(r);
                positions.push(kreate_math::Vec3::new(q.x as f32, q.y as f32, z as f32));
            }
        }
        let mut faces: Vec<Vec<u32>> = Vec::new();
        for k in 0..steps as u32 {
            let (a, b) = (4 * k, 4 * (k + 1));
            for j in 0..4u32 {
                let (j0, j1) = (j, (j + 1) % 4);
                faces.push(vec![a + j0, a + j1, b + j1, b + j0]);
            }
        }
        let end = 4 * steps as u32;
        faces.push(vec![3, 2, 1, 0]);
        faces.push(vec![end, end + 1, end + 2, end + 3]);
        // Wound the same way round whichever way it turns.
        if !corner.left {
            for f in &mut faces {
                f.reverse();
            }
        }
        kreate_mesh::MeshData::from_faces(positions, &faces)
    };
    let r = corner.radius;
    let name = if corner.left {
        "belt_corner_left"
    } else {
        "belt_corner_right"
    };
    let belt = doc.add_mesh_object(name, sector(r - w / 2.0, r + w / 2.0, -0.02, 0.0));
    paint(doc, belt, c.belt);
    doc.object_mut(belt).unwrap().transform.translation = DVec3::new(pivot.x, pivot.y, h);
    for (side, r) in [("inner", r - w / 2.0 - 0.04), ("outer", r + w / 2.0)] {
        let frame = doc.add_mesh_object(format!("frame_{side}"), sector(r, r + 0.04, -0.14, 0.0));
        paint(doc, frame, c.steel);
        doc.object_mut(frame).unwrap().transform.translation =
            DVec3::new(pivot.x, pivot.y, h + 0.01);
        let legs = ((r * corner.angle / 1.5).ceil() as usize).max(1);
        for i in 0..=legs {
            let t = 0.05 + 0.9 * i as f64 / legs as f64;
            let at = pivot + (corner.point(t) - pivot).normalize() * (r + 0.02);
            block(
                doc,
                &format!("leg_{side}{i}"),
                [0.05, 0.05, h - 0.12],
                [at.x, at.y, (h - 0.12) / 2.0],
                c.steel,
                None,
            );
            block(
                doc,
                &format!("foot_{side}{i}"),
                [0.09, 0.09, 0.015],
                [at.x, at.y, 0.0075],
                c.dark,
                None,
            );
        }
    }
    // Braced across low down, as a straight one is.
    let braces = ((r * corner.angle / 1.5).ceil() as usize).max(1);
    for i in 0..=braces {
        let t = 0.05 + 0.9 * i as f64 / braces as f64;
        let at = corner.point(t);
        let way = corner.heading(t);
        let id = block(
            doc,
            &format!("brace{i}"),
            [0.03, w + 0.04, 0.03],
            [at.x, at.y, 0.18],
            c.steel,
            None,
        );
        doc.object_mut(id).unwrap().transform.rotation = DQuat::from_rotation_z(way.y.atan2(way.x));
    }
    // Low guides along the belt's edges.
    for (side, r0) in [("inner", r - w / 2.0 - 0.012), ("outer", r + w / 2.0)] {
        let guide = doc.add_mesh_object(format!("guide_{side}"), sector(r0, r0 + 0.012, 0.0, 0.03));
        paint(doc, guide, c.steel);
        doc.object_mut(guide).unwrap().transform.translation = DVec3::new(pivot.x, pivot.y, h);
    }
    // Its drive at the out end, outside the outer frame.
    {
        let out = (corner.point(1.0) - pivot).normalize();
        let way = corner.heading(1.0);
        let at = pivot + out * (r + w / 2.0 + 0.09) - way * 0.06;
        let id = block(
            doc,
            "gearbox",
            [0.12, 0.1, 0.14],
            [at.x, at.y, h - 0.08],
            c.trim,
            None,
        );
        doc.object_mut(id).unwrap().transform.rotation = DQuat::from_rotation_z(way.y.atan2(way.x));
        post(
            doc,
            "motor",
            0.055,
            0.22,
            [at.x, at.y, h - 0.26],
            c.trim,
            None,
        );
    }
    for (end, t) in [("in", 0.0), ("out", 1.0)] {
        let at = corner.point(t);
        let id = bar(
            doc,
            &format!("drum_{end}"),
            0.05,
            w + 0.02,
            [at.x, at.y, h - 0.05],
            false,
            c.dark,
            None,
        );
        let turn = corner.heading(t);
        doc.object_mut(id).unwrap().transform.rotation =
            DQuat::from_rotation_z(turn.y.atan2(turn.x))
                * doc.object(id).unwrap().transform.rotation;
    }
    belt
}

/// An injection moulding machine `l` long along X, its operator's side at
/// y = 0 facing −Y as a CNC machine's front: a bed, the clamping unit on
/// the left (platens, tie bars, the mould behind its guard), the injection
/// unit on the right (barrel and hopper), and the control panel. The
/// machine is the returned empty; its guard is its `door` and its mould
/// `mould` (see `crate::cell`), the moulded part standing on top of it.
fn molder(doc: &mut Document, c: &Colours, l: f64, w: f64, h: f64) -> ObjectId {
    let machine = doc.add_object(Object::new("machine", ObjectData::Empty));
    let m = Some(machine);
    let bed = 0.9;
    let (x0, y0) = (-l / 2.0, w / 2.0);
    block(doc, "bed", [l, w, bed], [0.0, y0, bed / 2.0], c.body, m);
    // The clamp: a fixed and a moving platen, the mould between.
    let clamp = l * 0.45;
    let tall = (h - bed - 0.35).max(0.6);
    let top = bed + tall;
    for (name, x) in [
        ("platen_end", 0.1),
        ("platen_moving", 0.45),
        ("platen_fixed", clamp - 0.1),
    ] {
        block(
            doc,
            name,
            [0.15, w * 0.75, tall],
            [x0 + x, y0, bed + tall / 2.0],
            c.door,
            m,
        );
    }
    block(
        doc,
        "mould",
        [clamp - 0.75, w * 0.5, tall * 0.5],
        [x0 + (0.55 + clamp - 0.2) / 2.0, y0, bed + tall * 0.25],
        c.steel,
        m,
    );
    for (k, (dy, dz)) in [(-1.0, 0.15), (1.0, 0.15), (-1.0, 0.85), (1.0, 0.85)]
        .iter()
        .enumerate()
    {
        bar(
            doc,
            &format!("tie_bar{k}"),
            0.04,
            clamp - 0.1,
            [x0 + clamp / 2.0, y0 + dy * w * 0.3, bed + tall * dz],
            true,
            c.steel,
            m,
        );
    }
    // The guard over the clamp, on the operator's side: the door the robot
    // reaches in by, its window and handle riding with it.
    let door = block(
        doc,
        "door",
        [clamp, 0.03, tall + 0.2],
        [x0 + clamp / 2.0, -0.02, bed + (tall + 0.2) / 2.0],
        c.accent,
        m,
    );
    block_on(
        doc,
        "window",
        [clamp * 0.7, 0.01, tall * 0.6],
        [0.0, -0.016, 0.05],
        c.glass,
        door,
    );
    block_on(
        doc,
        "handle",
        [0.03, 0.04, tall * 0.4],
        [-clamp / 2.0 + 0.06, -0.035, 0.0],
        c.steel,
        door,
    );
    // A dark plinth along the bed's foot; a signal tower on the injection
    // unit's end.
    block(
        doc,
        "plinth",
        [l + 0.01, w + 0.01, 0.12],
        [0.0, y0, 0.06],
        c.trim,
        m,
    );
    let tx = l / 2.0 - 0.15;
    post(
        doc,
        "tower",
        0.012,
        0.12,
        [tx, w - 0.15, bed + 0.06],
        c.steel,
        m,
    );
    for (k, (name, colour)) in [
        ("lamp_green", c.green),
        ("lamp_amber", c.amber),
        ("lamp_red", c.red),
    ]
    .into_iter()
    .enumerate()
    {
        post(
            doc,
            name,
            0.035,
            0.06,
            [tx, w - 0.15, bed + 0.15 + 0.062 * k as f64],
            colour,
            m,
        );
    }
    // The injection unit: the barrel into the fixed platen, the hopper on it.
    let unit = l - clamp - 0.2;
    bar(
        doc,
        "barrel",
        0.09,
        unit,
        [x0 + clamp + unit / 2.0, y0, bed + tall / 2.0],
        true,
        c.steel,
        m,
    );
    block(
        doc,
        "injection_unit",
        [unit * 0.45, w * 0.55, tall * 0.55],
        [x0 + clamp + unit * 0.7, y0, bed + tall * 0.5],
        c.door,
        m,
    );
    let hopper = (h - top).max(0.3);
    post(
        doc,
        "hopper",
        0.18,
        hopper,
        [x0 + clamp + unit * 0.45, y0, top + hopper / 2.0 - 0.05],
        c.body,
        m,
    );
    // The control panel, out in front of the guard's way as it slides
    // aside: a screen and its keys.
    let px = x0 + clamp + 0.4;
    block(
        doc,
        "panel",
        [0.5, 0.06, 0.6],
        [px, -0.09, bed + 0.5],
        c.trim,
        m,
    );
    block(
        doc,
        "screen",
        [0.4, 0.01, 0.25],
        [px, -0.125, bed + 0.62],
        c.glass,
        m,
    );
    block(
        doc,
        "keys",
        [0.4, 0.01, 0.18],
        [px, -0.125, bed + 0.36],
        c.dark,
        m,
    );
    machine
}

/// An autonomous mobile robot `l` × `w` × `h`, centred on the origin: a
/// body with a top plate to carry a load, a bumper round its foot, drive
/// wheels at its middle and a laser scanner at its front.
fn amr(doc: &mut Document, c: &Colours, l: f64, w: f64, h: f64) -> ObjectId {
    let amr = doc.add_object(Object::new("amr", ObjectData::Empty));
    let m = Some(amr);
    let clearance = 0.04;
    block(
        doc,
        "body",
        [l, w, h - clearance - 0.02],
        [0.0, 0.0, clearance + (h - clearance - 0.02) / 2.0],
        c.body,
        m,
    );
    block(
        doc,
        "top",
        [l - 0.02, w - 0.02, 0.02],
        [0.0, 0.0, h - 0.01],
        c.dark,
        m,
    );
    block(
        doc,
        "bumper",
        [l + 0.02, w + 0.02, 0.06],
        [0.0, 0.0, clearance + 0.05],
        c.dark,
        m,
    );
    block(
        doc,
        "stripe",
        [l + 0.004, w + 0.004, 0.025],
        [0.0, 0.0, h * 0.7],
        c.accent,
        m,
    );
    for (side, y) in [("left", -1.0), ("right", 1.0)] {
        bar(
            doc,
            &format!("wheel_{side}"),
            0.08,
            0.05,
            [0.0, y * (w / 2.0 - 0.03), 0.08],
            false,
            c.belt,
            m,
        );
    }
    post(
        doc,
        "scanner",
        0.04,
        0.06,
        [l / 2.0 - 0.06, 0.0, h + 0.03],
        c.dark,
        m,
    );
    // Safety scanners at two corners, front left and back right, low in
    // the body; status lights along each end; a stop on each side of the
    // top; a display at the back.
    for (name, sx, sy) in [("lidar_front", 1.0, -1.0), ("lidar_back", -1.0, 1.0)] {
        post(
            doc,
            name,
            0.045,
            0.07,
            [
                sx * (l / 2.0 - 0.02),
                sy * (w / 2.0 - 0.02),
                clearance + 0.13,
            ],
            c.dark,
            m,
        );
    }
    for (name, x) in [("light_front", 1.0), ("light_back", -1.0)] {
        block(
            doc,
            name,
            [0.006, w * 0.6, 0.02],
            [x * (l / 2.0 + 0.003), 0.0, h * 0.7],
            c.green,
            m,
        );
    }
    for (name, y) in [("estop_left", -1.0), ("estop_right", 1.0)] {
        post(
            doc,
            name,
            0.02,
            0.02,
            [-l / 2.0 + 0.06, y * (w / 2.0 - 0.06), h + 0.01],
            c.red,
            m,
        );
    }
    block(
        doc,
        "display",
        [0.006, 0.16, 0.08],
        [-l / 2.0 - 0.003, w * 0.25, h * 0.45],
        c.glass,
        m,
    );
    amr
}

/// A jointed arm on the front of an AMR `l` long, its top plate `h` high:
/// a turning base, its upper arm standing up, its forearm reaching back
/// over the plate, and its wrist and two-finger gripper over where a load
/// rides (`fleet`: 0.1 m back from the middle) — as it stands between
/// loading and unloading.
fn amr_arm(doc: &mut Document, c: &Colours, l: f64, h: f64, amr: ObjectId) {
    let m = Some(amr);
    let x = l / 2.0 - 0.15;
    let load = -0.1;
    post(doc, "arm base", 0.075, 0.1, [x, 0.0, h + 0.05], c.dark, m);
    post(
        doc,
        "arm turret",
        0.065,
        0.12,
        [x, 0.0, h + 0.16],
        c.machine,
        m,
    );
    bar(
        doc,
        "arm shoulder",
        0.06,
        0.16,
        [x, 0.0, h + 0.24],
        false,
        c.accent,
        m,
    );
    block(
        doc,
        "arm upper",
        [0.08, 0.08, 0.36],
        [x, 0.0, h + 0.42],
        c.machine,
        m,
    );
    bar(
        doc,
        "arm elbow",
        0.05,
        0.14,
        [x, 0.0, h + 0.6],
        false,
        c.accent,
        m,
    );
    let reach = x - load;
    block(
        doc,
        "arm fore",
        [reach, 0.065, 0.065],
        [(x + load) / 2.0, 0.0, h + 0.6],
        c.machine,
        m,
    );
    post(
        doc,
        "arm wrist",
        0.035,
        0.12,
        [load, 0.0, h + 0.54],
        c.accent,
        m,
    );
    block(
        doc,
        "gripper",
        [0.05, 0.1, 0.04],
        [load, 0.0, h + 0.46],
        c.dark,
        m,
    );
    for y in [-0.045, 0.045] {
        block(
            doc,
            "finger",
            [0.02, 0.012, 0.06],
            [load, y, h + 0.41],
            c.steel,
            m,
        );
    }
}

/// A two-station turntable `d` across, its plate `h` high: a round base,
/// the plate (`top`) turning on it, and a screen across the plate between
/// its two stations.
fn turntable(doc: &mut Document, c: &Colours, d: f64, h: f64) -> ObjectId {
    let table = doc.add_object(Object::new("positioner", ObjectData::Empty));
    let m = Some(table);
    post(
        doc,
        "base",
        d * 0.35,
        h - 0.03,
        [0.0, 0.0, (h - 0.03) / 2.0],
        c.dark,
        m,
    );
    post(doc, "top", d / 2.0, 0.03, [0.0, 0.0, h - 0.015], c.table, m);
    post(doc, "foot", d * 0.42, 0.04, [0.0, 0.0, 0.02], c.trim, m);
    // T-slots across the table, either side of the screen.
    for k in 0..4 {
        let y = d * (k as f64 - 1.5) * 0.2;
        block(
            doc,
            &format!("slot{k}"),
            [
                d * 0.9 * (1.0 - (y / (d / 2.0)).powi(2)).sqrt(),
                0.02,
                0.002,
            ],
            [0.0, y, h],
            c.dark,
            m,
        );
    }
    // The screen between the two stations, in a steel frame.
    block(
        doc,
        "screen",
        [0.02, d * 0.9, 0.5],
        [0.0, 0.0, h + 0.25],
        c.accent,
        m,
    );
    block(
        doc,
        "screen_top",
        [0.04, d * 0.9 + 0.04, 0.03],
        [0.0, 0.0, h + 0.515],
        c.steel,
        m,
    );
    for (name, y) in [("screen_post_a", -1.0), ("screen_post_b", 1.0)] {
        block(
            doc,
            name,
            [0.04, 0.03, 0.53],
            [0.0, y * (d * 0.45 + 0.015), h + 0.265],
            c.steel,
            m,
        );
    }
    table
}

/// Where an AMR stops: a bay pad and frame on the floor its size, and an arrow
/// along +X, the way the AMR faces there. Returns the stop, an empty at its
/// middle.
fn amr_stop(doc: &mut Document, c: &Colours, l: f64, w: f64) -> ObjectId {
    let stop = doc.add_object(Object::new("stop", ObjectData::Empty));
    let s = Some(stop);
    let t = 0.03;
    // Solid floor bay pad so clicking anywhere inside the footprint selects the stop.
    block(
        doc,
        "pad",
        [(l - t * 2.0).max(0.1), (w - t * 2.0).max(0.1), 0.002],
        [0.0, 0.0, 0.001],
        c.trim,
        s,
    );
    for (name, size, at) in [
        ("edge_front", [l, t, 0.004], [0.0, -w / 2.0, 0.002]),
        ("edge_back", [l, t, 0.004], [0.0, w / 2.0, 0.002]),
        ("edge_left", [t, w, 0.004], [-l / 2.0, 0.0, 0.002]),
        ("edge_right", [t, w, 0.004], [l / 2.0, 0.0, 0.002]),
        ("arrow", [l * 0.5, 0.05, 0.005], [0.0, 0.0, 0.003]),
        ("arrow_head", [0.08, 0.16, 0.005], [l * 0.25, 0.0, 0.003]),
    ] {
        block(doc, name, size, at, c.fence, s);
    }
    stop
}

/// A fence `l` × `w` round the origin: posts at most 1.3 m apart, and three
/// rails.
fn fence(doc: &mut Document, c: &Colours, l: f64, w: f64, h: f64) {
    let (hx, hy) = (l / 2.0, w / 2.0);
    let along = |n: f64| ((n / 1.3).ceil() as usize).max(1);
    let (nx, ny) = (along(l), along(w));
    // A square post on a foot plate.
    let post_at = |doc: &mut Document, name: String, x: f64, y: f64| {
        block(doc, &name, [0.05, 0.05, h], [x, y, h / 2.0], c.fence, None);
        block(
            doc,
            &format!("{name}_foot"),
            [0.12, 0.12, 0.01],
            [x, y, 0.005],
            c.fence,
            None,
        );
    };
    for i in 0..=nx {
        let x = -hx + l * i as f64 / nx as f64;
        post_at(doc, format!("post_s{i}"), x, -hy);
        post_at(doc, format!("post_n{i}"), x, hy);
    }
    for j in 1..ny {
        let y = -hy + w * j as f64 / ny as f64;
        post_at(doc, format!("post_w{j}"), -hx, y);
        post_at(doc, format!("post_e{j}"), hx, y);
    }
    for (k, z) in [0.15, h / 2.0, h - 0.05].into_iter().enumerate() {
        block(
            doc,
            &format!("rail_n{k}"),
            [l, 0.03, 0.04],
            [0.0, hy, z],
            c.fence,
            None,
        );
        block(
            doc,
            &format!("rail_s{k}"),
            [l, 0.03, 0.04],
            [0.0, -hy, z],
            c.fence,
            None,
        );
        block(
            doc,
            &format!("rail_e{k}"),
            [0.03, w, 0.04],
            [hx, 0.0, z],
            c.fence,
            None,
        );
        block(
            doc,
            &format!("rail_w{k}"),
            [0.03, w, 0.04],
            [-hx, 0.0, z],
            c.fence,
            None,
        );
    }
    // The mesh between the rails: dark wires a hand apart, seen through.
    const WIRE: f64 = 0.2;
    let (lo, hi) = (0.17, h - 0.07);
    let wire = |doc: &mut Document, name: String, x: f64, y: f64| {
        block(
            doc,
            &name,
            [0.006, 0.006, hi - lo],
            [x, y, (lo + hi) / 2.0],
            c.dark,
            None,
        );
    };
    let n = (l / WIRE).round().max(1.0) as usize;
    for i in 1..n {
        let x = -hx + l * i as f64 / n as f64;
        wire(doc, format!("wire_s{i}"), x, -hy);
        wire(doc, format!("wire_n{i}"), x, hy);
    }
    let n = (w / WIRE).round().max(1.0) as usize;
    for j in 1..n {
        let y = -hy + w * j as f64 / n as f64;
        wire(doc, format!("wire_w{j}"), -hx, y);
        wire(doc, format!("wire_e{j}"), hx, y);
    }
}

/// The requests [`Library`] takes.
pub fn is_op(op: &str) -> bool {
    matches!(
        op,
        "price"
            | "place"
            | "move"
            | "move_many"
            | "duplicate"
            | "resize"
            | "remove"
            | "delete_custom"
            | "lock"
            | "rename"
    )
}

#[cfg(test)]
mod tests;

mod automotive;
mod beverage;
mod blocks;
mod display;
mod refinery;
mod semiconductor;
pub(crate) use automotive::car_look;
pub(crate) use beverage::beverage_look;
pub(crate) use blocks::block_look;
pub(crate) use display::display_look;
pub(crate) use refinery::lot_look;
pub(crate) use semiconductor::semi_look;

/// A flow part's look drawn as meshes: one for each colour of it, with the
/// colour, in the part's own frame (its middle on the floor, facing +X).
pub(crate) type LookMeshes = Vec<([f32; 3], kreate_mesh::MeshData)>;

/// Everything shaped in `doc`, gathered colour by colour into one mesh each,
/// as a look is drawn.
fn look_of(doc: &Document) -> LookMeshes {
    // Each colour's corners and faces, gathered from every shape of it.
    type Gathered = ([f32; 3], Vec<kreate_math::Vec3>, Vec<Vec<u32>>);
    let mut groups: Vec<Gathered> = Vec::new();
    for (id, o) in doc.objects() {
        let Some(mesh) = o.mesh().and_then(|m| doc.mesh(m)) else {
            continue;
        };
        let rgb = doc.material_at(id, 0).map_or([0.5; 3], |m| {
            let c = m.base_color;
            [c.r, c.g, c.b]
        });
        let k = match groups.iter().position(|g| g.0 == rgb) {
            Some(k) => k,
            None => {
                groups.push((rgb, Vec::new(), Vec::new()));
                groups.len() - 1
            }
        };
        let world = doc.world_transform(id);
        let g = &mut groups[k];
        let base = g.1.len() as u32;
        g.1.extend(
            mesh.positions()
                .iter()
                .map(|p| world.transform_point3(p.as_dvec3()).as_vec3()),
        );
        g.2.extend(mesh.faces().map(|f| f.iter().map(|v| v + base).collect()));
    }
    groups
        .into_iter()
        .map(|(rgb, positions, faces)| (rgb, kreate_mesh::MeshData::from_faces(positions, &faces)))
        .collect()
}
mod interior;
mod model;
pub use model::RobotModel;
