//! `kynex view`: the link, drawn in a browser.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;

use kreate_scene::{Changes, Document};
use kynex_link::{KreateLink, LinkConfig, LinkEvent};
use kynex_model::Model;
use kynex_view::server::RobotRequest;
use kynex_view::{Server, Status};
use serde_json::Value;

use crate::cell::{self, Cell};
use crate::collide::{self, Collider};
use crate::engine::Engine;
use crate::library::{self, Library};
use crate::pose::{Posing, Project};
use crate::run::{Clock, Runner};
use crate::scenario;
use crate::share::Share;
use crate::study;
use crate::timeline::Timeline;
use crate::update::Updater;

const PORT: u16 = 8090;

/// The fastest the simulation's clock may run, times real time: a shift of
/// a factory in a couple of minutes, the cell still stepped finely.
const MOST_SPEED: f64 = 300.0;

/// The least time between two updates the viewers are sent while a run
/// goes on by itself (`offline`): some 30 a second.
const UPDATE_EVERY: Duration = Duration::from_millis(33);

/// How long the simulation is worked out for at once, real time, before the
/// page is answered and shown it: at a speed past what this computer
/// manages, the clock runs as fast as it does, no faster.
const MOST_WORK: Duration = Duration::from_millis(50);

/// How many models may be read at once (`Stage::import`).
const MOST_IMPORTS: usize = 2;

/// Where programs were kept before the project file held more: read once,
/// if the project file is not there yet.
const OLD_PROGRAMS: &str = "kynex-programs.json";

pub fn run(args: Vec<String>) -> Result<(), String> {
    run_with(args, None)
}

/// [`run`], saying where the viewer is on `ready` once it is served (for
/// KYNEX's own window, `crate::studio`).
pub fn run_with(
    args: Vec<String>,
    ready: Option<std::sync::mpsc::Sender<Result<String, String>>>,
) -> Result<(), String> {
    let mut address = None;
    let mut key = std::env::var("KYNEX_KEY").unwrap_or_default();
    let mut name = None;
    let mut port = PORT;
    let mut lan = false;
    let mut open = false;
    let mut file = None;
    let mut kreate = false;
    let mut project: Option<PathBuf> = None;
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--key" => key = it.next().ok_or("--key needs a value")?,
            "--name" => name = Some(it.next().ok_or("--name needs a value")?),
            "--port" => {
                port = it
                    .next()
                    .and_then(|p| p.parse().ok())
                    .ok_or("--port needs a number")?
            }
            "--lan" => lan = true,
            "--open" => open = true,
            "--file" => file = Some(it.next().ok_or("--file needs a path")?),
            // No Kreate: a cell laid out from the library alone. What
            // KYNEX does anyway unless asked to join a Kreate session.
            "--empty" => {}
            // Kreate's session on this machine, at its usual port.
            "--kreate" => kreate = true,
            // `--programs` is the old name, from before the file held more.
            "--project" | "--programs" => {
                project = Some(it.next().ok_or("--project needs a path")?.into())
            }
            a if a.starts_with('-') => return Err(format!("unknown option {a:?}")),
            a => address = Some(a.to_string()),
        }
    }

    // Started again by an update: once the KYNEX before has let go, and
    // the browser it had open reconnects by itself.
    if crate::update::relaunched() {
        open = false;
    }
    // An update fetched earlier, installed before anything is opened.
    crate::update::on_start();

    // The project first: one another KYNEX holds is not served at all.
    let mut stage = Stage::open(project)?;

    // Only this machine unless asked: the viewer shows the whole scene to
    // whoever can reach the port.
    let bind = if lan {
        format!("0.0.0.0:{port}")
    } else {
        format!("127.0.0.1:{port}")
    };
    let server = Server::start(&bind).map_err(|e| format!("could not listen on {bind}: {e}"))?;
    // The address served on, not `localhost`: that may be IPv6's ::1 first,
    // where another program could be listening on the same port and be
    // shown in KYNEX's window or the browser in its place.
    let local = format!("http://127.0.0.1:{}", server.addr().port());
    println!("KYNEX 뷰어: {local}");
    crate::update::serving_on(server.addr().port());
    let mut system = System {
        share: Share::start(&server, server.addr().port(), lan),
        updater: Updater::start(&server),
    };
    system.tell_share(&server);
    if let Some(url) = system.share.url() {
        println!("  같은 네트워크의 태블릿·다른 기기: {url}");
    }
    if open {
        open_browser(&local);
    }
    if let Some(ready) = ready {
        let _ = ready.send(Ok(local.clone()));
    }

    let requests = server.robot_requests();
    if let Some(path) = file {
        let file = std::fs::File::open(&path).map_err(|e| format!("{path}: {e}"))?;
        let loaded = kreate_io::container::read(std::io::BufReader::new(file))
            .map_err(|e| format!("{path}: {e}"))?;
        let status = Status::File { path: path.clone() };
        return offline(
            &server,
            &requests,
            &mut system,
            stage,
            loaded.document,
            &path,
            status,
        );
    }
    // KYNEX on its own, unless a Kreate session is named.
    if address.is_none() && !kreate {
        return offline(
            &server,
            &requests,
            &mut system,
            stage,
            Document::new(),
            "단독 실행",
            Status::Alone,
        );
    }

    let mut config = LinkConfig::new(address.unwrap_or_else(|| "127.0.0.1".into()));
    config.key = key;
    if let Some(name) = name {
        config.name = name;
    }
    let addr = config.address.clone();
    println!("Kreate 세션: {addr}");
    let mut link = KreateLink::new(config);
    let mut peers: Vec<(u16, String)> = Vec::new();
    server.status(&Status::Waiting {
        address: addr.clone(),
    });

    let mut checks = Checks::default();
    // The scene as last shown, while a check of it is still owed.
    let mut owed: Option<Document> = None;
    let mut owed_scene: Option<(Option<Document>, Changes)> = None;
    let mut sent = Instant::now();
    let mut told = Instant::now();
    let mut tell_owed = false;
    loop {
        let events = link.poll();
        let quiet = events.is_empty();
        let mut link_changes: Option<Changes> = None;
        let mut replaced = false;
        for event in events {
            match event {
                LinkEvent::Joined { peers: list, .. } => {
                    peers = list.into_iter().map(|p| (p.site, p.name)).collect();
                    println!("참가함. 참가자: {}", names(&peers).join(", "));
                }
                LinkEvent::PeerJoined(p) => {
                    peers.retain(|(s, _)| *s != p.site);
                    peers.push((p.site, p.name));
                }
                LinkEvent::PeerLeft { site } => peers.retain(|(s, _)| *s != site),
                LinkEvent::WaitingForScene => {
                    println!("세션에 아직 장면이 없습니다");
                    server.status(&Status::Waiting {
                        address: addr.clone(),
                    });
                }
                LinkEvent::Offline(reason) => {
                    println!("연결 안 됨: {reason}");
                    server.status(&Status::Offline {
                        address: addr.clone(),
                        reason,
                    });
                }
                LinkEvent::SceneReplaced => {
                    replaced = true;
                    link_changes = None;
                }
                LinkEvent::Changed(c) => {
                    let all = link_changes.get_or_insert_with(Changes::default);
                    all.changed.extend(c.changed);
                    all.removed.extend(c.removed);
                    all.settings |= c.settings;
                }
            }
        }
        if link.is_live() && !quiet {
            server.status(&Status::Live {
                address: addr.clone(),
                peers: names(&peers),
            });
        }
        let has_link_changes = link_changes.is_some();
        if replaced {
            stage.replaced(link.document());
        } else if let Some(changes) = &link_changes {
            stage.collider.forget(changes);
            stage.rebase(link.document());
        }
        // The page's requests: a pose asked for shows as soon as it is
        // worked out, so they are waited on rather than the link when both
        // are quiet.
        let mut asked: Vec<RobotRequest> = requests.try_iter().collect();
        if quiet && asked.is_empty() && !replaced && !has_link_changes {
            asked.extend(requests.recv_timeout(Duration::from_millis(3)).ok());
        }
        let asked = system.take(&server, asked);
        let any_asked = !asked.is_empty();
        let touched = stage.answer(link.document(), asked);
        let has_replies = any_asked || !stage.pending_replies.is_empty();
        // Another project opened: everything shown anew.
        if stage.take_reset() {
            replaced = true;
            link_changes = None;
        }
        let mut flushed = false;
        if replaced {
            owed_scene = None;
            let (posed, _) = stage.shown(link.document());
            let shown = posed.as_ref().unwrap_or(link.document());
            let model = Model::from_document(shown);
            server.reset(shown);
            println!(
                "장면을 받았습니다: 물체 {}개, 로봇 {}대",
                model.bodies.len(),
                model.robots.len()
            );
            checks.owe();
            owed = posed;
            sent = Instant::now();
            flushed = true;
        } else if has_link_changes || touched {
            let (posed, more) = stage.shown(link.document());
            let acc = owed_scene.get_or_insert_with(|| (None, Changes::default()));
            acc.0 = posed;
            if let Some(c) = link_changes.take() {
                acc.1.changed.extend(c.changed);
                acc.1.removed.extend(c.removed);
                acc.1.settings |= c.settings;
            }
            acc.1.changed.extend(more.changed);
            acc.1.removed.extend(more.removed);
            acc.1.settings |= more.settings;
        }
        if owed_scene.is_some()
            && (has_replies
                || has_link_changes
                || !stage.running()
                || sent.elapsed() >= UPDATE_EVERY)
        {
            let (posed, all) = owed_scene.take().unwrap_or_default();
            let shown = posed.as_ref().unwrap_or(link.document());
            server.update(shown, Some(&all));
            checks.owe();
            owed = posed;
            sent = Instant::now();
            flushed = true;
        }
        if checks.due() {
            let shown = owed.take();
            let shown = shown.as_ref().unwrap_or(link.document());
            let started = Instant::now();
            let held = stage.cell.held_parts(shown);
            let contacts =
                stage
                    .collider
                    .contacts_with_held(shown, &stage.cell.not_obstacles(), &held);
            server.state("contacts", &collide::contacts_json(shown, &contacts));
            checks.done(started.elapsed());
        }
        tell_owed |= replaced || has_link_changes || touched || has_replies || stage.ticking();
        if tell_owed && (replaced || has_replies || flushed || told.elapsed() >= UPDATE_EVERY) {
            stage.tell(&server, link.document(), replaced);
            told = Instant::now();
            tell_owed = false;
        }
        stage.flush_replies();
    }
}

/// A model being read: where it comes when read, where its answer goes,
/// and whether it is placed where it stood in its file.
type Importing = (
    Receiver<Result<crate::import::Imported, String>>,
    std::sync::mpsc::Sender<String>,
    bool,
);

/// What a comparison of the scenarios saved is told by, among the studies.
const COMPARE: &str = "compare";

/// A sweep or another study running (see `study`): what it is of, its result
/// to come, and how far it is.
struct Studying {
    what: Value,
    found: Receiver<Result<Value, String>>,
    progress: Arc<study::Progress>,
    told: usize,
}

/// What KYNEX adds to the session's scene: placed equipment, robots posed
/// and their programs, the cell's roles and its parts, and the collision
/// check over them all.
struct Stage {
    posing: Posing,
    cell: Cell,
    library: Library,
    collider: Collider,
    /// The session's scene with the placed equipment in it, while there is
    /// any: what robots are posed in and programs are made for.
    base: Option<Document>,
    /// What the viewers need to look at again for the equipment.
    placed: Changes,
    /// The programs running, a robot's each, and the clock they run by.
    runners: Vec<Runner>,
    /// When the viewers were last told, while a run goes on.
    ticked: Option<Instant>,
    clock: Clock,
    /// What the robot and the machines did since the run started, and when
    /// the viewers were last told.
    timeline: Option<Timeline>,
    /// When the timeline last went out, and whether with its run ended.
    timeline_told: Option<(Instant, bool)>,
    timeline_empty_told: bool,
    /// Replies queued during `answer()` / `imported()` to be sent immediately
    /// after `server.update` and `stage.tell` publish fresh state snapshots.
    pending_replies: Vec<(std::sync::mpsc::Sender<String>, String)>,
    /// The site's drawing under the scene; whether it changed since saved,
    /// and since the viewers were told.
    floor: crate::floor::Floor,
    floor_changed: bool,
    floor_told: bool,
    /// The project file as last saved on purpose — as it was opened, or
    /// when 저장 was last pressed —, none if it was not there: what it goes
    /// back to when another is opened without saving this one. It is
    /// written whenever anything changes, all the same, so that nothing is
    /// lost to a crash.
    kept: Option<String>,
    /// When the cell was last told, and whether the page has asked for
    /// anything since: told at once if it has.
    cell_told: Option<Instant>,
    asked: bool,
    /// Saved variants of the cell, the last comparison of them, and whether
    /// they changed since they were last saved.
    scenarios: Vec<Value>,
    compared: Vec<Value>,
    scenarios_changed: bool,
    /// A comparison running away from the loop: its results, when done.
    /// A sweep or another study running there; and the last sweep done, and
    /// the last study.
    studying: Option<Studying>,
    /// How many have been begun: who began one tells its result by it from
    /// the last one's.
    studies: u64,
    swept: Value,
    studied: Value,
    /// The PLC the cell's machines are wired to, and whether where it is
    /// changed since last saved.
    plc: crate::plc::Plc,
    plc_changed: bool,
    /// The real machines the cell's follow, by machine (`crate::mtconnect`).
    mirrors: std::collections::BTreeMap<u64, crate::mtconnect::Mirror>,
    /// The real robots followed, by robot (`crate::rtde`): their joints as
    /// last shown, and each grip point's output as last seen.
    followers: std::collections::BTreeMap<u64, crate::rtde::Follow>,
    /// The AMRs following real ones over MQTT (`crate::mqtt`), by AMR.
    feeds: std::collections::BTreeMap<u64, (crate::mtconnect::Source, crate::mqtt::Feed)>,
    followed: std::collections::BTreeMap<u64, [f64; 6]>,
    /// The robots carrying a process flow's parts (see `crate::carry`).
    carrying: crate::carry::Carry,
    /// The robot links' reach as last worked out: what it was worked out
    /// for (the links, their ends and the robots' places), and when
    /// last looked at.
    reach_key: String,
    reach_at: Option<Instant>,
    /// The robots' poses as the run started, for 처음으로 to put them back.
    before_run: Option<std::collections::BTreeMap<u64, std::collections::BTreeMap<u64, f64>>>,
    follow_grips: std::collections::BTreeMap<u64, bool>,
    /// The project file, and whether another was just opened in its place.
    file: PathBuf,
    reset: bool,
    /// Where projects are made, opened and listed (`projects_dir`).
    projects: PathBuf,
    /// Edits to undo and to redo.
    history: History,
    /// The project file held for this KYNEX while it is open.
    _lock: Option<std::fs::File>,
    /// Models being read, each with where its answer goes.
    importing: Vec<Importing>,
    /// Last project auto-save error, surfaced to the UI so console-less
    /// builds never silently lose work.
    save_error: Option<String>,
}

