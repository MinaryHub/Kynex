//! A robot program as any vendor's controller is given it: its moves, and
//! between them what the robot does — outputs set, inputs waited for,
//! pauses, a pallet's count moved on — with nothing of any vendor's
//! language in it. A vendor's writer (see [`Writer`]; URScript in
//! [`crate::urscript`]) turns it into that vendor's program.
//!
//! Digital I/O is numbered as KYNEX numbers it: 0–7 a controller's
//! standard outputs and inputs, 8–15 its configurable ones, 16 and 17 its
//! tool's. A writer maps those onto its own.

use kreate_math::DVec3;

use crate::path::Waypoint;
use crate::{Kinematics, Tool};

/// What the program does between two moves.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// A comment, for what cannot be said in the program yet.
    Note(String),
    /// Turn positioner `unit` to `degrees` from where it was placed, at
    /// `speed` degrees a second, and wait until it is there.
    Turn {
        unit: String,
        degrees: f64,
        speed: f64,
    },
    /// Digital output `port` on or off.
    Set {
        port: u32,
        on: bool,
    },
    /// Digital output `port` on for `seconds`, then off again: a command to
    /// a machine.
    Pulse {
        port: u32,
        seconds: f64,
    },
    /// Wait until digital input `port` is on (or off).
    Wait {
        port: u32,
        on: bool,
    },
    /// Wait this many seconds.
    Sleep(f64),
    /// Move pallet `pallet`'s count (by its index in [`Export::pallets`])
    /// on to its next place, from its last back to its first.
    Next {
        pallet: usize,
    },
    /// Variable `name` (an identifier, see [`Cond::Var`]) set to `value`,
    /// or `value` added to it.
    SetVar {
        name: String,
        value: i64,
        add: bool,
    },
    /// What follows, to its `Else` or `End`, only if `Cond` holds.
    If(Cond),
    Else,
    /// What follows, to its `End`, again while `Cond` holds.
    While(Cond),
    /// The end of an `If` or a `While`.
    End,
}

/// What an `If` or a `While` tests, as a controller can.
#[derive(Clone, Debug, PartialEq)]
pub enum Cond {
    /// Digital input `port` on (or off).
    Input { port: u32, on: bool },
    /// Variable `name` compared with `value`: `cmp` one of `==`, `!=`,
    /// `<`, `>`, `<=`, `>=`. The name is a letter, then letters, digits or
    /// `_`, up to 16: one every controller takes.
    Var {
        name: String,
        cmp: &'static str,
        value: i64,
    },
}

impl Cond {
    /// The condition that holds when this does not.
    pub fn not(&self) -> Cond {
        match self {
            Cond::Input { port, on } => Cond::Input {
                port: *port,
                on: !*on,
            },
            Cond::Var { name, cmp, value } => Cond::Var {
                name: name.clone(),
                cmp: match *cmp {
                    "==" => "!=",
                    "!=" => "==",
                    "<" => ">=",
                    ">=" => "<",
                    ">" => "<=",
                    _ => ">",
                },
                value: *value,
            },
        }
    }
}

/// Safe variable identifier stem (up to 24 characters) for controller code.
pub fn var_ident(name: &str) -> String {
    identifier(name).chars().take(24).collect()
}

/// Validates pallet indices, non-empty slot lists, and condition operators
/// before any vendor exporter generates controller code.
pub fn check_pallets(export: &Export) -> Result<(), String> {
    for pallet in &export.pallets {
        if pallet.at.is_empty() {
            return Err(format!("팔레트 '{}'에 칸이 없습니다", pallet.name));
        }
    }
    for m in &export.moves {
        if let Some(Place { pallet, from }) = m.place {
            let Some(p) = export.pallets.get(pallet) else {
                return Err(format!(
                    "지점 '{}'의 팔레트 참조가 유효하지 않습니다",
                    m.name
                ));
            };
            if from >= p.at.len() {
                return Err(format!(
                    "지점 '{}'의 팔레트 칸 번호({})가 범위를 벗어났습니다",
                    m.name, from
                ));
            }
        }
    }
    for op in export.ops() {
        match op {
            Op::Next { pallet } if *pallet >= export.pallets.len() => {
                return Err("팔레트 다음 칸 명령의 대상 팔레트가 유효하지 않습니다".into());
            }
            Op::If(Cond::Var { cmp, .. }) | Op::While(Cond::Var { cmp, .. })
                if !matches!(*cmp, "==" | "!=" | "<" | ">" | "<=" | ">=") =>
            {
                return Err(format!("지원하지 않는 비교 연산자입니다: {cmp}"));
            }
            _ => {}
        }
    }
    Ok(())
}