/// The project as it was before each edit, to go back to, and as it was
/// before each undo, to go forward to again.
#[derive(Default)]
struct History {
    undo: Vec<(Value, &'static str)>,
    redo: Vec<(Value, &'static str)>,
    /// The last edit: what it was to, and when. More of the same within
    /// [`ONE_EDIT`] — a handle dragged, a number typed — is one edit.
    last: Option<(String, Instant)>,
}

/// How many edits can be undone.
const MOST_UNDONE: usize = 100;
/// How close together edits of one thing are one edit.
const ONE_EDIT: Duration = Duration::from_millis(1500);

/// How often the timeline goes to the viewers while it grows.
const TIMELINE_EVERY: std::time::Duration = std::time::Duration::from_millis(500);

/// How many spans it takes to go half as often, and how seldom it may be.
const TIMELINE_LONG: f64 = 4000.0;
const TIMELINE_SELDOM: std::time::Duration = std::time::Duration::from_secs(4);
/// How often the cell is told while only the clock moves it on: a big
/// flow's state is long to write.
const CELL_EVERY: std::time::Duration = std::time::Duration::from_millis(100);

impl Stage {
    /// From the project file `project`, or the default one.
    fn open(project: Option<PathBuf>) -> Result<Self, String> {
        // The one named, or else the first free of the recent ones.
        let (file, lock) = match &project {
            Some(file) => {
                if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                }
                (file.clone(), crate::paths::hold(file)?)
            }
            None => crate::paths::open_default()?,
        };
        crate::paths::remember(&file);
        // The project file's forerunner, read once into it.
        let from = if project.is_none() && !file.exists() && Path::new(OLD_PROGRAMS).exists() {
            PathBuf::from(OLD_PROGRAMS)
        } else {
            file.clone()
        };
        let (posing, saved) = Posing::with_file(&from, &file)?;
        // Equipment placed, not the user's own kinds of it.
        let placed = saved.library.iter().filter(|v| v["id"].is_u64()).count();
        let counts = (posing.pending(), saved.cell.len(), placed);
        println!(
            "프로젝트 파일: {}{}",
            file.display(),
            match counts {
                (0, 0, 0) => String::new(),
                (p, r, l) => format!(" (프로그램 {p}개, 셀 역할 {r}개, 장비 {l}개)"),
            }
        );
        Ok(Self {
            posing,
            library: Library::from_saved(&saved.library),
            cell: {
                let mut cell = Cell::from_saved(saved.cell);
                if let Err(e) = cell.set_signals(&saved.plc["signals"]) {
                    println!("PLC 신호를 읽지 못했습니다: {e}");
                }
                cell
            },
            collider: Collider::default(),
            base: None,
            placed: Changes::default(),
            runners: Vec::new(),
            ticked: None,
            clock: Clock::default(),
            timeline: None,
            timeline_told: None,
            timeline_empty_told: false,
            pending_replies: Vec::new(),
            cell_told: None,
            asked: false,
            floor: crate::floor::Floor::of(&saved.floor),
            floor_changed: false,
            floor_told: false,
            kept: std::fs::read_to_string(&file).ok(),
            scenarios: saved.scenarios,
            compared: Vec::new(),
            scenarios_changed: false,
            studying: None,
            studies: 0,
            studied: Value::Null,
            swept: Value::Null,
            // Where the PLC is, from the file; never linked to it until
            // someone at this computer says so: a project from elsewhere
            // does not drive a PLC on opening.
            plc: crate::plc::Plc::new(crate::plc::Settings {
                on: false,
                ..crate::plc::Settings::of(&saved.plc)
            }),
            plc_changed: false,
            mirrors: Default::default(),
            followers: Default::default(),
            feeds: Default::default(),
            followed: Default::default(),
            carrying: Default::default(),
            reach_key: String::new(),
            reach_at: None,
            before_run: None,
            follow_grips: Default::default(),
            file,
            reset: false,
            projects: crate::paths::projects_dir(),
            history: History::default(),
            importing: Vec::new(),
            save_error: None,
            _lock: lock,
        })
    }

    fn flush_replies(&mut self) {
        for (tx, msg) in self.pending_replies.drain(..) {
            let _ = tx.send(msg);
        }
    }

    /// Puts the placed equipment into the session's scene `doc` anew: after
    /// the scene or the equipment changed.
    fn rebase(&mut self, doc: &Document) {
        let mut base = (!self.library.items().is_empty()).then(|| doc.clone());
        let changes = self
            .library
            .apply(base.as_mut().unwrap_or(&mut Document::new()));
        self.placed.changed.extend(changes.changed);
        self.placed.removed.extend(changes.removed);
        for (uid, name, kind) in self.library.roles() {
            self.cell.ensure(uid, name, kind);
        }
        self.base = base;
    }

    /// A new scene: the programs and roles from the file may find their
    /// objects in it, and the programs are timed in it anew.
    fn replaced(&mut self, doc: &Document) {
        self.collider.clear();
        self.rebase(doc);
        let scene = self.base.as_ref().unwrap_or(doc);
        self.posing.adopt(scene);
        self.posing.programs_changed();
        self.cell.adopt(scene);
    }

    /// The scene as shown: the equipment in it, the robots posed and the
    /// cell's parts, or `None` when it is `doc` as it is; and what the
    /// viewers need to look at again besides what changed in `doc`.
    fn shown(&mut self, doc: &Document) -> (Option<Document>, Changes) {
        let scene = self.base.as_ref().unwrap_or(doc);
        let mut shown = self.posing.shown(scene).or_else(|| self.base.clone());
        let mut more = std::mem::take(&mut self.placed);
        let parts = if self.cell.needs_scene() {
            self.cell.apply(shown.get_or_insert_with(|| scene.clone()))
        } else {
            self.cell.untouched(scene)
        };
        more.changed.extend(parts.changed);
        more.removed.extend(parts.removed);
        (shown, more)
    }

    /// Answers the page's requests. Returns whether the viewers have
    /// anything to look at again.
    fn answer(&mut self, doc: &Document, asked: Vec<RobotRequest>) -> bool {
        let mut touched = false;
        // Whether anything ran by the clock since it was last moved: as it
        // was left then, before what is asked now changes it. A run started
        // after the page was left alone starts from where the clock stood.
        let kept = self.keeps_time();
        self.asked |= !asked.is_empty();
        for request in asked {
            let op = serde_json::from_str::<Value>(&request.body)
                .ok()
                .and_then(|v| v["op"].as_str().map(str::to_string))
                .unwrap_or_default();
            let robot = serde_json::from_str::<Value>(&request.body)
                .ok()
                .and_then(|v| v["robot"].as_str().and_then(|s| s.parse::<u64>().ok()));
            // Refused before anything is done for it: a request another
            // device may not make stops nothing, keeps nothing to undo.
            if let Some(why) = (!request.local)
                .then(|| reaches_plc(&op, &request.body, self.plc.on()))
                .flatten()
            {
                self.pending_replies.push((
                    request.reply,
                    serde_json::json!({ "ok": false, "error": why }).to_string(),
                ));
                continue;
            }
            // Refuse structural modeling edits while a flow or robot program run is active.
            if self.run_on() && blocked_while_running(&op, &request.body) {
                self.pending_replies.push((
                    request.reply,
                    serde_json::json!({
                        "ok": false,
                        "error": "실행 중에는 편집할 수 없습니다 · 정지(■) 또는 처음으로(Home)를 누르면 다시 됩니다"
                    })
                    .to_string(),
                ));
                continue;
            }
            // Moving a robot by hand stops its program — that robot's, and
            // none if the request names none.
            if matches!(
                op.as_str(),
                "jog" | "ik" | "release" | "goto" | "auto_teach"
            ) {
                if let Some(robot) = robot {
                    let before = self.runners.len();
                    self.runners.retain(|r| r.root != robot);
                    touched |= self.runners.len() != before;
                }
            }
            // A run begun — the flow started with nothing running —: the
            // robots' poses kept, to go back to.
            if op == "flow"
                && !self.run_on()
                && !self.active()
                && serde_json::from_str::<Value>(&request.body)
                    .is_ok_and(|v| v["action"] == "start")
            {
                self.before_run = Some(self.posing.held_now());
            }
            // An edit can be undone: the project as it was before it.
            let before = undoable(&op).then(|| self.snapshot(doc));
            let reply = if op == "plc_link" {
                // Where the PLC is, and whether to be linked to it.
                let req: Value = serde_json::from_str(&request.body).unwrap_or_default();
                let mut settings = crate::plc::Settings::of(&req);
                // The server certificate trusted stays, unless the request
                // says otherwise (empty: trust the next one met).
                if req.get("trust").is_none() {
                    settings.trust = self.plc.settings.trust.clone();
                }
                self.plc.set(settings);
                self.plc_changed = true;
                touched = true;
                serde_json::json!({ "ok": true }).to_string()
            } else if op == "open_url" {
                if !request.local {
                    serde_json::json!({
                        "ok": false,
                        "error": "외부 링크 열기는 KYNEX를 실행한 컴퓨터에서만 할 수 있습니다"
                    })
                    .to_string()
                } else {
                    let req: Value = serde_json::from_str(&request.body).unwrap_or(Value::Null);
                    let url = req["url"].as_str().map(str::trim).unwrap_or("");
                    let safe = (url.starts_with("https://") || url.starts_with("http://"))
                        && url.len() <= 2048
                        && !url.chars().any(|c| {
                            c.is_control()
                                || c.is_whitespace()
                                || matches!(c, '"' | '<' | '>' | '`' | '|' | '^')
                        });
                    if safe {
                        open_browser(url);
                        serde_json::json!({ "ok": true }).to_string()
                    } else {
                        serde_json::json!({ "ok": false, "error": "유효한 http/https 주소가 아닙니다" })
                            .to_string()
                    }
                }
            } else if op == "undo" || op == "redo" {
                touched = true;
                self.history_op(doc, op == "undo")
            } else if op == "project" {
                touched = true;
                self.project_op(doc, &request.body)
            } else if op == "scenario" {
                touched = true;
                self.scenario_op(doc, &request.body)
            } else if op == "floor" {
                touched = true;
                let req: Value = serde_json::from_str(&request.body).unwrap_or_default();
                match self.floor.handle(&req) {
                    Ok(()) => {
                        self.floor_changed = true;
                        self.floor_told = false;
                        serde_json::json!({ "ok": true }).to_string()
                    }
                    Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
                }
            } else if op == "link_reach" {
                let req: Value = serde_json::from_str(&request.body).unwrap_or(Value::Null);
                let id = |k: &str| req[k].as_str().and_then(|s| s.parse::<u64>().ok());
                match (id("from"), id("to")) {
                    (Some(from), Some(to)) => self.link_reach_of(doc, from, to).to_string(),
                    _ => serde_json::json!({ "ok": false, "error": "from and to" }).to_string(),
                }
            } else if op == "follow" {
                touched = true;
                self.follow_op(doc, &request.body)
            } else if matches!(
                op.as_str(),
                "play" | "stop" | "speed" | "reset_run" | "pause" | "resume"
            ) {
                // The poses to go back to: as they stood before anything
                // ran — not where a paused run left them.
                if op == "play" && !self.run_on() && !self.active() {
                    self.before_run = Some(self.posing.held_now());
                }
                let answer = self.run_op(doc, &op, &request.body);
                touched = true;
                answer
            } else if op == "ai_settings" && !request.local {
                // The user's API keys never leave this computer: a tablet
                // the viewer is shared with keeps its own, in its browser.
                serde_json::json!({ "ok": false, "error": "AI 키는 KYNEX를 실행한 컴퓨터에서만 읽고 바꿀 수 있습니다" })
                    .to_string()
            } else if op == "ai_settings" {
                // The AI chat's provider, models and keys: kept for the
                // user (`paths::ai_settings`), told back as they now are.
                // `set` changes what it names, the rest as it was; a key
                // set to "" is forgotten.
                let req: Value = serde_json::from_str(&request.body).unwrap_or(Value::Null);
                let mut kept = crate::paths::ai_settings();
                let answer = match req["set"].as_object() {
                    Some(set) => {
                        merge_settings(&mut kept, set);
                        match crate::paths::keep_ai_settings(&kept) {
                            Ok(()) => serde_json::json!({ "ok": true, "settings": kept }),
                            Err(e) => serde_json::json!({ "ok": false, "error": e }),
                        }
                    }
                    None => serde_json::json!({ "ok": true, "settings": kept }),
                };
                answer.to_string()
            } else if op == "save_custom" {
                // An object of the scene, and what is below it, kept as
                // equipment of the user's own, its roles with it.
                let scene = self.base.as_ref().unwrap_or(doc);
                let req: Value = serde_json::from_str(&request.body).unwrap_or(Value::Null);
                let object = req["object"].as_str().and_then(|s| s.parse::<u64>().ok());
                let name = req["name"].as_str().unwrap_or("");
                let answer = match object.and_then(|o| {
                    scene
                        .object_by_uid(kreate_scene::Uid::from_raw(o))
                        .map(|id| (o, id))
                }) {
                    Some((o, id)) => {
                        let roles = self.cell.roles_under(scene, id);
                        match self.library.save_custom(scene, o, name, &roles) {
                            Ok(key) => serde_json::json!({ "ok": true, "key": key }),
                            Err(e) => serde_json::json!({ "ok": false, "error": e }),
                        }
                    }
                    None => serde_json::json!({ "ok": false, "error": "no such object" }),
                };
                touched = true;
                answer.to_string()
            } else if op == "import"
                && serde_json::from_str::<Value>(&request.body).unwrap_or_default()["as"] == "floor"
            {
                // The site's drawing: an image, laid under the scene.
                touched = true;
                let answer = match request.file.as_deref().map(|b| self.floor.set_image(b)) {
                    Some(Ok(())) => {
                        self.floor_changed = true;
                        self.floor_told = false;
                        serde_json::json!({ "ok": true })
                    }
                    Some(Err(e)) => serde_json::json!({ "ok": false, "error": e }),
                    None => serde_json::json!({ "ok": false, "error": "no file" }),
                };
                answer.to_string()
            } else if op == "import" {
                // A model file: read away from the loop, placed when read.
                match request.file {
                    Some(bytes) => {
                        self.import(&request.body, bytes, request.reply);
                        touched = true;
                        continue;
                    }
                    None => serde_json::json!({ "ok": false, "error": "no file" }).to_string(),
                }
            } else if convenience::is_op(&op) {
                touched = true;
                self.convenience_op(doc, &op, &request.body)
            } else if library::is_op(&op) {
                touched = true;
                self.library_op(doc, &request.body)
            } else if cell::is_op(&op)
                && !(op == "release" && robot.is_some() && !request.body.contains("\"gripper\""))
            {
                // Against the scene as shown: a grip is where the posed
                // robot's gripper is. (A robot let go of — `release` with a
                // robot and no gripper — is the posing's, below.)
                let scene = self.base.as_ref().unwrap_or(doc);
                let posed = self.posing.shown(scene);
                let flowing = self.cell.flow_running();
                let reply = self
                    .cell
                    .handle(posed.as_ref().unwrap_or(scene), &request.body);
                // The flow set going goes: the clock is not left paused.
                if op == "flow" && self.cell.flow_running() {
                    self.clock.paused = false;
                }
                touched |= self.cell.take_changed();
                // A process flow started with nothing else running: a new
                // record of it.
                if op == "flow"
                    && !flowing
                    && self.cell.flow_running()
                    && !self.runners.iter().any(|r| !r.stopped())
                {
                    self.timeline = Some(Timeline::new(self.clock.time));
                    self.timeline_told = None;
                }
                reply
            } else {
                let scene = self.base.as_ref().unwrap_or(doc);
                if op == "urscript" || op == "export" {
                    self.posing.cell_io = self.cell.export(scene);
                }
                let (reply, changed) = self.posing.handle(scene, &request.body);
                touched |= !changed.changed.is_empty();
                // The robots posed anew, for the viewers to draw.
                self.placed.changed.extend(changed.changed);
                self.placed.removed.extend(changed.removed);
                reply
            };
            if let Some(before) = before {
                self.remember(doc, before, &op, &request.body);
            }
            // Queued until `server.update` and `stage.tell` publish fresh state.
            self.pending_replies.push((request.reply, reply));
        }
        // Models read meanwhile, placed.
        touched |= self.imported(doc);
        // The clock: the program running moves on, the machines run, the
        // robots carry — from one thing due to the next (see `engine`), the
        // timeline kept at each: the same run fast as slow, and as a
        // scenario of it comes out.
        let now = Instant::now();
        let prev_time = self.clock.time;
        let time = self.clock.advance(now, kept);
        self.cell.set_investment(self.library.investment());
        {
            let base = self.base.take();
            let scene = base.as_ref().unwrap_or(doc);
            let followers = &self.followers;
            let busy = |root: u64| followers.contains_key(&root);
            // The flow is simulated for its efficiency: a robot's way is not
            // checked for collisions — the first way it reaches is taken.
            let mut check = |_: &Document,
                             _: u64,
                             _: &crate::program::Program,
                             _: &std::collections::HashSet<u64>,
                             _: &[kreate_math::DVec3]| 0;
            let mut engine = Engine {
                scene,
                cell: &mut self.cell,
                posing: &mut self.posing,
                runners: &mut self.runners,
                carry: &mut self.carrying,
            };
            // A program just started begins at the moment it was.
            let mut t = if engine.begins() {
                prev_time
            } else {
                engine.next(prev_time, time)
            };
            loop {
                let moved = engine.step(t, now, &busy, &mut check);
                touched |= moved.touched;
                // The robots their programs move, drawn where they now are.
                for root in moved.robots {
                    crate::pose::mark(scene, root, &mut self.placed);
                }
                // A process flow's warm-up over: its record begins again from here.
                if engine.cell.take_warmed() {
                    self.timeline = Some(Timeline::new(t));
                    self.timeline_told = None;
                    touched = true;
                }
                if let Some(timeline) = self.timeline.as_mut().filter(|line| {
                    !line.ended() && (!engine.runners.is_empty() || engine.cell.flow_running())
                }) {
                    timeline.sample(t, engine.activities());
                }
                if t >= time {
                    break;
                }
                // Asked to run faster than this computer works it out: as
                // far as it got, the clock no further, so that the page
                // still answers — and the run is the same, only slower.
                if now.elapsed() >= MOST_WORK {
                    self.clock.held_to(t);
                    break;
                }
                t = engine.next(t, time);
            }
            self.base = base;
        }
        let time = self.clock.time;
        let scene = self.base.as_ref().unwrap_or(doc);
        // Machines following real ones: their agents asked, their states
        // taken.
        let (feeds, sources): (Vec<_>, Vec<_>) = self
            .cell
            .mirror_sources()
            .into_iter()
            .partition(|(_, s)| matches!(s, crate::mtconnect::Source::Mqtt { .. }));
        // AMRs following real ones: their fleet's messages, their places.
        self.feeds
            .retain(|uid, (s, _)| feeds.iter().any(|(u, f)| u == uid && f == s));
        for (uid, source) in feeds {
            let crate::mtconnect::Source::Mqtt {
                broker,
                topic,
                user,
                password,
            } = &source
            else {
                continue;
            };
            let (_, feed) = self.feeds.entry(uid).or_insert_with(|| {
                (
                    source.clone(),
                    crate::mqtt::Feed::start(broker, user, password, topic),
                )
            });
            let seen = feed.rover();
            self.cell
                .follow_amr(scene, uid, seen.as_ref(), feed.to_json());
        }
        self.mirrors
            .retain(|uid, m| sources.iter().any(|(u, s)| u == uid && *s == m.source));
        for (uid, source) in sources {
            let link = self
                .mirrors
                .entry(uid)
                .or_insert_with(|| crate::mtconnect::Mirror::start(source));
            self.cell
                .mirror(uid, link.observation().as_ref(), time, link.to_json());
            // A umati server's certificate met first is trusted, and kept,
            // its link going on as it is.
            if let Some(thumbprint) = link.thumbprint() {
                if let Some(source) = self.cell.trust_mirror(uid, &thumbprint) {
                    link.source = source;
                }
            }
        }
        touched |= self.cell.take_changed();
        // Real robots followed: posed as they stand, their grippers as their
        // outputs say.
        touched |= {
            let base = self.base.take();
            let scene = base.as_ref().unwrap_or(doc);
            let moved = self.follow_on(scene);
            self.base = base;
            moved
        };
        self.link_reach(doc, now);
        let scene = self.base.as_ref().unwrap_or(doc);
        // A PLC's commands given, the machines' states handed back.
        let mut starts: Vec<u64> = Vec::new();
        if self.plc.on() {
            let runners = &self.runners;
            let robot = |root: u64| {
                runners
                    .iter()
                    .find(|r| r.root == root)
                    .map_or((false, false), |r| (!r.stopped(), r.finished()))
            };
            let exchange = self.cell.plc_exchange(scene, &self.plc.read(), &robot);
            let errors = exchange.errors;
            // Robots the PLC starts and stops.
            for root in exchange.stop {
                self.runners.retain(|r| r.root != root);
                touched = true;
            }
            // Started once the scene is let go of, below.
            starts = exchange.start;
            self.plc.warn(errors);
            self.plc.hand(self.cell.plc_reads(), exchange.writes);
            // The server certificate met first is trusted, and kept.
            if self.plc.trust_on_first_use().is_some() {
                self.plc_changed = true;
            }
            touched |= self.cell.take_changed();
        }
        // A program going round is kept supplied, as an operator would:
        // raw parts on the infeed, finished parts off the outfeed — whole
        // pallets at a time for the pallets it goes through place by place.
        for runner in self.runners.iter().filter(|r| r.looping() && !r.stopped()) {
            self.cell.swap_pallets(scene, &runner.counted_pallets());
            touched |= self.cell.take_changed();
        }
        // A sweep or another study done, or further on.
        if let Some(now) = &mut self.studying {
            use std::sync::atomic::Ordering::Relaxed;
            match now.found.try_recv() {
                Ok(found) if now.what["study"] == COMPARE => {
                    // Stopped, the last comparison stays.
                    if let Ok(Value::Array(compared)) = found {
                        self.compared = compared;
                    }
                    self.studying = None;
                    touched = true;
                }
                Ok(found) => {
                    let mut what = now.what.clone();
                    match found {
                        Ok(v) => what["results"] = v,
                        Err(e) => what["error"] = Value::String(e),
                    }
                    if what["study"].is_null() {
                        self.swept = what;
                    } else {
                        self.studied = what;
                    }
                    self.studying = None;
                    touched = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    let done = now.progress.done.load(Relaxed);
                    let of = now.progress.of.load(Relaxed).max(1);
                    // Told by the hundredth, not by the run.
                    let at = done * 100 / of;
                    if at != now.told {
                        now.told = at;
                        touched = true;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.studying = None;
                    touched = true;
                }
            }
        }
        // While a run goes on, the timeline grows with it.
        let flowing = self.cell.flow_running();
        if let Some(timeline) = self
            .timeline
            .as_mut()
            .filter(|_| !self.runners.is_empty() || flowing)
        {
            // The tick the last run stops on is recorded too: an alarm shows.
            if !timeline.ended() {
                let lanes = crate::engine::activities(scene, &self.runners, &self.cell);
                timeline.sample(time, lanes);
                if self.runners.iter().all(|r| r.stopped()) && !flowing {
                    timeline.end();
                }
            }
        }
        // Robots the PLC started.
        for root in starts {
            let name = crate::collide::label(self.base.as_ref().unwrap_or(doc), root);
            if let Err(e) = self.play(doc, root) {
                self.plc.warn(vec![format!("{name}: {e}")]);
            }
            touched = true;
        }
        touched
    }

    /// While a program runs or a PLC is linked, every so often whether or
    /// not anything moved:
    /// a pause counting down, a wait going on, shown as they go.
    fn ticking(&mut self) -> bool {
        // A PLC linked changes on its own: its state, its values.
        if !self.runners.iter().any(|r| !r.stopped()) && !self.plc.on() {
            return false;
        }
        let due = self
            .ticked
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(250));
        if due {
            self.ticked = Some(Instant::now());
        }
        due
    }

    /// Whether the simulation's clock moves on: a program or the cell
    /// running, and not paused. A PLC or a real machine linked does not by
    /// itself: what they change, they change at once.
    fn keeps_time(&self) -> bool {
        !self.clock.paused && self.active()
    }

    /// Whether a program or the cell is running, paused or not.
    fn active(&self) -> bool {
        self.runners.iter().any(|r| !r.stopped()) || self.cell.is_running()
    }

    /// Whether a flow simulation or robot program execution is currently on
    /// (including while paused), locking structural scene edits.
    fn run_on(&self) -> bool {
        self.cell.flow_running() || self.runners.iter().any(|r| !r.stopped())
    }

    /// Whether anything is to be looked at by the clock: the loop then
    /// keeps time, rather than waiting for the next request.
    fn running(&self) -> bool {
        self.keeps_time()
            || self.plc.on()
            || !self.mirrors.is_empty()
            || !self.followers.is_empty()
            || !self.feeds.is_empty()
            || self.studying.is_some()
            || !self.importing.is_empty()
    }

    /// Each robot link of the flow: whether its robot reaches both ends,
    /// worked out again, a second apart at most, when the links, their
    /// ends or the robots have moved — not as doors and arms move.
    fn link_reach(&mut self, doc: &Document, now: Instant) {
        if self
            .reach_at
            .is_some_and(|t| now.duration_since(t).as_secs_f64() < 1.0)
        {
            return;
        }
        self.reach_at = Some(now);
        let base = self.base.take();
        let scene = base.as_ref().unwrap_or(doc);
        let links = self.cell.robot_links();
        let cm = |v: kreate_math::DVec3| {
            format!("{:.0},{:.0},{:.0}", v.x * 100.0, v.y * 100.0, v.z * 100.0)
        };
        let mut key = String::new();
        let mut ends = Vec::new();
        for (a, b, r) in &links {
            let e = self.cell.link_ends(scene, *a, *b);
            if let Some((p, q)) = e {
                key += &format!("{a}>{b}:{r:?}@{}|{};", cm(p), cm(q));
            }
            ends.push(e);
        }
        if !links.is_empty() {
            for r in kynex_model::robots(scene) {
                if let Some(id) = crate::cell::id_of(scene, r.root) {
                    key += &format!("R{}@{};", r.root, cm(scene.world_transform(id).translation));
                }
            }
        }
        if key != self.reach_key {
            self.reach_key = key;
            let grippers = self.cell.grippers();
            let mut reach = std::collections::BTreeMap::new();
            for ((a, b, r), e) in links.iter().zip(ends) {
                let why = match e {
                    Some((p, q)) => self
                        .carrying
                        .reaches(scene, &self.posing, &grippers, *r, p, q)
                        .err(),
                    None => Some("연결의 양 끝 위치를 알 수 없습니다".into()),
                };
                reach.insert((*a, *b), why);
            }
            self.cell.set_link_reach(reach);
        }
        self.base = base;
    }

    /// Each robot with a grip point and whether it reaches both ends of
    /// the link `from` → `to`: for the page's menu.
    fn link_reach_of(&mut self, doc: &Document, from: u64, to: u64) -> Value {
        let base = self.base.take();
        let scene = base.as_ref().unwrap_or(doc);
        let grippers = self.cell.grippers();
        let ends = self.cell.link_ends(scene, from, to);
        let mut out = Vec::new();
        for r in kynex_model::robots(scene) {
            let has = kynex_kin::Kinematics::of(scene, r.root)
                .is_some_and(|kin| grippers.iter().any(|g| kin.contains(*g)));
            if !has {
                continue;
            }
            let why = match ends {
                Some((p, q)) => self
                    .carrying
                    .reaches(scene, &self.posing, &grippers, Some(r.root), p, q)
                    .err(),
                None => Some("연결의 양 끝 위치를 알 수 없습니다".into()),
            };
            out.push(serde_json::json!({
                "robot": r.root.to_string(),
                "name": crate::collide::label(scene, r.root),
                "reach": why.is_none(),
                "why": why,
            }));
        }
        self.base = base;
        serde_json::json!({ "ok": true, "robots": out })
    }

    /// Starts robot `root`'s program, from its start. The other robots'
    /// programs go on: a cell runs together. With none going on, the run
    /// is a new one, with a new record.
    fn play(&mut self, doc: &Document, root: u64) -> Result<(), String> {
        if self.followers.contains_key(&root) {
            return Err("실제 로봇을 따라가는 중에는 프로그램을 실행하지 않습니다".into());
        }
        // Its calls replaced by what they call.
        let (program, origin) = self.posing.runnable(root)?;
        // A program set going goes: the clock is not left paused.
        self.clock.paused = false;
        let scene = self.base.as_ref().unwrap_or(doc);
        let mut runner = Runner::new(root, program, scene, self.clock.time)?;
        runner.origin = origin;
        let alone = !self.runners.iter().any(|r| r.root != root && !r.stopped());
        self.runners.retain(|r| r.root != root && !r.stopped());
        self.runners.push(runner);
        // Parts to take: the infeed stocked as the run starts.
        self.cell.stock(scene);
        if alone {
            self.timeline = Some(Timeline::new(self.clock.time));
            self.timeline_told = None;
        }
        Ok(())
    }

    /// Runs a program, stops it, or sets the clock's speed.
    fn run_op(&mut self, doc: &Document, op: &str, body: &str) -> String {
        let req: Value = serde_json::from_str(body).unwrap_or_default();
        let answer = match op {
            "speed" => match req["speed"].as_f64() {
                Some(v) if v > 0.0 => {
                    self.clock.speed = v.clamp(0.1, MOST_SPEED);
                    Ok(())
                }
                _ => Err("speed is a positive number".to_string()),
            },
            // One robot's program, or every one's.
            // Everything back as it was before the run: programs and the
            // flow stopped, every part taken away, the robots posed as they
            // stood when it started.
            // Everything held where it is, to go on from there.
            "pause" => {
                self.clock.paused = true;
                Ok(())
            }
            "resume" => {
                self.clock.paused = false;
                Ok(())
            }
            "reset_run" => {
                // A fresh start: not paused, at 1×.
                self.clock.paused = false;
                self.clock.speed = 1.0;
                self.runners.clear();
                self.carrying = Default::default();
                let scene = self.base.as_ref().unwrap_or(doc);
                self.cell.handle(scene, r#"{"op":"flow","action":"reset"}"#);
                self.cell.handle(scene, r#"{"op":"clear_parts"}"#);
                if let Some(held) = self.before_run.take() {
                    let moved = self.posing.hold_again(scene, held);
                    self.placed.changed.extend(moved.changed);
                }
                self.timeline = None;
                self.timeline_told = None;
                Ok(())
            }
            "stop" => {
                match req["robot"].as_str().and_then(|s| s.parse::<u64>().ok()) {
                    Some(root) => self.runners.retain(|r| r.root != root),
                    None => {
                        self.runners.clear();
                        self.clock.paused = false;
                        let scene = self.base.as_ref().unwrap_or(doc);
                        self.cell.handle(scene, r#"{"op":"flow","action":"stop"}"#);
                    }
                }
                Ok(())
            }
            _ => req["robot"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or_else(|| "no robot".to_string())
                .and_then(|root| self.play(doc, root)),
        };
        match answer {
            Ok(()) => serde_json::json!({ "ok": true }),
            Err(e) => serde_json::json!({ "ok": false, "error": e }),
        }
        .to_string()
    }

    /// Follows a real UR robot over RTDE (`host`), or stops (no host).
    fn follow_op(&mut self, doc: &Document, body: &str) -> String {
        let req: Value = serde_json::from_str(body).unwrap_or_default();
        let scene = self.base.as_ref().unwrap_or(doc);
        let answer = (|| -> Result<(), String> {
            let root = req["robot"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or("no robot")?;
            let host = req["host"].as_str().map(str::trim).unwrap_or("");
            self.followers.remove(&root);
            self.followed.remove(&root);
            if host.is_empty() {
                return Ok(());
            }
            let kin = kynex_kin::Kinematics::of(scene, root).ok_or("no such robot")?;
            if kin.vars.len() != 6 {
                return Err("실제 로봇 따라가기는 6축 UR 로봇만 됩니다 (RTDE)".into());
            }
            let plain = host.len() <= 100
                && host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'));
            if !plain {
                return Err("로봇 주소는 IP나 호스트 이름입니다 (예: 192.168.0.10)".into());
            }
            // The program shown stops: the robot is the real one's now.
            self.runners.retain(|r| r.root != root);
            self.followers
                .insert(root, crate::rtde::Follow::start(host));
            Ok(())
        })();
        match answer {
            Ok(()) => serde_json::json!({ "ok": true }),
            Err(e) => serde_json::json!({ "ok": false, "error": e }),
        }
        .to_string()
    }

    /// Each robot followed posed as the real one stands, and its grip
    /// points closed or opened as its outputs wired to them say. Returns
    /// whether anything moved.
    fn follow_on(&mut self, scene: &Document) -> bool {
        let mut touched = false;
        let io = if self.followers.is_empty() {
            return false;
        } else {
            self.cell.export(scene)
        };
        let roots: Vec<u64> = self.followers.keys().copied().collect();
        for root in roots {
            let Some(state) = self.followers[&root].state() else {
                continue;
            };
            let Some(kin) = kynex_kin::Kinematics::of(scene, root) else {
                continue;
            };
            if self.followed.get(&root) != Some(&state.q) {
                self.followed.insert(root, state.q);
                self.posing.hold_at(&kin, root, &state.q);
                crate::pose::mark(scene, root, &mut self.placed);
                touched = true;
            }
            for gripper in io.grippers.iter().filter(|g| kin.contains(**g)) {
                let Some(port) = io.port(*gripper, "close") else {
                    continue;
                };
                let closed = state.output(port);
                if self.follow_grips.get(gripper) == Some(&closed) {
                    continue;
                }
                let first = !self.follow_grips.contains_key(gripper);
                self.follow_grips.insert(*gripper, closed);
                // Seen first: only noted, not acted on.
                if first {
                    continue;
                }
                let posed = self.posing.shown(scene);
                let at = posed.as_ref().unwrap_or(scene);
                let _ = if closed {
                    self.cell.grip(at, *gripper)
                } else {
                    self.cell.release(at, *gripper)
                };
                touched |= self.cell.take_changed();
            }
        }
        touched
    }

    /// The robots followed, and how it is going, for the page.
    fn following_json(&self) -> Value {
        Value::Object(
            self.followers
                .iter()
                .map(|(root, f)| (root.to_string(), f.to_json()))
                .collect(),
        )
    }

    /// Saves the cell as it stands as a scenario, takes one back, removes
    /// one, or runs them all and compares them.
    fn scenario_op(&mut self, doc: &Document, body: &str) -> String {
        let req: Value = serde_json::from_str(body).unwrap_or_default();
        let index = req["index"]
            .as_u64()
            .map(|i| i as usize)
            .filter(|i| *i < self.scenarios.len());
        let answer: Result<(), String> = match req["action"].as_str().unwrap_or_default() {
            "save" => {
                let name = req["name"].as_str().map(str::trim).unwrap_or_default();
                let name = if name.is_empty() {
                    format!("시나리오 {}", self.scenarios.len() + 1)
                } else {
                    name.to_string()
                };
                let scene = self.base.as_ref().unwrap_or(doc);
                let saved = scenario::snapshot(
                    &name,
                    self.posing.saved_programs(scene),
                    self.cell.to_saved(),
                    self.library.items_saved(),
                );
                // The same name again: saved over.
                match self
                    .scenarios
                    .iter()
                    .position(|s| s["name"] == name.as_str())
                {
                    Some(i) => self.scenarios[i] = saved,
                    None => self.scenarios.push(saved),
                }
                self.scenarios_changed = true;
                Ok(())
            }
            "load" => index.ok_or("no such scenario".to_string()).map(|i| {
                let s = self.scenarios[i].clone();
                let list = |key: &str| s[key].as_array().cloned().unwrap_or_default();
                let prev_held: Vec<u64> = self.posing.held_now().into_keys().collect();
                self.runners.clear();
                self.carrying = Default::default();
                self.before_run = None;
                self.clock.paused = false;
                self.reach_key.clear();
                self.reach_at = None;
                self.timeline = None;
                self.timeline_told = None;
                self.library.restore_items(&list("library"));
                self.cell.restore(list("cell"));
                self.posing.restore(list("programs"));
                self.replaced(doc);
                let scene = self.base.as_ref().unwrap_or(doc);
                for root in prev_held {
                    crate::pose::mark(scene, root, &mut self.placed);
                }
            }),
            "remove" => index.ok_or("no such scenario".to_string()).map(|i| {
                self.scenarios.remove(i);
                self.compared.clear();
                self.scenarios_changed = true;
            }),
            "run" | "sweep" | "study" if self.studying.is_some() => {
                Err("비교를 이미 실행하고 있습니다".into())
            }
            // No more of the study running: what it is at is finished.
            "stop" => {
                if let Some(s) = &self.studying {
                    s.progress
                        .stop
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
                Ok(())
            }
            // How long the cell as it stands takes to settle, which of its
            // settings is worth changing, or which are best together.
            "study" => self.study(doc, &req),
            // One setting of one component, tried at each of some values,
            // on the cell as it stands.
            "sweep" => (|| {
                let object = req["object"].as_str().ok_or("no object")?.to_string();
                let prop = req["prop"].as_str().ok_or("no prop")?.to_string();
                let values: Vec<f64> = req["values"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_f64)
                    .filter(|v| v.is_finite())
                    .collect();
                if values.is_empty() || values.len() > scenario::MOST_VALUES {
                    return Err(format!("값은 1–{}개입니다", scenario::MOST_VALUES));
                }
                let seconds = req["seconds"]
                    .as_f64()
                    .unwrap_or(3600.0)
                    .clamp(60.0, 86400.0);
                let reps = req["reps"].as_u64().unwrap_or(1).clamp(1, 50) as usize;
                let base = self.as_it_stands(doc);
                let name = base["cell"]
                    .as_array()
                    .and_then(|c| c.iter().find(|r| r["object"] == object.as_str()))
                    .map(|r| r["name"].clone())
                    .ok_or("그 컴포넌트에는 셀 역할이 없습니다")?;
                let what = serde_json::json!({
                    "object": object, "name": name, "prop": prop,
                    "label": req["label"].as_str().unwrap_or(&prop),
                    "unit": req["unit"].as_str().unwrap_or_default(),
                    "scale": req["scale"].as_f64().unwrap_or(1.0),
                    "values": values,
                });
                let session = doc.clone();
                self.begin_study(what, move |p| {
                    scenario::sweep(&session, &base, (&object, &prop), &values, seconds, reps, p)
                        .map(Value::Array)
                });
                Ok(())
            })(),
            "run" => {
                let seconds = req["seconds"]
                    .as_f64()
                    .unwrap_or(3600.0)
                    .clamp(60.0, 86400.0);
                // Each as often as asked, its own random numbers each time.
                let reps = req["reps"].as_u64().unwrap_or(1).clamp(1, 50) as usize;
                // Or as often as it takes to be sure to within so much.
                let precision = req["precision"].as_f64().unwrap_or(0.0).clamp(0.0, 0.5);
                let (session, scenarios, assets) = (
                    doc.clone(),
                    self.scenarios.clone(),
                    self.library.all_assets_saved(),
                );
                self.begin_study(serde_json::json!({ "study": COMPARE }), move |p| {
                    let whole: Vec<Value> = scenarios
                        .iter()
                        .map(|s| scenario::with_assets(s, &assets))
                        .collect();
                    scenario::compare(&session, &whole, seconds, reps, precision, p)
                        .map(Value::Array)
                });
                Ok(())
            }
            other => Err(format!("unknown action {other:?}")),
        };
        match answer {
            Ok(()) => serde_json::json!({ "ok": true }),
            Err(e) => serde_json::json!({ "ok": false, "error": e }),
        }
        .to_string()
    }

    /// Runs a study away from the loop: `work`, told how far it is by the
    /// progress it is given. Its result comes with `what`, what it is of.
    fn begin_study(
        &mut self,
        what: Value,
        work: impl FnOnce(&study::Progress) -> Result<Value, String> + Send + 'static,
    ) {
        let (send, found) = std::sync::mpsc::channel();
        let progress = Arc::new(study::Progress::default());
        let theirs = progress.clone();
        std::thread::spawn(move || {
            let _ = send.send(work(&theirs));
        });
        self.studies += 1;
        self.studying = Some(Studying {
            what,
            found,
            progress,
            told: 0,
        });
    }

    /// The cell as it stands, as a scenario to run.
    fn as_it_stands(&mut self, doc: &Document) -> Value {
        let scene = self.base.as_ref().unwrap_or(doc);
        scenario::snapshot(
            "",
            self.posing.saved_programs(scene),
            self.cell.to_saved(),
            self.library.to_saved(),
        )
    }

    /// Begins the study `req` asks for on the cell as it stands: `warmup`,
    /// `sensitivity` or `optimise` (see `study`).
    fn study(&mut self, doc: &Document, req: &Value) -> Result<(), String> {
        let seconds = req["seconds"]
            .as_f64()
            .unwrap_or(3600.0)
            .clamp(60.0, 864_000.0);
        let reps = req["reps"].as_u64().unwrap_or(5).clamp(1, 50) as usize;
        let (session, base) = (doc.clone(), self.as_it_stands(doc));
        let kind = req["study"].as_str().unwrap_or_default().to_string();
        let what = serde_json::json!({ "study": kind });
        match kind.as_str() {
            "warmup" => self.begin_study(what, move |p| {
                study::warmup(&session, &base, seconds, reps, p)
            }),
            "sensitivity" => {
                let by = req["by"].as_f64().unwrap_or(0.1).clamp(0.01, 0.9);
                self.begin_study(what, move |p| {
                    study::sensitivity(&session, &base, seconds, reps, by, p)
                });
            }
            "optimise" => {
                let vary = req["vary"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(study::Vary::of)
                    .collect::<Result<Vec<_>, _>>()?;
                if vary.is_empty() || vary.len() > study::MOST_VARIED {
                    return Err(format!("변수는 1–{}개입니다", study::MOST_VARIED));
                }
                let how = study::Search {
                    goal: study::Goal::of(req["goal"].as_str().unwrap_or("rate"))?,
                    least_rate: req["least_rate"].as_f64().unwrap_or(0.0).max(0.0),
                    tries: req["tries"].as_u64().unwrap_or(60).clamp(2, 1000) as usize,
                    seconds,
                    reps,
                };
                self.begin_study(what, move |p| {
                    study::optimise(&session, &base, &vary, how, p)
                });
            }
            other => return Err(format!("모르는 분석입니다: {other}")),
        }
        Ok(())
    }

    /// The `scenarios` event: those saved, and the last comparison.
    fn scenarios_json(&self) -> String {
        let count = |s: &Value, key: &str, kind: &str| {
            s[key].as_array().map_or(0, |l| {
                l.iter()
                    .filter(|v| kind.is_empty() || v["kind"] == kind)
                    .count()
            })
        };
        serde_json::json!({
            "list": self.scenarios.iter().map(|s| serde_json::json!({
                "name": s["name"],
                // What works on parts: machines and stations.
                "machines": count(s, "cell", "cnc")
                    + count(s, "cell", "molder")
                    + count(s, "cell", "station"),
                "programs": count(s, "programs", ""),
                "equipment": count(s, "library", ""),
            })).collect::<Vec<_>>(),
            "compared": self.compared,
            "comparing": self.studying.as_ref().is_some_and(|s| s.what["study"] == COMPARE),
            "sweeping": self.studying.as_ref().is_some_and(|s| s.what["study"].is_null()),
            "swept": self.swept,
            // Which study runs, and how far it is, in hundredths; and the
            // last one's result.
            "studying": self
                .studying
                .as_ref()
                .map(|s| s.what["study"].clone())
                .filter(|s| *s != COMPARE),
            "progress": self.studying.as_ref().map(|s| s.told),
            "studied": self.studied,
            "begun": self.studies,
        })
        .to_string()
    }

    /// Tells the viewers how the robots are posed here, their programs,
    /// the cell and the equipment, and saves what changed.
    fn tell(&mut self, server: &Server, doc: &Document, replaced: bool) {
        let scene = self.base.as_ref().unwrap_or(doc);
        let running = Value::Array(
            self.runners
                .iter()
                .map(|r| r.to_json(self.clock.time))
                .collect(),
        );
        let mut pose: Value =
            serde_json::from_str(&self.posing.to_json(running, self.clock.to_json()))
                .unwrap_or_default();
        pose["following"] = self.following_json();
        server.state("pose", &pose.to_string());
        // At its pace while the run goes on; at once when it has ended, so
        // the last of it is shown; `"null"` when cleared or before a run.
        if let Some(timeline) = self.timeline.as_ref() {
            self.timeline_empty_told = false;
            let ended = timeline.ended();
            // A long one is a megabyte: the longer, the less often.
            let every = TIMELINE_EVERY
                .mul_f64(1.0 + timeline.spans() as f64 / TIMELINE_LONG)
                .min(TIMELINE_SELDOM);
            let due =
                self.timeline_told.is_none_or(
                    |(at, told)| {
                        if ended {
                            !told
                        } else {
                            at.elapsed() >= every
                        }
                    },
                );
            if due {
                server.state("timeline", &timeline.to_json().to_string());
                self.timeline_told = Some((Instant::now(), ended));
            }
        } else if !self.timeline_empty_told || replaced {
            server.state("timeline", "null");
            self.timeline_told = None;
            self.timeline_empty_told = true;
        }
        let due = replaced
            || std::mem::take(&mut self.asked)
            || self.cell_told.is_none_or(|t| t.elapsed() >= CELL_EVERY);
        if due {
            server.state("cell", &self.cell.to_json(scene));
            self.cell_told = Some(Instant::now());
        }
        server.state("library", &self.library.to_json());
        server.state("templates", self.library.thumbnails());
        server.state("scenarios", &self.scenarios_json());
        let programs = self.posing.take_programs_changed();
        let items = self.library.take_items_changed();
        // Told again when the equipment changed too: a robot taken away
        // takes its paths with it, one moved moves them.
        if programs || items || replaced {
            server.state(
                "programs",
                &self
                    .posing
                    .programs_json(scene, &mut self.collider, &self.cell),
            );
        }
        let roles = self.cell.take_roles_changed();
        let scenarios = std::mem::take(&mut self.scenarios_changed);
        let plc = std::mem::take(&mut self.plc_changed);
        server.state("plc", &self.plc.to_json().to_string());
        // The drawing only when it changed: it may be megabytes.
        if !self.floor_told {
            server.state("floor", &self.floor.to_json().to_string());
            self.floor_told = true;
        }
        let floor = std::mem::take(&mut self.floor_changed);
        server.state("history", &self.history_json().to_string());
        if programs || roles || items || scenarios || plc || floor || replaced {
            match self.save(doc) {
                Ok(()) => self.save_error = None,
                Err(e) => {
                    println!("프로젝트를 저장하지 못했습니다: {e}");
                    self.save_error = Some(e);
                }
            }
        }
        // Another device is told the project's name, not where this
        // computer keeps it (its user's name is in the path).
        let project = self.project_json();
        let mut named = project.clone();
        named["path"] = Value::Null;
        named["dir"] = Value::Null;
        named["save_error"] = Value::Null;
        server.state_for("project", &project.to_string(), Some(&named.to_string()));
    }

    /// Writes the project file as things stand.
    fn save(&mut self, doc: &Document) -> Result<(), String> {
        let scene = self.base.as_ref().unwrap_or(doc);
        let rest = Project {
            cell: self.cell.to_saved(),
            library: self.library.to_saved(),
            scenarios: self.scenarios.clone(),
            floor: self.floor.to_json(),
            plc: {
                let mut plc = self.plc.settings.to_json();
                plc["signals"] = self.cell.signals_saved();
                plc
            },
        };
        self.posing.save(scene, rest)
    }

    /// The `project` event: the project file open, and where projects are
    /// kept.
    fn project_json(&self) -> Value {
        serde_json::json!({
            "name": self.file.file_stem().map(|s| s.to_string_lossy().to_string()),
            "path": self.file.display().to_string(),
            "dir": self.projects.display().to_string(),
            "save_error": self.save_error,
        })
    }

    /// Makes a new project, opens one, or saves this one under another
    /// name; or lists those in the projects folder, and the demos that come
    /// with KYNEX; or opens a demo, as a copy of it in that folder. Only by
    /// name, in that folder: no path from a page reaches the file system.
    fn project_op(&mut self, doc: &Document, body: &str) -> String {
        let req: Value = serde_json::from_str(body).unwrap_or_default();
        let dir = self.projects.clone();
        // Opening another, this one saved first; or not, put back as it was
        // last saved.
        let keep = req["keep"] != false;
        let named = || -> Result<PathBuf, String> {
            let name = project_name(req["name"].as_str().unwrap_or(""))?;
            Ok(dir.join(format!("{name}.json")))
        };
        let answer: Result<Value, String> = match req["action"].as_str().unwrap_or_default() {
            "list" => {
                let mut projects = list_projects(&dir);
                // The one open, if it is one of these.
                for p in &mut projects {
                    let file = dir.join(format!("{}.json", p["name"].as_str().unwrap_or("")));
                    p["current"] = (file == self.file).into();
                }
                let demos: Vec<Value> = crate::demos::DEMOS
                    .iter()
                    .map(|d| serde_json::json!({ "name": d.name, "about": d.about }))
                    .collect();
                // And the samples, one for each thing KYNEX does, with the
                // level each is for.
                let samples: Vec<Value> = crate::demos::SAMPLES
                    .iter()
                    .map(|(level, d)| serde_json::json!({ "name": d.name, "about": d.about, "level": level }))
                    .collect();
                Ok(serde_json::json!({ "projects": projects, "demos": demos, "samples": samples }))
            }
            // A demo: copied into the projects folder, not over a project
            // of that name there, and opened.
            "demo" => crate::demos::demo(req["name"].as_str().unwrap_or(""))
                .ok_or_else(|| "그 이름의 예제가 없습니다".to_string())
                .and_then(|demo| crate::demos::copy(demo, &dir))
                .and_then(|file| {
                    let name = file.file_stem().map(|s| s.to_string_lossy().to_string());
                    // A copy opened again while another's work was shown
                    // in it is the demo's no more.
                    let again = file == self.file;
                    self.switch(doc, &file, keep)?;
                    if !again {
                        crate::demos::opened(&file);
                    }
                    Ok(serde_json::json!({ "name": name }))
                }),
            "new" => named().and_then(|file| {
                if file.exists() {
                    return Err("같은 이름의 프로젝트가 이미 있습니다".into());
                }
                self.switch(doc, &file, keep)
            }),
            "open" => named().and_then(|file| {
                if !file.is_file() {
                    return Err("그 이름의 프로젝트가 없습니다".into());
                }
                self.switch(doc, &file, keep)
            }),
            // This project as it stands, kept: what it goes back to if
            // another is opened without saving it.
            "save" => self.save(doc).map(|()| {
                self.kept = std::fs::read_to_string(&self.file).ok();
                Value::Null
            }),
            "save_as" => named().and_then(|file| {
                if file.exists() {
                    return Err("같은 이름의 프로젝트가 이미 있습니다".into());
                }
                std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                // Held from now on in place of the old one.
                let lock = crate::paths::hold(&file)?;
                let before = std::mem::replace(&mut self.file, file.clone());
                self.posing.set_file(&file);
                if let Err(e) = self.save(doc) {
                    self.posing.set_file(&before);
                    self.file = before;
                    return Err(e);
                }
                self._lock = lock;
                self.kept = std::fs::read_to_string(&file).ok();
                crate::paths::remember(&file);
                println!("프로젝트를 다른 이름으로 저장했습니다: {}", file.display());
                Ok(Value::Null)
            }),
            other => Err(format!("unknown action {other:?}")),
        };
        match answer {
            Ok(Value::Null) => serde_json::json!({ "ok": true }),
            Ok(mut v) => {
                v["ok"] = true.into();
                v
            }
            Err(e) => serde_json::json!({ "ok": false, "error": e }),
        }
        .to_string()
    }

    /// Leaves this project, saved, for the one in `file` (made if it is not
    /// there): what ran stops, the PLC and the real machines are let go,
    /// and the viewers are shown the scene anew.
    fn switch(&mut self, doc: &Document, file: &Path, keep: bool) -> Result<Value, String> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        // The project open now, opened again (a demo's copy, the current
        // one in the list): saved or put back first, then let go of — it is
        // this KYNEX's own lock that would turn it away (on Windows).
        let same = file == self.file
            || (file.exists()
                && std::fs::canonicalize(file).ok() == std::fs::canonicalize(&self.file).ok());
        if same {
            let left = if keep { self.save(doc) } else { self.discard() };
            if let Err(e) = left {
                println!("프로젝트를 저장하지 못했습니다: {e}");
            }
            self._lock = None;
        }
        // Read first: a file that cannot be read leaves this project open.
        let mut next = match Stage::open(Some(file.to_path_buf())) {
            Ok(next) => next,
            Err(e) => {
                if same {
                    self._lock = crate::paths::hold(&self.file).ok().flatten();
                }
                return Err(e);
            }
        };
        next.projects = self.projects.clone();
        if !same {
            let left = if keep { self.save(doc) } else { self.discard() };
            if let Err(e) = left {
                println!("프로젝트를 저장하지 못했습니다: {e}");
            }
        }
        *self = next;
        self.replaced(doc);
        self.save(doc)?;
        self.kept = std::fs::read_to_string(&self.file).ok();
        self.reset = true;
        Ok(Value::Null)
    }

    /// The project file put back as it was last saved on purpose, what
    /// changed since left out; gone, if it was not there then.
    fn discard(&self) -> Result<(), String> {
        let done = match &self.kept {
            Some(text) => std::fs::write(&self.file, text),
            None => match std::fs::remove_file(&self.file) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            },
        };
        done.map_err(|e| format!("{}: {e}", self.file.display()))?;
        println!("저장하지 않고 닫았습니다: {}", self.file.display());
        Ok(())
    }

    /// A request to the placed equipment (`library`), and the cell's roles
    /// it brings, moves or takes away.
    fn library_op(&mut self, doc: &Document, body: &str) -> String {
        // The scene before, to carry the parts on moved equipment with it,
        // and take those on removed equipment away.
        let before = self.base.clone().unwrap_or_else(|| doc.clone());
        let (mut reply, roles) = self.library.handle(body);
        if !roles.stale.is_empty() {
            self.cell.forget(&roles.stale);
            self.posing.forget(&roles.stale);
            self.purge_runtime_links(&roles.stale);
        }
        for (uid, name, kind) in roles.added {
            self.cell.ensure(uid, name, kind);
        }
        for (uid, props) in &roles.props {
            self.cell.set_props(*uid, props);
        }
        for (from, to) in &roles.copied {
            self.cell.copy_props(*from, *to);
        }
        for (uid, name) in &roles.renamed {
            self.cell.rename(*uid, name);
        }
        self.rebase(doc);
        let after = self.base.as_ref().unwrap_or(doc);
        self.cell.carry(&before, after);
        if !roles.removed.is_empty() {
            self.cell.forget(&roles.removed);
            self.posing.forget(&roles.removed);
            self.purge_runtime_links(&roles.removed);
        }
        if self.after_library_op(doc, body, &reply) {
            if let Ok(mut v) = serde_json::from_str::<Value>(&reply) {
                v["auto_linked"] = Value::Bool(true);
                reply = v.to_string();
            }
        }
        reply
    }

    fn purge_runtime_links(&mut self, uids: &[u64]) {
        if uids.is_empty() {
            return;
        }
        let gone: std::collections::HashSet<u64> = uids.iter().copied().collect();
        self.runners.retain(|r| !gone.contains(&r.root));
        self.followers.retain(|r, _| !gone.contains(r));
        self.followed.retain(|r, _| !gone.contains(r));
        self.follow_grips.retain(|g, _| !gone.contains(g));
        self.mirrors.retain(|m, _| !gone.contains(m));
        self.feeds.retain(|a, _| !gone.contains(a));
    }

    /// Reads model file `bytes` (named, and its unit, in `body`) on a thread
    /// of its own; [`Self::imported`] places it when read and answers
    /// `reply`.
    fn import(&mut self, body: &str, bytes: Vec<u8>, reply: std::sync::mpsc::Sender<String>) {
        // A few at a time: each holds its file and what is read of it, and
        // a large one is read for minutes.
        if self.importing.len() >= MOST_IMPORTS {
            self.pending_replies.push((
                reply,
                serde_json::json!({ "ok": false, "error": "다른 모델을 읽는 중입니다. 끝난 뒤 다시 가져오세요" })
                    .to_string(),
            ));
            return;
        }
        let req: Value = serde_json::from_str(body).unwrap_or_default();
        let name = req["name"].as_str().unwrap_or("").to_string();
        let unit = req["unit"].as_f64();
        let keep = req["keep"] == true;
        let (send, read) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(crate::import::read_any(&name, &bytes, unit));
        });
        self.importing.push((read, reply, keep));
    }

    /// Models read since last asked: each kept as the user's own equipment
    /// and placed at the origin, one edit to undo. Whether any was.
    fn imported(&mut self, doc: &Document) -> bool {
        let mut any = false;
        let mut waiting = Vec::new();
        for (read, reply, keep) in std::mem::take(&mut self.importing) {
            let model = match read.try_recv() {
                Ok(model) => model,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    waiting.push((read, reply, keep));
                    continue;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Err("모델을 읽다가 멈췄습니다".to_string())
                }
            };
            let answer = model.and_then(|m| {
                let before = self.snapshot(doc);
                let mut at = [0.0; 3];
                let (key, m) = match m {
                    crate::import::Imported::Shape(m) => {
                        if keep {
                            at = [m.at.x, m.at.y, m.at.z];
                        }
                        (
                            self.library.save_custom(&m.doc, m.root, &m.name, &[])?,
                            m.name_notes(),
                        )
                    }
                    crate::import::Imported::Robot(r) => {
                        let name = r.name.clone();
                        (self.library.add_model(r), (name, Vec::new()))
                    }
                };
                let placed = self.library_op(
                    doc,
                    &serde_json::json!({"op": "place", "template": key, "at": at, "snap": false})
                        .to_string(),
                );
                let placed: Value = serde_json::from_str(&placed).unwrap_or_default();
                self.remember(doc, before, "import", "");
                Ok(serde_json::json!({
                    "ok": true,
                    "key": key,
                    "name": m.0,
                    "item": placed["item"],
                    "notes": m.1,
                    "at": at,
                }))
            });
            any = true;
            let answer = answer.unwrap_or_else(|e| serde_json::json!({ "ok": false, "error": e }));
            self.pending_replies.push((reply, answer.to_string()));
        }
        self.importing = waiting;
        any
    }

    /// What undoing and redoing go back and forward to: the equipment, the
    /// cell's roles, the programs and the PLC's signals.
    fn snapshot(&mut self, doc: &Document) -> Value {
        let scene = self.base.as_ref().unwrap_or(doc);
        serde_json::json!({
            "programs": self.posing.saved_programs(scene),
            "cell": self.cell.to_saved(),
            "library": self.library.items_saved(),
            "library_assets": self.library.asset_keys_saved(),
            "signals": self.cell.signals_saved(),
            // As Visual Components' interact: what is dragged by hand undoes
            // too — robots posed, doors left open.
            "held": self.posing.held_json(),
            "doors": self.cell.doors_json(),
        })
    }

    /// Keeps `before` to undo to, if request `op` (`body`) changed the
    /// project. More of the same edit, close behind, adds nothing.
    fn remember(&mut self, doc: &Document, before: Value, op: &str, body: &str) {
        if self.snapshot(doc) == before {
            return;
        }
        let key = edit_key(op, body);
        let now = Instant::now();
        let h = &mut self.history;
        // Only what goes on and on is one edit: a handle dragged, sizes or a
        // step's numbers typed. Two points taught are two.
        let same = matches!(
            op,
            "move" | "move_many" | "resize" | "edit" | "jog" | "ik" | "door_to"
        ) && h
            .last
            .as_ref()
            .is_some_and(|(k, at)| *k == key && now.duration_since(*at) < ONE_EDIT);
        if !same || h.undo.is_empty() {
            h.undo.push((before, edit_label(op)));
            if h.undo.len() > MOST_UNDONE {
                h.undo.remove(0);
            }
        }
        h.last = Some((key, now));
        h.redo.clear();
    }

    /// Undoes the last edit, or redoes the last undone.
    fn history_op(&mut self, doc: &Document, undo: bool) -> String {
        let popped = if undo {
            self.history.undo.pop()
        } else {
            self.history.redo.pop()
        };
        let Some((state, label)) = popped else {
            let nothing = if undo {
                "되돌릴 것이 없습니다"
            } else {
                "다시 할 것이 없습니다"
            };
            return serde_json::json!({ "ok": false, "error": nothing }).to_string();
        };
        let now = self.snapshot(doc);
        if undo {
            self.history.redo.push((now, label));
        } else {
            self.history.undo.push((now, label));
        }
        self.history.last = None;
        self.restore(doc, &state);
        serde_json::json!({ "ok": true, "edit": label }).to_string()
    }

    /// Puts the project back as `state` (a [`Self::snapshot`]) has it. What
    /// runs stops; the robots stay as posed.
    fn restore(&mut self, doc: &Document, state: &Value) {
        let list = |key: &str| state[key].as_array().cloned().unwrap_or_default();
        // Only what differs: a pose undone leaves the cell, its parts in
        // the machines, as it is.
        let now = self.snapshot(doc);
        let differs = |key: &str| state[key] != now[key];
        let lib_diff = differs("library") || differs("library_assets");
        if lib_diff || ["cell", "signals", "programs"].iter().any(|k| differs(k)) {
            self.runners.clear();
            self.carrying = Default::default();
            self.before_run = None;
            self.clock.paused = false;
            self.reach_key.clear();
            self.reach_at = None;
            self.timeline = None;
            self.timeline_told = None;
            if lib_diff {
                self.library
                    .restore_snapshot(&list("library"), state.get("library_assets"));
            }
            if differs("cell") || lib_diff {
                self.cell.restore(list("cell"));
            }
            if let Err(e) = self.cell.set_signals(&state["signals"]) {
                println!("PLC 신호를 되돌리지 못했습니다: {e}");
            }
            let actives = self.posing.undo_to(list("programs"));
            self.replaced(doc);
            self.posing.set_actives(&actives);
            self.plc_changed = true;
        }
        if differs("held") || lib_diff || differs("programs") {
            let scene = self.base.as_ref().unwrap_or(doc);
            for root in self.posing.set_held(&state["held"]) {
                crate::pose::mark(scene, root, &mut self.placed);
            }
        }
        if differs("doors") || differs("cell") || lib_diff {
            self.cell.set_doors(&state["doors"]);
        }
    }

    /// The `history` event: what undoing and redoing would do.
    fn history_json(&self) -> Value {
        serde_json::json!({
            "undo": self.history.undo.last().map(|(_, l)| l),
            "redo": self.history.redo.last().map(|(_, l)| l),
        })
    }

    /// Whether the project changed and the viewers must be shown all anew.
    fn take_reset(&mut self) -> bool {
        std::mem::take(&mut self.reset)
    }
}

/// When the scene's contacts are next worked out. After every change in a
/// small scene; in a large one, where a check takes tens of milliseconds,
/// at most a quarter of the time, so that the link and the page's requests
/// keep their pace. A change since the last check is always checked in the
/// end.
#[derive(Default)]
struct Checks {
    owed: bool,
    last: Option<Instant>,
    took: Duration,
}

impl Checks {
    fn owe(&mut self) {
        self.owed = true;
    }

    fn due(&self) -> bool {
        self.owed && self.last.is_none_or(|last| last.elapsed() >= self.took * 3)
    }

    fn done(&mut self, took: Duration) {
        self.owed = false;
        self.last = Some(Instant::now());
        self.took = took;
    }
}

/// A scene with no Kreate session: a saved file, or nothing at all for a
/// cell laid out from the library. Only what is asked of KYNEX changes it.
fn offline(
    server: &Server,
    requests: &Receiver<RobotRequest>,
    system: &mut System,
    mut stage: Stage,
    doc: Document,
    label: &str,
    status: Status,
) -> Result<(), String> {
    stage.replaced(&doc);
    let (posed, _) = stage.shown(&doc);
    let shown = posed.as_ref().unwrap_or(&doc);
    server.reset(shown);
    server.status(&status);
    let model = Model::from_document(shown);
    println!(
        "{label}: 물체 {}개, 로봇 {}대. Ctrl+C로 끝냅니다.",
        model.bodies.len(),
        model.robots.len()
    );
    stage.tell(server, &doc, true);
    // What the viewers are owed and not yet sent: while a run goes on by
    // itself, sent together at most UPDATE_EVERY apart — what moved since,
    // as it stands then — not on every tick, which over Wi-Fi a tablet
    // cannot keep up with. What is asked is shown at once.
    let mut owed_scene: Option<(Option<Document>, Changes)> = None;
    let mut sent = Instant::now();
    let mut told = Instant::now();
    let mut tell_owed = false;
    // The scene as last sent, for the collision check; checked at its own
    // pace (see `Checks`), as with a Kreate session.
    let mut last_shown: Option<Document> = None;
    let mut checks = Checks::default();
    loop {
        let waits = stage.running() || owed_scene.is_some() || tell_owed || checks.owed;
        let first = if waits {
            match requests.recv_timeout(Duration::from_millis(5)) {
                Ok(r) => Some(r),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        } else {
            match requests.recv() {
                Ok(r) => Some(r),
                Err(_) => return Ok(()),
            }
        };
        let asked: Vec<RobotRequest> = first.into_iter().chain(requests.try_iter()).collect();
        let asked = system.take(server, asked);
        let any_asked = !asked.is_empty();
        // Asked, or moved on by the clock: a door sliding, a cycle running.
        let touched = stage.answer(&doc, asked);
        let has_replies = any_asked || !stage.pending_replies.is_empty();
        // Another project opened: everything shown anew.
        let reset = stage.take_reset();
        let mut flushed = false;
        if reset {
            owed_scene = None;
            let (posed, _) = stage.shown(&doc);
            server.reset(posed.as_ref().unwrap_or(&doc));
            last_shown = posed;
            sent = Instant::now();
            flushed = true;
            checks.owe();
        } else if touched {
            let (posed, more) = stage.shown(&doc);
            let owed = owed_scene.get_or_insert_with(|| (None, Changes::default()));
            owed.0 = posed;
            owed.1.changed.extend(more.changed);
            owed.1.removed.extend(more.removed);
            owed.1.settings |= more.settings;
        }
        if owed_scene.is_some()
            && (has_replies || !stage.running() || sent.elapsed() >= UPDATE_EVERY)
        {
            let (posed, changes) = owed_scene.take().unwrap_or_default();
            server.update(posed.as_ref().unwrap_or(&doc), Some(&changes));
            last_shown = posed;
            sent = Instant::now();
            flushed = true;
            checks.owe();
        }
        if checks.due() {
            let shown = last_shown.as_ref().unwrap_or(&doc);
            let started = Instant::now();
            let held = stage.cell.held_parts(shown);
            let contacts =
                stage
                    .collider
                    .contacts_with_held(shown, &stage.cell.not_obstacles(), &held);
            server.state("contacts", &collide::contacts_json(shown, &contacts));
            checks.done(started.elapsed());
        }
        tell_owed |= has_replies || touched || reset || stage.ticking();
        if tell_owed && (has_replies || flushed || told.elapsed() >= UPDATE_EVERY) {
            stage.tell(server, &doc, reset);
            told = Instant::now();
            tell_owed = false;
        }
        stage.flush_replies();
    }
}

/// Why request `op` (`body`) from another computer — a viewer shared with
/// `--lan` — is refused, if it could reach a PLC. While KYNEX is linked to
/// one, every request is: what changes the cell, its programs or its
/// machines can change what goes to the PLC, so another computer only
/// watches. Linked or not, so is what sets the PLC up for later: where it
/// is and what is wired to it, a program step on its signals, and a
/// scenario or a project taken back, which brings programs and wiring with
/// it. `None`
/// when it does not.
fn reaches_plc(op: &str, body: &str, linked: bool) -> Option<&'static str> {
    if linked {
        return Some("PLC에 연결된 동안 다른 컴퓨터에서는 보기만 할 수 있습니다");
    }
    if matches!(
        op,
        "plc_link"
            | "plc"
            | "signals"
            | "scenario"
            | "mirror"
            | "follow"
            | "undo"
            | "redo"
            | "ai_settings"
            | "share"
            | "update"
            | "open_url"
    ) {
        return Some(
            "PLC·MTConnect 설정, 시나리오 불러오기, 되돌리기는 KYNEX를 실행한 컴퓨터에서만 할 수 있습니다",
        );
    }
    // Opening a project brings its PLC wiring and machines followed; and
    // its files are this computer's.
    if op == "project" {
        return Some("프로젝트 만들기·열기·저장은 KYNEX를 실행한 컴퓨터에서만 할 수 있습니다");
    }
    // Pasting steps from the host clipboard could duplicate PLC signal steps.
    if op == "steps_paste" {
        return Some("프로그램 단계 붙여넣기는 KYNEX를 실행한 컴퓨터에서만 할 수 있습니다");
    }
    if matches!(op, "add" | "edit") {
        let req: Value = serde_json::from_str(body).unwrap_or_default();
        let kind = req["step"]["type"].as_str().unwrap_or("");
        let cond_kind = req["step"]["cond"]["kind"].as_str().unwrap_or("");
        if kind.starts_with("signal") || cond_kind == "plc" {
            return Some("PLC 신호 동작은 KYNEX를 실행한 컴퓨터에서만 넣을 수 있습니다");
        }
    }
    None
}

/// Whether request `op` mutates scene/cell topology or history and must wait
/// until an active flow or robot program run is stopped or reset.
fn blocked_while_running(op: &str, body: &str) -> bool {
    if library::is_op(op) || convenience::is_op(op) {
        return true;
    }
    if op == "scenario" {
        return serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|v| v["action"].as_str().map(str::to_string))
            .as_deref()
            == Some("load");
    }
    matches!(
        op,
        "undo"
            | "redo"
            | "save_custom"
            | "delete_custom"
            | "import"
            | "floor"
            | "role"
            | "auto"
            | "point"
            | "io"
            | "plc"
            | "signals"
            | "mirror"
            | "door_to"
            | "flow_next"
            | "flow_rework"
            | "flow_recipe"
            | "amr_lanes"
            | "amr_lane"
            | "flow_products"
            | "flow_share"
            | "flow_orders"
            | "operator_skills"
            | "flow_host"
            | "flow_carrier"
            | "hub_link"
            | "flow_settings"
    )
}

/// Whether request `op` can change the project, and so can be undone.
/// Moving robots by hand, running and looking change nothing kept.
fn undoable(op: &str) -> bool {
    !matches!(
        op,
        "" | "play"
            | "pause"
            | "resume"
            | "reset_run"
            | "floor"
            | "flow"
            | "follow"
            | "stop"
            | "speed"
            | "export"
            | "urscript"
            | "reach"
            | "link_reach"
            | "fit_times"
            | "program"
            | "routine_select"
            | "steps_copy"
            | "undo"
            | "redo"
            | "project"
            | "plc_link"
            | "ai_settings"
            | "open_url"
            | "import"
    )
}

/// What an edit is to: its kind and the thing it touches. Edits to one
/// thing close together are one.
fn edit_key(op: &str, body: &str) -> String {
    let req: Value = serde_json::from_str(body).unwrap_or_default();
    let of = |k: &str| req[k].to_string();
    // Several moved together: the same ones.
    let moved: Vec<String> = req["moves"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| m["item"].to_string())
        .collect();
    format!(
        "{op} {} {} {} {} {}",
        of("item"),
        of("object"),
        of("robot"),
        of("index"),
        moved.join(",")
    )
}

/// An edit, as the page says it was undone or redone.
fn edit_label(op: &str) -> &'static str {
    match op {
        "place" => "장비 놓기",
        "move" | "move_many" => "장비 이동",
        "duplicate" => "장비 복제",
        "jog" | "ik" | "goto" | "release" => "로봇 자세",
        "door_to" => "문 열림",
        "import" => "모델 가져오기",
        "lock" => "장비 잠금",
        "rename" => "장비 이름",
        "resize" => "장비 크기·설정",
        "remove" => "장비 삭제",
        "save_custom" | "delete_custom" => "내 장비",
        "teach" => "지점 티칭",
        "retouch" => "지점 다시 티칭",
        "add" => "단계 추가",
        "edit" => "단계 수정",
        "delete" => "단계 삭제",
        "clear" => "프로그램 비우기",
        "shift" | "steps_move" => "단계 순서",
        "steps_paste" => "단계 붙여넣기",
        "copy" => "구간 복제",
        "edge" | "edge_path" => "모서리 경로",
        "auto_teach" => "자동 티칭",
        "wizard" => "라인 마법사",
        "role_many" => "일괄 셀 역할",
        "routine_new" | "routine_rename" | "routine_delete" => "루틴",
        "role" | "auto" => "셀 역할",
        "plc" | "signals" | "io" => "신호 연결",
        "mirror" => "실제 장비 따라가기",
        "scenario" => "시나리오 불러오기",
        _ => "편집",
    }
}

/// A project's name as a file's in the projects folder may be: no folder
/// in it, nothing a file system takes for something else.
fn project_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    let bad = |c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c);
    if name.is_empty() {
        return Err("프로젝트 이름을 넣으세요".into());
    }
    if name.chars().count() > 60 {
        return Err("프로젝트 이름은 60자까지입니다".into());
    }
    if name.chars().any(bad) || name.starts_with('.') || name.ends_with('.') {
        return Err(r#"프로젝트 이름에는 / \ : * ? " < > | 를 쓸 수 없고, 점으로 시작하거나 끝날 수 없습니다"#.into());
    }
    // Names Windows keeps for devices, with any extension.
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if device {
        return Err("그 이름은 Windows가 장치 이름으로 씁니다".into());
    }
    Ok(name.to_string())
}

/// The projects in `dir`, the last changed first: name and when, in
/// seconds since 1970.
fn list_projects(dir: &Path) -> Vec<Value> {
    let mut found: Vec<(String, u64)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension()? != "json" || !entry.file_type().ok()?.is_file() {
                return None;
            }
            let name = path.file_stem()?.to_str()?.to_string();
            project_name(&name).ok()?;
            let modified = entry
                .metadata()
                .ok()?
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            Some((name, modified))
        })
        .collect();
    found.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    found
        .into_iter()
        .take(500)
        .map(|(name, modified)| serde_json::json!({ "name": name, "modified": modified }))
        .collect()
}

fn names(peers: &[(u16, String)]) -> Vec<String> {
    peers.iter().map(|(_, n)| n.clone()).collect()
}

/// What KYNEX itself is asked, beside the scene: sharing the viewer with
/// tablets (`share`), and updating KYNEX (`update`).
struct System {
    share: Share,
    updater: Updater,
}

impl System {
    fn tell_share(&self, server: &Server) {
        // The address and its code: for this computer's page alone.
        server.state_for("share", &self.share.to_json().to_string(), None);
    }

    /// Answers the requests that are KYNEX's own; the rest are the stage's.
    fn take(&mut self, server: &Server, asked: Vec<RobotRequest>) -> Vec<RobotRequest> {
        asked
            .into_iter()
            .filter_map(|request| {
                let body: Value = serde_json::from_str(&request.body).unwrap_or_default();
                let answer = match body["op"].as_str() {
                    Some("share") => {
                        let answer = self.share.op(server, &body, request.local);
                        self.tell_share(server);
                        answer
                    }
                    Some("update") => self.updater.op(&body, request.local),
                    _ => return Some(request),
                };
                let _ = request.reply.send(answer.to_string());
                None
            })
            .collect()
    }
}