/// The variables `ops` set or test, each once, in the order first met: to
/// be made, at 0, before the program starts.
pub fn variables<'a>(ops: impl Iterator<Item = &'a Op>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for op in ops {
        let name = match op {
            Op::SetVar { name, .. } => Some(var_ident(name)),
            Op::If(Cond::Var { name, .. }) | Op::While(Cond::Var { name, .. }) => {
                Some(var_ident(name))
            }
            _ => None,
        };
        if let Some(n) = name {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

impl From<&str> for Op {
    fn from(note: &str) -> Self {
        Op::Note(note.to_string())
    }
}

/// Where a pallet's places are, in the controller's base frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Places {
    pub name: String,
    pub at: Vec<DVec3>,
}

/// A move's target on a pallet: taught over place `from` of pallet
/// `pallet`, it goes as far from the place the pallet's count has reached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub pallet: usize,
    pub from: usize,
}

/// One move of the program: the point it reaches, by its name, and what
/// the program does before it.
pub struct Move<'a> {
    pub name: &'a str,
    pub waypoint: &'a Waypoint,
    pub before: Vec<Op>,
    /// The pallet place it goes over, if it is on a pallet.
    pub place: Option<Place>,
}

/// A whole program, to be written for a controller.
pub struct Export<'a> {
    /// The program's name; each writer makes an identifier of it.
    pub name: &'a str,
    pub moves: Vec<Move<'a>>,
    /// Round again forever, back to the first point after the last.
    pub close: bool,
    /// The controller's base frame, by identity: the robot's `base` link.
    pub base: u64,
    /// The flange the tool point is set from (`tool0`).
    pub flange: u64,
    /// What the program does after its last move.
    pub trailing: Vec<Op>,
    /// The pallets its points count through.
    pub pallets: Vec<Places>,
    /// Number the moves on output registers as they start and as each is
    /// done, for timing them on a controller or a simulator (see
    /// `tools/ursim`), where the writer can.
    pub markers: bool,
}

impl Export<'_> {
    /// Every op of the program, in order: each move's before it, then the
    /// trailing ones.
    pub fn ops(&self) -> impl Iterator<Item = &Op> {
        self.moves
            .iter()
            .flat_map(|m| m.before.iter())
            .chain(self.trailing.iter())
    }
}

/// A vendor's writer: a program in its controller's language.
pub trait Writer {
    /// The vendor, as the page names it.
    fn vendor(&self) -> &'static str;
    /// The program file's extension.
    fn extension(&self) -> &'static str;
    /// The program, or why it cannot be one.
    fn write(&self, kin: &Kinematics, tool: &Tool, export: &Export) -> Result<String, String>;
}

/// `text` safe in a comment: ASCII, and no control character — a name with
/// a line break in it would otherwise end the comment and put its own
/// program into the robot's.
pub fn comment(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii() && !c.is_ascii_control() {
                c
            } else {
                '?'
            }
        })
        .collect()
}

/// A robot's arm and the axes outside it: the six revolute joints nearest
/// the tool, and those before them — a track it rides on — by index into
/// [`Kinematics::vars`]. An error for a robot whose last six are not all
/// revolute, which no writer can write for.
pub fn axes(kin: &Kinematics) -> Result<(Vec<usize>, Vec<usize>), String> {
    let n = kin.vars.len();
    let turns = |i: &usize| {
        matches!(
            kin.vars[*i].kind,
            kreate_scene::robot::JointKind::Revolute | kreate_scene::robot::JointKind::Continuous
        )
    };
    if n < 6 || !(n - 6..n).all(|i| turns(&i)) {
        return Err("회전 관절 6개인 팔만 내보낼 수 있습니다".into());
    }
    Ok(((n - 6..n).collect(), (0..n - 6).collect()))
}

/// An identifier from `name`: letters, digits and `_`, starting with a
/// letter.
pub fn identifier(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if !out.starts_with(|c: char| c.is_ascii_alphabetic()) {
        out.insert_str(0, "kynex_");
    }
    out
}