/// This machine's address on the local network: the interface a packet to
/// the outside would leave by. Nothing is sent.
pub(crate) fn lan_address() -> String {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("192.0.2.1:9")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".into())
}

/// The default browser, on whichever system this is.
pub(crate) fn open_browser(url: &str) {
    let result = if cfg!(target_os = "windows") {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    if result.is_err() {
        println!("브라우저를 열지 못했습니다. 주소를 직접 여세요: {url}");
    }
}

/// `set` merged into the AI chat's settings `kept`: each provider's
/// fields over what it had, text only and not over-long; an empty one
/// taken away.
fn merge_settings(kept: &mut Value, set: &serde_json::Map<String, Value>) {
    const PROVIDERS: [&str; 4] = ["claude", "openai", "gemini", "exaone"];
    for (k, v) in set {
        match v {
            Value::Object(fields) if PROVIDERS.contains(&k.as_str()) => {
                if !kept[k].is_object() {
                    kept[k] = serde_json::json!({});
                }
                for (f, x) in fields {
                    let Some(text) = x.as_str().filter(|t| t.len() <= 400) else {
                        continue;
                    };
                    if !["key", "model", "url"].contains(&f.as_str()) {
                        continue;
                    }
                    if text.trim().is_empty() {
                        kept[k].as_object_mut().unwrap().remove(f);
                    } else {
                        kept[k][f] = Value::String(text.trim().to_string());
                    }
                }
            }
            Value::String(p) if k == "provider" && PROVIDERS.contains(&p.as_str()) => {
                kept["provider"] = v.clone();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// From another computer: while linked, nothing; linked or not, the
    /// PLC's settings, a program step on its signals, a scenario taken back;
    /// anything else, as before.
    #[test]
    fn another_computer_cannot_reach_the_plc() {
        assert!(reaches_plc("plc_link", "{}", false).is_some());
        assert!(reaches_plc("signals", "{}", false).is_some());
        assert!(reaches_plc("scenario", r#"{"action":"load"}"#, false).is_some());
        let set = r#"{"op":"add","step":{"type":"signal_set","name":"go","value":1}}"#;
        assert!(reaches_plc("add", set, false).is_some());
        let edit = r#"{"op":"edit","index":2,"step":{"type":"signal_wait","name":"go","value":1}}"#;
        assert!(reaches_plc("edit", edit, false).is_some());
        let plc_if = r#"{"op":"add","step":{"type":"if","cond":{"kind":"plc","name":"go","op":"==","value":1}}}"#;
        assert!(reaches_plc("add", plc_if, false).is_some());
        assert!(reaches_plc("steps_paste", "{}", false).is_some());
        assert!(reaches_plc("ai_settings", "{}", false).is_some());
        assert!(reaches_plc("share", "{}", false).is_some());
        assert!(reaches_plc("update", "{}", false).is_some());
        assert!(reaches_plc("open_url", "{}", false).is_some());
        let delay = r#"{"op":"add","step":{"type":"delay","seconds":1}}"#;
        assert!(reaches_plc("add", delay, false).is_none());
        assert!(reaches_plc("play", "{}", false).is_none());
        assert!(reaches_plc("jog", "{}", false).is_none());
        for op in [
            "add",
            "play",
            "machine",
            "role",
            "place",
            "jog",
            "routine_new",
        ] {
            assert!(reaches_plc(op, delay, true).is_some(), "{op}");
        }
    }

    /// A request to the stage as the page sends it, from `local` or not.
    fn ask(stage: &mut Stage, doc: &Document, body: Value, local: bool) -> Value {
        let (reply, answer) = std::sync::mpsc::channel();
        stage.answer(
            doc,
            vec![RobotRequest {
                body: body.to_string(),
                reply,
                local,
                file: None,
            }],
        );
        stage.flush_replies();
        serde_json::from_str(&answer.recv().unwrap()).unwrap()
    }

    /// As Visual Components' interact: a robot's joint dragged (many jogs,
    /// one edit) and a door dragged part open undo and redo like any edit;
    /// undoing a pose leaves the cell's parts where they are.
    #[test]
    fn what_is_dragged_by_hand_is_undone_too() {
        let dir = std::env::temp_dir().join(format!("kynex-undo-drag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let doc = Document::new();
        let mut stage = Stage::open(Some(dir.join("drag.json"))).unwrap();
        stage.replaced(&doc);
        ask(
            &mut stage,
            &doc,
            json!({"op": "place", "template": "ur5e", "at": [0, 0, 0]}),
            true,
        );
        ask(
            &mut stage,
            &doc,
            json!({"op": "place", "template": "cnc_lathe", "at": [2, 0, 0]}),
            true,
        );
        let scene = stage.base.clone().unwrap();
        let robot = kynex_model::robots(&scene)[0].root;
        let kin = kynex_kin::Kinematics::of(&scene, robot).unwrap();
        let joint = kin.vars[0].uid;
        let machine = stage
            .cell
            .to_saved()
            .iter()
            .find(|c| c["kind"] == "cnc")
            .unwrap()["object"]
            .as_str()
            .unwrap()
            .to_string();
        let edits = stage.history.undo.len();

        for q in [0.2, 0.4, 0.6] {
            let jog = json!({"op": "jog", "robot": robot.to_string(), "joint": joint.to_string(), "position": q});
            assert_eq!(ask(&mut stage, &doc, jog, true)["ok"], true);
        }
        let door = json!({"op": "door_to", "object": machine, "open": 0.5});
        assert_eq!(ask(&mut stage, &doc, door, true)["ok"], true);
        assert_eq!(stage.history.undo.len(), edits + 2, "a drag, a door");
        assert_eq!(stage.history_json()["undo"], "문 열림");

        let undo = json!({"op": "undo"});
        assert_eq!(ask(&mut stage, &doc, undo.clone(), true)["edit"], "문 열림");
        assert_eq!(stage.cell.doors_json(), json!({}));
        assert_eq!(ask(&mut stage, &doc, undo, true)["edit"], "로봇 자세");
        assert_eq!(stage.posing.held_json(), json!({}), "as placed");
        let redo = json!({"op": "redo"});
        assert_eq!(
            ask(&mut stage, &doc, redo.clone(), true)["edit"],
            "로봇 자세"
        );
        let held = stage.posing.held_json();
        assert_eq!(held[robot.to_string()][joint.to_string()], 0.6);
        assert_eq!(ask(&mut stage, &doc, redo, true)["edit"], "문 열림");
        assert_eq!(stage.cell.doors_json()[&machine][0], 0.5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Equipment placed, moved (twice, close together: one edit) and
    /// removed; each undone in turn and done again; a new edit leaves
    /// nothing to redo; never from another computer.
    /// The clock counts only the time something ran, paused not: a run
    /// paused, or a page left alone, loses nothing and gains nothing.
    #[test]
    fn a_paused_run_or_one_left_alone_goes_on_where_it_stood() {
        let dir = std::env::temp_dir().join(format!("kynex-pause-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("line.json");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/demos/samples/01-line-on-plan.json"
            ),
            &file,
        )
        .unwrap();
        let doc = Document::new();
        let mut stage = Stage::open(Some(file)).unwrap();
        stage.replaced(&doc);
        let wait = || std::thread::sleep(Duration::from_millis(60));
        let look = |stage: &mut Stage| {
            ask(stage, &doc, json!({"op": "speed", "speed": 100}), true);
            stage.clock.time
        };
        // Nothing running: the time left alone is not counted.
        look(&mut stage);
        wait();
        assert_eq!(look(&mut stage), 0.0);
        // The flow set going: its first look starts from 0, not from the
        // time left alone.
        wait();
        let started = ask(
            &mut stage,
            &doc,
            json!({"op": "flow", "action": "start"}),
            true,
        );
        assert_eq!(started["ok"], true, "{started}");
        assert!(stage.clock.time < 1.0, "{}", stage.clock.time);
        wait();
        let ran = look(&mut stage);
        assert!(ran > 1.0, "{ran}");
        // Paused: it stands, the flow still on, and says so.
        ask(&mut stage, &doc, json!({"op": "pause"}), true);
        let held = stage.clock.time;
        wait();
        assert_eq!(look(&mut stage), held);
        assert!(stage.cell.flow_running());
        assert_eq!(stage.clock.to_json()["paused"], true);
        // Going on from where it stood.
        ask(&mut stage, &doc, json!({"op": "resume"}), true);
        wait();
        let on = look(&mut stage);
        assert!(on > held && on < held + 30.0, "{held} → {on}");
        // The flow stopped: once nothing moves, the clock stands, so its
        // cycles and parts under way are found as they were when it starts
        // again — not all finished at once.
        ask(
            &mut stage,
            &doc,
            json!({"op": "flow", "action": "stop"}),
            true,
        );
        assert!(!stage.cell.is_running());
        let stopped = look(&mut stage);
        wait();
        assert_eq!(look(&mut stage), stopped);
        // Paused, then set going by starting the flow again: not paused.
        ask(&mut stage, &doc, json!({"op": "pause"}), true);
        ask(
            &mut stage,
            &doc,
            json!({"op": "flow", "action": "start"}),
            true,
        );
        assert!(!stage.clock.paused);
        // Global stop while paused: stops the flow and clears paused so
        // the user can edit again without clearing parts.
        ask(&mut stage, &doc, json!({"op": "pause"}), true);
        ask(&mut stage, &doc, json!({"op": "stop"}), true);
        assert!(!stage.clock.paused);
        assert!(!stage.cell.flow_running());
        // Restart, pause, then back to the start: not paused either.
        ask(
            &mut stage,
            &doc,
            json!({"op": "flow", "action": "start"}),
            true,
        );
        ask(&mut stage, &doc, json!({"op": "pause"}), true);
        ask(&mut stage, &doc, json!({"op": "reset_run"}), true);
        assert!(!stage.clock.paused);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A study asked for from the page: said to be going, then what it found,
    /// for the page to show; one at a time, and stopped when asked.
    #[test]
    fn a_study_runs_away_from_the_loop_and_tells_what_it_found() {
        let dir = std::env::temp_dir().join(format!("kynex-study-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("line.json");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/demos/samples/01-line-on-plan.json"
            ),
            &file,
        )
        .unwrap();
        let doc = Document::new();
        let mut stage = Stage::open(Some(file)).unwrap();
        stage.replaced(&doc);
        let told =
            |stage: &Stage| -> Value { serde_json::from_str(&stage.scenarios_json()).unwrap() };
        let wait = |stage: &mut Stage| {
            for _ in 0..600 {
                std::thread::sleep(Duration::from_millis(20));
                ask(stage, &doc, json!({"op": "speed", "speed": 1}), true);
                let v = told(stage);
                if v["studying"].is_null() {
                    return v;
                }
            }
            panic!("the study never ended");
        };
        let study = json!({"op": "scenario", "action": "study", "study": "sensitivity", "seconds": 600, "reps": 2});
        assert_eq!(ask(&mut stage, &doc, study.clone(), true)["ok"], true);
        assert_eq!(told(&stage)["studying"], "sensitivity");
        assert_eq!(told(&stage)["sweeping"], false);
        let second = ask(&mut stage, &doc, study, true);
        assert_eq!(second["ok"], false, "one at a time");
        let v = wait(&mut stage);
        assert_eq!(v["studied"]["study"], "sensitivity");
        let rows = v["studied"]["results"]["rows"].as_array().unwrap();
        assert!(!rows.is_empty(), "{v}");
        // Stopped: said so, nothing found.
        let long = json!({"op": "scenario", "action": "study", "study": "warmup", "seconds": 86400, "reps": 50});
        assert_eq!(ask(&mut stage, &doc, long, true)["ok"], true);
        let stop = json!({"op": "scenario", "action": "stop"});
        assert_eq!(ask(&mut stage, &doc, stop, true)["ok"], true);
        let v = wait(&mut stage);
        assert!(
            v["studied"]["error"].as_str().unwrap().contains("멈췄"),
            "{v}"
        );
        // The scenarios saved, compared the same way: stopped, the last
        // comparison stays.
        let save = json!({"op": "scenario", "action": "save", "name": "하나"});
        assert_eq!(ask(&mut stage, &doc, save, true)["ok"], true);
        let run = |seconds: u32| json!({"op": "scenario", "action": "run", "seconds": seconds, "reps": 2});
        assert_eq!(ask(&mut stage, &doc, run(600), true)["ok"], true);
        assert_eq!(told(&stage)["comparing"], true);
        assert_eq!(told(&stage)["studying"], Value::Null);
        let done = |stage: &mut Stage| {
            for _ in 0..600 {
                std::thread::sleep(Duration::from_millis(20));
                ask(stage, &doc, json!({"op": "speed", "speed": 1}), true);
                if told(stage)["comparing"] == false {
                    return told(stage)["compared"].clone();
                }
            }
            panic!("the comparison never ended");
        };
        let compared = done(&mut stage);
        let last = compared.as_array().unwrap().last().unwrap();
        assert_eq!(last["name"], "하나");
        assert_eq!(last["reps"], 2);
        let long = json!({"op": "scenario", "action": "run", "seconds": 86400, "reps": 50});
        assert_eq!(ask(&mut stage, &doc, long, true)["ok"], true);
        let stop = json!({"op": "scenario", "action": "stop"});
        assert_eq!(ask(&mut stage, &doc, stop, true)["ok"], true);
        assert_eq!(done(&mut stage), compared);
        // What it cannot do: refused at once.
        for bad in [
            json!({"op": "scenario", "action": "study", "study": "nonsense"}),
            json!({"op": "scenario", "action": "study", "study": "optimise", "vary": []}),
        ] {
            assert_eq!(ask(&mut stage, &doc, bad, true)["ok"], false);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edits_are_undone_and_redone() {
        let dir = std::env::temp_dir().join(format!("kynex-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let doc = Document::new();
        let mut stage = Stage::open(Some(dir.join("undo.json"))).unwrap();
        stage.replaced(&doc);
        let place = json!({"op": "place", "template": "cnc_lathe", "at": [0, 0, 0]});
        let item = ask(&mut stage, &doc, place, true)["item"].clone();
        let at = |stage: &Stage| {
            stage
                .library
                .to_saved()
                .iter()
                .find_map(|v| v["at"].as_array().cloned())
        };
        for x in [1.0, 2.0] {
            let moved = json!({"op": "move", "item": item, "at": [x, 0, 0]});
            assert_eq!(ask(&mut stage, &doc, moved, true)["ok"], true);
        }
        assert_eq!(
            ask(
                &mut stage,
                &doc,
                json!({"op": "remove", "item": item}),
                true
            )["ok"],
            true
        );
        assert_eq!(stage.history.undo.len(), 3, "placed, moved, removed");
        assert_eq!(stage.history_json()["undo"], "장비 삭제");

        let undo = json!({"op": "undo"});
        assert_eq!(ask(&mut stage, &doc, undo.clone(), false)["ok"], false);
        assert_eq!(
            ask(&mut stage, &doc, undo.clone(), true)["edit"],
            "장비 삭제"
        );
        assert_eq!(at(&stage).unwrap()[0], 2.0);
        assert_eq!(
            ask(&mut stage, &doc, undo.clone(), true)["edit"],
            "장비 이동"
        );
        assert_eq!(at(&stage).unwrap()[0], 0.0);
        assert_eq!(
            ask(&mut stage, &doc, undo.clone(), true)["edit"],
            "장비 놓기"
        );
        assert!(stage.library.items().is_empty());
        assert_eq!(ask(&mut stage, &doc, undo, true)["ok"], false);

        let redo = json!({"op": "redo"});
        assert_eq!(
            ask(&mut stage, &doc, redo.clone(), true)["edit"],
            "장비 놓기"
        );
        assert_eq!(
            ask(&mut stage, &doc, redo.clone(), true)["edit"],
            "장비 이동"
        );
        assert_eq!(at(&stage).unwrap()[0], 2.0);
        let again = json!({"op": "move", "item": item, "at": [3, 0, 0]});
        assert_eq!(ask(&mut stage, &doc, again, true)["ok"], true);
        assert_eq!(
            ask(&mut stage, &doc, redo, true)["ok"],
            false,
            "a new edit: nothing to redo"
        );
        // Two placed at once are two edits, not one.
        let edits = stage.history.undo.len();
        for x in [5, 6] {
            let place = json!({"op": "place", "template": "fence", "at": [x, 0, 0]});
            assert_eq!(ask(&mut stage, &doc, place, true)["ok"], true);
        }
        assert_eq!(stage.history.undo.len(), edits + 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Names a file may have in the projects folder, and those it may not.
    #[test]
    fn a_project_s_name_is_a_file_s_in_the_folder() {
        assert_eq!(project_name("  셀 A-1 (시험)  ").unwrap(), "셀 A-1 (시험)");
        for bad in [
            "",
            "   ",
            "../x",
            "a/b",
            r"a",
            "c:x",
            "a*",
            ".hidden",
            "end.",
            "CON",
            "com1",
            "LPT9.json",
            &"가".repeat(61),
        ] {
            assert!(project_name(bad).is_err(), "{bad:?}");
        }
        assert!(project_name("console").is_ok());
    }

    /// A project made (the one before saved), equipment placed in it, saved
    /// under another name,
    /// another made empty, and the first opened again with its equipment;
    /// never from another computer.
    #[test]
    fn projects_are_made_saved_as_and_opened_by_name() {
        let dir = std::env::temp_dir().join(format!("kynex-projects-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let doc = Document::new();
        let mut stage = Stage::open(Some(dir.join("start.json"))).unwrap();
        stage.projects = dir.clone();
        stage.replaced(&doc);

        let project =
            |action: &str, name: &str| json!({"op": "project", "action": action, "name": name});
        let remote = ask(&mut stage, &doc, project("list", ""), false);
        assert_eq!(remote["ok"], false, "{remote}");

        assert_eq!(
            ask(&mut stage, &doc, project("new", "셀 A"), true)["ok"],
            true
        );
        assert!(stage.take_reset());
        assert!(dir.join("셀 A.json").is_file());
        let placed = ask(
            &mut stage,
            &doc,
            json!({"op": "place", "template": "cnc_lathe", "at": [0, 0, 0]}),
            true,
        );
        assert_eq!(placed["ok"], true, "{placed}");
        assert_eq!(
            ask(&mut stage, &doc, project("save_as", "셀 B"), true)["ok"],
            true
        );
        assert!(!stage.take_reset(), "saved as: the same project goes on");
        let again = ask(&mut stage, &doc, project("new", "셀 B"), true);
        assert_eq!(again["ok"], false, "{again}");

        assert_eq!(
            ask(&mut stage, &doc, project("new", "빈 셀"), true)["ok"],
            true
        );
        assert!(stage.library.items().is_empty());
        let missing = ask(&mut stage, &doc, project("open", "없는 셀"), true);
        assert_eq!(missing["ok"], false, "{missing}");
        let outside = ask(&mut stage, &doc, project("open", "../start"), true);
        assert_eq!(outside["ok"], false, "{outside}");

        assert_eq!(
            ask(&mut stage, &doc, project("open", "셀 B"), true)["ok"],
            true
        );
        assert_eq!(stage.library.items().len(), 1);
        let list = ask(&mut stage, &doc, project("list", ""), true);
        let names: Vec<(&str, bool)> = list["projects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["name"].as_str().unwrap(), p["current"] == true))
            .collect();
        // The one started with saved as it was left, too.
        assert_eq!(names.len(), 4, "{list}");
        assert!(names.contains(&("start", false)));
        assert!(names.contains(&("셀 B", true)));
        assert!(names.contains(&("셀 A", false)) && names.contains(&("빈 셀", false)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Another project opened without saving this one: this one goes back
    /// to as it was last saved, what changed since left out; opened saving
    /// it, what changed is kept.
    #[test]
    fn another_project_opened_with_or_without_saving_this_one() {
        let dir = std::env::temp_dir().join(format!("kynex-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let doc = Document::new();
        let mut stage = Stage::open(Some(dir.join("가.json"))).unwrap();
        stage.projects = dir.clone();
        stage.replaced(&doc);
        let project = |action: &str, name: &str, keep: bool| json!({"op": "project", "action": action, "name": name, "keep": keep});
        let place = json!({"op": "place", "template": "flow_station", "at": [0, 0, 0]});
        let items = |file: &str| -> usize {
            let v: Value =
                serde_json::from_str(&std::fs::read_to_string(dir.join(file)).unwrap()).unwrap();
            v["library"].as_array().map_or(0, Vec::len)
        };
        // One item, saved; another after it, not.
        ask(&mut stage, &doc, place.clone(), true);
        assert_eq!(
            ask(&mut stage, &doc, project("save", "", true), true)["ok"],
            true
        );
        ask(&mut stage, &doc, place.clone(), true);
        stage.save(&doc).unwrap();
        assert_eq!(items("가.json"), 2);
        let opened = ask(&mut stage, &doc, project("new", "나", false), true);
        assert_eq!(opened["ok"], true, "{opened}");
        assert_eq!(items("가.json"), 1, "the second item left out");
        // Back, an item more, and away again saving it.
        ask(&mut stage, &doc, project("open", "가", true), true);
        ask(&mut stage, &doc, place, true);
        ask(&mut stage, &doc, project("open", "나", true), true);
        assert_eq!(items("가.json"), 2, "kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The demos that come with KYNEX listed beside the projects, and one
    /// opened as a copy in the projects folder — again, as another copy,
    /// the first left as it is.
    #[test]
    fn a_demo_opens_as_a_copy_in_the_projects_folder() {
        let dir = std::env::temp_dir().join(format!("kynex-demo-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let doc = Document::new();
        let mut stage = Stage::open(Some(dir.join("start.json"))).unwrap();
        stage.projects = dir.clone();
        stage.replaced(&doc);
        let project =
            |action: &str, name: &str| json!({"op": "project", "action": action, "name": name});
        let list = ask(&mut stage, &doc, project("list", ""), true);
        let demos: Vec<&str> = list["demos"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["name"].as_str().unwrap())
            .collect();
        assert_eq!(demos.len(), crate::demos::DEMOS.len(), "{list}");
        assert!(demos.contains(&"반도체 공장"));

        let opened = ask(&mut stage, &doc, project("demo", "LCD 공장"), true);
        assert_eq!(opened["ok"], true, "{opened}");
        assert_eq!(opened["name"], "LCD 공장");
        assert!(stage.take_reset());
        assert!(!stage.library.items().is_empty(), "its equipment");
        assert_eq!(stage.file, dir.join("LCD 공장.json"));
        // Opened again untouched: the same copy, not another.
        let again = ask(&mut stage, &doc, project("demo", "LCD 공장"), true);
        assert_eq!(again["name"], "LCD 공장", "{again}");
        assert!(dir.join("LCD 공장.json").is_file());
        assert!(!dir.join("LCD 공장 2.json").exists());
        let missing = ask(&mut stage, &doc, project("demo", "없는 예제"), true);
        assert_eq!(missing["ok"], false, "{missing}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The AI chat's settings take a provider's key and model, trimmed; an
    /// empty key forgets it; anything else asked is left out.
    #[test]
    fn ai_settings_keep_only_keys_and_models() {
        let mut kept =
            json!({"openai": {"key": "old", "model": "gpt-5", "url": "http://localhost:11434/v1"}});
        let set = json!({
            "provider": "exaone",
            "claude": {"key": "  sk-1  ", "model": "claude-opus-5-5", "url": " https://llm.corp.local ", "other": "x"},
            "openai": {"key": "", "url": ""},
            "exaone": {"key": "  ex-key  ", "model": " k-exaone_v2.5 ", "url": " https://api.exaone.ai/v1 "},
            "elsewhere": {"key": "y"},
            "gemini": {"key": 5},
        });
        merge_settings(&mut kept, set.as_object().unwrap());
        assert_eq!(
            kept,
            json!({
                "provider": "exaone",
                "claude": {"key": "sk-1", "model": "claude-opus-5-5", "url": "https://llm.corp.local"},
                "openai": {"model": "gpt-5"},
                "exaone": {"key": "ex-key", "model": "k-exaone_v2.5", "url": "https://api.exaone.ai/v1"},
                "gemini": {},
            })
        );
        let wrong = json!({"provider": "nobody"});
        merge_settings(&mut kept, wrong.as_object().unwrap());
        assert_eq!(kept["provider"], "exaone");
    }

    /// Another device the viewer is shared with neither reads the user's
    /// AI keys nor sets them.
    #[test]
    fn ai_keys_stay_on_this_computer() {
        let dir = std::env::temp_dir().join(format!("kynex-ai-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let doc = Document::new();
        let mut stage = Stage::open(Some(dir.join("ai.json"))).unwrap();
        for body in [
            json!({"op": "ai_settings"}),
            json!({"op": "ai_settings", "set": {"claude": {"key": "sk-x"}}}),
        ] {
            let answer = ask(&mut stage, &doc, body, false);
            assert_eq!(answer["ok"], false, "{answer}");
            assert!(answer.get("settings").is_none(), "{answer}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_check_waits_three_times_as_long_as_the_last_took() {
        let mut checks = Checks::default();
        assert!(!checks.due(), "nothing owed");
        checks.owe();
        assert!(checks.due(), "the first at once");
        checks.done(Duration::from_millis(40));
        checks.owe();
        assert!(!checks.due(), "not 120 ms after one of 40 ms");
        // A quick one is due again at once.
        checks.done(Duration::ZERO);
        checks.owe();
        assert!(checks.due());
    }
}

mod convenience;
