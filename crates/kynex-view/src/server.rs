//! The viewer's HTTP server: the page and its scripts, and `/events`, a
//! Server-Sent Events stream of the scene.
//!
//! SSE rather than WebSocket because the viewer only listens: it is plain
//! HTTP that any browser reconnects by itself, and it needs nothing past the
//! standard library to serve. One thread per open browser tab; a studio or a
//! cell has a handful.

use std::collections::{BTreeMap, HashMap};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use kreate_scene::{Changes, Document};
use serde_json::json;

use crate::assets;
use crate::scene::ViewState;

/// How often an idle stream says something, so a closed tab is noticed and
/// a proxy does not time the stream out.
const KEEPALIVE: Duration = Duration::from_secs(15);

/// The most bytes a request line and its headers may take.
const HEAD_LIMIT: u64 = 16 * 1024;

/// The most connections served at once: open viewer tabs, each holding its
/// stream, and the page loads beside them.
const MAX_CONNECTIONS: usize = 64;

/// The most connections non-loopback LAN devices may hold together, leaving
/// headroom for this machine's operator UI and local CLI/MCP calls.
const MAX_LAN_CONNECTIONS: usize = 48;

/// The most of those one machine may hold: a few tabs and their page loads.
const MAX_PER_PEER: usize = 16;

/// Bounded per-viewer SSE backlog; a tab stalled past this disconnects and
/// resyncs cleanly via `EventSource` reconnect + `/scene.bin`.
const VIEWER_QUEUE_LIMIT: usize = 256;

/// How long a request, headers and body, may take to arrive.
const REQUEST_DEADLINE: Duration = Duration::from_secs(10);

/// How long a write may wait on a peer that is not reading.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a robot request may wait for its answer (matching `kynex mcp` and
/// accommodating heavy synchronous ops like `wizard`, `auto_teach`, `demo`).
const ROBOT_DEADLINE: Duration = Duration::from_secs(30);

/// The most bytes a robot request may carry.
const ROBOT_LIMIT: usize = 64 * 1024;

/// The most bytes a local AI proxy request may carry (conversation history
/// plus tool results).
const AI_PROXY_LIMIT: usize = 4 << 20;

/// Maximum upstream AI response size accepted by `/api/v1/ai/proxy`.
const AI_PROXY_RESPONSE_LIMIT: usize = 16 << 20;

/// The most bytes a model imported may have.
pub const IMPORT_LIMIT: usize = 256 << 20;

/// Floor drawing size cap (`8 MB`), enforced before buffering upload bytes.
const FLOOR_IMPORT_LIMIT: usize = 8 << 20;

/// Maximum concurrent `/import` uploads buffered in memory at once.
const MAX_CONCURRENT_IMPORTS: usize = 2;

static ACTIVE_IMPORTS: AtomicUsize = AtomicUsize::new(0);

struct ImportPermit;

impl ImportPermit {
    fn try_acquire() -> Option<Self> {
        let mut n = ACTIVE_IMPORTS.load(Ordering::Acquire);
        loop {
            if n >= MAX_CONCURRENT_IMPORTS {
                return None;
            }
            match ACTIVE_IMPORTS.compare_exchange_weak(
                n,
                n + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Self),
                Err(cur) => n = cur,
            }
        }
    }
}

impl Drop for ImportPermit {
    fn drop(&mut self) {
        ACTIVE_IMPORTS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// How long a model's import may take to answer: a large STEP file is read
/// for a while.
const IMPORT_DEADLINE: Duration = Duration::from_secs(180);

/// How long a model's bytes may take to arrive.
const UPLOAD_DEADLINE: Duration = Duration::from_secs(120);

/// Something the page asked of the robots — a joint moved, a tool sent
/// somewhere: the JSON it posted, and where the answer goes. The answer is
/// JSON too, and goes back to the page as it is.
pub struct RobotRequest {
    pub body: String,
    pub reply: Sender<String>,
    /// Whether it came from this computer, not another on the network (a
    /// viewer shared with `--lan`): what reaches beyond the viewer, as a
    /// link to a PLC does, is only for this computer's page to change.
    pub local: bool,
    /// A file the page sent with it (`POST /import`): a model to import.
    pub file: Option<Vec<u8>>,
}

/// Where the scene the viewer shows comes from, and how that is going.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// In a Kreate session.
    Live { address: String, peers: Vec<String> },
    /// The session is there but holds no scene yet.
    Waiting { address: String },
    /// Not connected; trying again.
    Offline { address: String, reason: String },
    /// A saved file, not a session.
    File { path: String },
    /// KYNEX on its own: no Kreate, the cell laid out from its library.
    Alone,
}

impl Status {
    fn to_json(&self) -> String {
        match self {
            Status::Live { address, peers } => {
                json!({"state": "live", "address": address, "peers": peers})
            }
            Status::Waiting { address } => json!({"state": "waiting", "address": address}),
            Status::Offline { address, reason } => {
                json!({"state": "offline", "address": address, "reason": reason})
            }
            Status::File { path } => json!({"state": "file", "address": path}),
            Status::Alone => json!({"state": "alone"}),
        }
        .to_string()
    }
}

/// A running viewer server. A clone is the same server: another thread
/// can tell the viewers what it knows.
#[derive(Clone)]
pub struct Server {
    addr: SocketAddr,
    hub: Arc<Mutex<Hub>>,
    /// When it started: each update says how long after it was made, so
    /// that a page can play moves back as evenly as they were made.
    started: std::time::Instant,
}

struct Hub {
    view: ViewState,
    has_scene: bool,
    status: String,
    /// Each viewer's bounded stream, and whether it is this computer's.
    viewers: Vec<(SyncSender<Arc<str>>, bool)>,
    /// Optional loopback access token (used on Android where `127.0.0.1` is
    /// shared across installed apps).
    local_key: Option<String>,
    /// What another computer on the network must show to be let in (the
    /// access code of a viewer shared for tablets): none, none is.
    lan_key: Option<String>,
    /// Where a benchmark page's report goes, when one was asked for.
    bench: Option<Sender<String>>,
    /// Where the page's robot requests go, when something takes them.
    robot: Option<Sender<RobotRequest>>,
    /// What KYNEX keeps beside the scene — the robots posed here, their
    /// programs — as the last event of each name said: a tab that opens
    /// later is told too.
    states: BTreeMap<String, Told>,
    /// This KYNEX, as against another started since on the same port: a
    /// page that reconnects to another starts its scene over.
    instance: String,
    /// The scene as `/scene.bin` serves it, made when first asked for after
    /// a change and shared by every viewer that asks before the next.
    bin: Option<Arc<Vec<u8>>>,
}

/// A state as this computer's viewers are told it, and as another
/// device's are, if at all: what is this computer's alone — its paths, the
/// viewer's access code, its updates — is not told to the others.
#[derive(Clone, PartialEq)]
struct Told {
    local: String,
    remote: Option<String>,
}

impl Hub {
    fn broadcast(&mut self, event: &str, data: &str) {
        let message: Arc<str> = frame(event, data).into();
        self.viewers
            .retain(|(v, _)| v.try_send(message.clone()).is_ok());
    }

    /// `told` to each viewer, as it is for that viewer.
    fn broadcast_told(&mut self, event: &str, told: &Told) {
        let local: Arc<str> = frame(event, &told.local).into();
        let remote: Option<Arc<str>> = told.remote.as_deref().map(|r| frame(event, r).into());
        self.viewers.retain(|(v, here)| match (here, &remote) {
            (true, _) => v.try_send(local.clone()).is_ok(),
            (false, Some(r)) => v.try_send(r.clone()).is_ok(),
            (false, None) => true,
        });
    }
}

/// What tells a viewer there is a scene to fetch: its version, so a viewer
/// that is already fetching a later one can let this one go.
fn scene_notice(view: &ViewState) -> String {
    format!("{{\"v\":{}}}", view.version())
}

fn frame(event: &str, data: &str) -> String {
    format!("event: {event}\ndata: {data}\n\n")
}

impl Server {
    /// Starts serving on `bind`, e.g. `127.0.0.1:8090` (port 0 picks one).
    pub fn start(bind: &str) -> io::Result<Self> {
        let listener = TcpListener::bind(bind)?;
        let addr = listener.local_addr()?;
        let local_key = if cfg!(test) {
            None
        } else {
            std::env::var("KYNEX_LOCAL_TOKEN")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let hub = Arc::new(Mutex::new(Hub {
            view: ViewState::new(),
            has_scene: false,
            status: Status::Waiting {
                address: String::new(),
            }
            .to_json(),
            viewers: Vec::new(),
            local_key,
            lan_key: None,
            bench: None,
            robot: None,
            states: BTreeMap::new(),
            instance: format!(
                "{:x}{:x}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos())
            ),
            bin: None,
        }));
        accept(listener, hub.clone())?;
        Ok(Self {
            addr,
            hub,
            started: std::time::Instant::now(),
        })
    }

    /// Serves the same viewer on `bind` as well, e.g. `0.0.0.0:8190`: for
    /// the other computers, tablets and phones on the network, once
    /// [`Server::set_lan_key`] lets them in. Where it listens.
    pub fn share(&self, bind: &str) -> io::Result<SocketAddr> {
        let listener = TcpListener::bind(bind)?;
        let addr = listener.local_addr()?;
        accept(listener, self.hub.clone())?;
        Ok(addr)
    }

    /// What another computer must show to be let in: the access code in
    /// the address it opened (`?key=…`), then kept by its browser. `None`
    /// turns every other computer away. Another code, or none, lets go of
    /// every other computer watching: they come back only with the new one.
    pub fn set_lan_key(&self, key: Option<String>) {
        let key = key.filter(|k| !k.is_empty());
        let mut hub = self.hub.lock().expect("viewer hub");
        if hub.lan_key != key {
            hub.viewers.retain(|(_, local)| *local);
        }
        hub.lan_key = key;
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// How many browser tabs are watching.
    pub fn viewers(&self) -> usize {
        self.hub.lock().map(|h| h.viewers.len()).unwrap_or(0)
    }

    /// A whole new scene: every viewer starts again from it.
    pub fn reset(&self, doc: &Document) {
        let mut hub = self.hub.lock().expect("viewer hub");
        hub.view.reset(doc);
        hub.has_scene = true;
        hub.bin = None;
        let notice = scene_notice(&hub.view);
        hub.broadcast("scene", &notice);
    }

    /// An edit to the scene the viewers have. See [`ViewState::update`].
    pub fn update(&self, doc: &Document, changes: Option<&Changes>) {
        let mut hub = self.hub.lock().expect("viewer hub");
        if !hub.has_scene {
            drop(hub);
            return self.reset(doc);
        }
        if let Some(update) = hub.view.update(doc, changes) {
            hub.bin = None;
            // Milliseconds since this KYNEX started, before the rest.
            let t = self.started.elapsed().as_secs_f64() * 1000.0;
            let update = match update.strip_prefix('{') {
                Some(rest) => format!("{{\"t\":{t:.1},{rest}"),
                None => update,
            };
            hub.broadcast("update", &update);
        }
    }

    /// Takes reports from the viewer's benchmark mode (`/?bench`): each
    /// arrives as the JSON the page posted to `/bench`. Until this is called
    /// the server takes no posts at all.
    pub fn bench_reports(&self) -> Receiver<String> {
        let (tx, rx) = mpsc::channel();
        self.hub.lock().expect("viewer hub").bench = Some(tx);
        rx
    }

    /// Takes the page's robot requests (`POST /robot`). Until this is
    /// called the server turns them away.
    pub fn robot_requests(&self) -> Receiver<RobotRequest> {
        let (tx, rx) = mpsc::channel();
        self.hub.lock().expect("viewer hub").robot = Some(tx);
        rx
    }

    /// Tells every viewer, now and later, something KYNEX keeps beside the
    /// scene: the JSON goes out as the `event` event when it differs from
    /// the last of that name. `pose` and `programs` are what the page reads.
    pub fn state(&self, event: &str, json: &str) {
        self.state_for(event, json, Some(json));
    }

    /// [`Server::state`], told to this computer's viewers as `local` and to
    /// another device's as `remote` — or not at all.
    pub fn state_for(&self, event: &str, local: &str, remote: Option<&str>) {
        let mut hub = self.hub.lock().expect("viewer hub");
        let same = hub
            .states
            .get(event)
            .is_some_and(|t| t.local == local && t.remote.as_deref() == remote);
        if !same {
            let told = Told {
                local: local.to_string(),
                remote: remote.map(str::to_string),
            };
            hub.broadcast_told(event, &told);
            hub.states.insert(event.to_string(), told);
        }
    }

    pub fn status(&self, status: &Status) {
        let mut hub = self.hub.lock().expect("viewer hub");
        let json = status.to_json();
        if hub.status != json {
            hub.status = json.clone();
            hub.broadcast("status", &json);
        }
    }
}

/// Takes `listener`'s connections on a thread of its own, each served on
/// one of its own.
fn accept(listener: TcpListener, hub: Arc<Mutex<Hub>>) -> io::Result<()> {
    thread::Builder::new()
        .name("kynex-view".into())
        .spawn(move || {
            let gate = Arc::new(Mutex::new(Gate::default()));
            for stream in listener.incoming().flatten() {
                // A thread per connection, so a bounded number of them,
                // and a share of those per peer: past either, a connection
                // is closed at the door.
                let Ok(peer) = stream.peer_addr().map(|a| a.ip()) else {
                    continue;
                };
                if !Gate::enter(&gate, peer) {
                    drop(stream);
                    continue;
                }
                let hub = hub.clone();
                let done = gate.clone();
                let spawned = thread::Builder::new()
                    .name("kynex-view-client".into())
                    .spawn(move || {
                        let _ = serve(stream, &hub);
                        Gate::leave(&done, peer);
                    });
                if spawned.is_err() {
                    Gate::leave(&gate, peer);
                }
            }
        })?;
    Ok(())
}

/// A reader that gives up at a point in time rather than after a quiet
/// spell: each read waits only for what is left until `until`.
struct Deadline {
    stream: TcpStream,
    until: Instant,
}

impl Read for Deadline {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "request too slow"));
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buf)
    }
}

/// Who holds how many connections, so that one peer cannot hold them all.
#[derive(Default)]
struct Gate {
    total: usize,
    lan: usize,
    by_peer: HashMap<IpAddr, usize>,
}

impl Gate {
    fn enter(gate: &Mutex<Gate>, peer: IpAddr) -> bool {
        let mut g = gate.lock().expect("connection gate");
        let mine = g.by_peer.get(&peer).copied().unwrap_or(0);
        // This machine's own tabs all come from the loopback address: a
        // person with a few viewers open, each loading its page over several
        // connections, is not a peer hogging the server. LAN peers share a
        // lower ceiling so they can never lock out loopback.
        let shared = !peer.is_loopback();
        if g.total >= MAX_CONNECTIONS
            || (shared && (g.lan >= MAX_LAN_CONNECTIONS || mine >= MAX_PER_PEER))
        {
            return false;
        }
        g.total += 1;
        if shared {
            g.lan += 1;
        }
        *g.by_peer.entry(peer).or_default() += 1;
        true
    }

    fn leave(gate: &Mutex<Gate>, peer: IpAddr) {
        let mut g = gate.lock().expect("connection gate");
        g.total = g.total.saturating_sub(1);
        if !peer.is_loopback() {
            g.lan = g.lan.saturating_sub(1);
        }
        if let Some(n) = g.by_peer.get_mut(&peer) {
            *n -= 1;
            if *n == 0 {
                g.by_peer.remove(&peer);
            }
        }
    }
}

/// One connection: a file, or the stream.
/// `%XX` and `+` in a query's value made the text they stand for.
fn percent_decode(v: &str) -> String {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'%', Some(x)) => {
                out.push(x);
                i += 3;
                continue;
            }
            (b'+', _) => out.push(b' '),
            (c, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn cookie_header(set_cookie: Option<&str>) -> String {
    match set_cookie {
        Some(key) => format!(
            "Set-Cookie: {COOKIE}={key}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Strict\r\n"
        ),
        None => String::new(),
    }
}

fn serve(stream: TcpStream, hub: &Mutex<Hub>) -> io::Result<()> {
    let local = stream.peer_addr().is_ok_and(|a| a.ip().is_loopback());
    // A peer that stops reading is let go after this long, and its thread
    // and connection slot with it.
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    // The whole request, headers and body, within one deadline: a byte
    // every few seconds does not keep a connection alive.
    let mut reader = BufReader::new(Deadline {
        stream: stream.try_clone()?,
        until: Instant::now() + REQUEST_DEADLINE,
    });
    // The request line and headers together, at most HEAD_LIMIT bytes: a
    // line with no end cannot make this read forever or hold memory.
    let mut request = String::new();
    let mut length = 0usize;
    let mut host = None;
    let mut cookie = String::new();
    let mut json_body = false;
    let mut octet_body = false;
    let mut head_done = false;
    {
        let mut head = (&mut reader).take(HEAD_LIMIT);
        let first_n = head.read_line(&mut request)?;
        if first_n > 0 && request.ends_with('\n') {
            let mut line = String::new();
            loop {
                line.clear();
                let n = head.read_line(&mut line)?;
                if n == 0 {
                    break;
                }
                if line == "\r\n" || line == "\n" {
                    head_done = true;
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    let name = name.trim();
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap_or(0);
                    } else if name.eq_ignore_ascii_case("host") {
                        host = Some(value.trim().to_string());
                    } else if name.eq_ignore_ascii_case("cookie") {
                        cookie = value.trim().to_string();
                    } else if name.eq_ignore_ascii_case("content-type") {
                        let kind = value.trim().to_ascii_lowercase();
                        json_body = kind.starts_with("application/json");
                        octet_body = kind == "application/octet-stream";
                    }
                }
            }
        }
    }
    let mut out = stream;
    if !head_done {
        return respond(
            &mut out,
            "431 Request Header Fields Too Large",
            "text/plain",
            b"header too large",
        );
    }
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    if !host_allowed(host.as_deref()) {
        return respond(&mut out, "403 Forbidden", "text/plain", b"unknown host");
    }
    // Another computer: only with the access code, while the viewer is
    // shared. The code it came with is kept by its browser, for the
    // scripts, the stream and the requests that follow.
    let given = query_value(query, "key");
    // The code another computer was let in with: its stream is taken only
    // while that is still the code.
    let (set_cookie, admitted_with) = {
        let hub = hub.lock().expect("viewer hub");
        let admitted_with = hub.lan_key.clone();
        let set_cookie = match admit(
            local,
            hub.local_key.as_deref(),
            hub.lan_key.as_deref(),
            &cookie,
            given.as_deref(),
        ) {
            Admit::No => {
                drop(hub);
                return respond(
                    &mut out,
                    "403 Forbidden",
                    "text/html; charset=utf-8",
                    REFUSED_PAGE.as_bytes(),
                );
            }
            Admit::Yes => None,
            Admit::Remember(key) => Some(key),
        };
        (set_cookie, admitted_with)
    };
    if method == "POST" && path == "/bench" {
        let Some(bench) = hub.lock().expect("viewer hub").bench.clone() else {
            return respond(&mut out, "404 Not Found", "text/plain", b"not benchmarking");
        };
        if length > 1 << 20 {
            return respond(
                &mut out,
                "413 Payload Too Large",
                "text/plain",
                b"too large",
            );
        }
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body)?;
        let _ = bench.send(String::from_utf8_lossy(&body).into_owned());
        return respond(&mut out, "204 No Content", "text/plain", b"");
    }
    if method == "POST" && (path == "/robot" || path == "/api/v1/op") {
        // Only JSON: a page elsewhere can post a form here without asking,
        // but not JSON, which the browser first asks this server about —
        // and this server never says yes.
        if !json_body {
            return respond(
                &mut out,
                "415 Unsupported Media Type",
                "text/plain",
                b"JSON only",
            );
        }
        if length > ROBOT_LIMIT {
            return respond(
                &mut out,
                "413 Payload Too Large",
                "text/plain",
                b"too large",
            );
        }
        let Some(robot) = hub.lock().expect("viewer hub").robot.clone() else {
            return respond(&mut out, "404 Not Found", "text/plain", b"no robots here");
        };
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body)?;
        let (tx, rx) = mpsc::channel();
        let asked = robot.send(RobotRequest {
            body: String::from_utf8_lossy(&body).into_owned(),
            reply: tx,
            local,
            file: None,
        });
        return match asked
            .ok()
            .and_then(|_| rx.recv_timeout(ROBOT_DEADLINE).ok())
        {
            Some(answer) => respond(&mut out, "200 OK", "application/json", answer.as_bytes()),
            None => respond(
                &mut out,
                "503 Service Unavailable",
                "application/json",
                br#"{"ok":false,"error":"timeout"}"#,
            ),
        };
    }
    // A model file, as raw bytes, its name and unit in the query: from this
    // computer, or a tablet let in with the access code; and as
    // octet-stream, which a page elsewhere cannot send without first
    // asking this server — which never says yes.
    if method == "POST" && path == "/import" {
        if !octet_body {
            return respond(
                &mut out,
                "415 Unsupported Media Type",
                "text/plain",
                b"octet-stream only",
            );
        }
        let import_as = query_value(query, "as").unwrap_or_default();
        let max_bytes = if import_as == "floor" {
            FLOOR_IMPORT_LIMIT
        } else {
            IMPORT_LIMIT
        };
        if length == 0 || length > max_bytes {
            return respond(
                &mut out,
                "413 Payload Too Large",
                "text/plain",
                b"0 or too large",
            );
        }
        let Some(_permit) = ImportPermit::try_acquire() else {
            return respond(
                &mut out,
                "429 Too Many Requests",
                "application/json",
                r#"{"ok":false,"error":"이미 다른 모델을 가져오는 중입니다"}"#.as_bytes(),
            );
        };
        let Some(robot) = hub.lock().expect("viewer hub").robot.clone() else {
            return respond(&mut out, "404 Not Found", "text/plain", b"no robots here");
        };
        reader.get_mut().until = Instant::now() + UPLOAD_DEADLINE;
        // Grow incrementally as bytes arrive instead of pre-allocating up to
        // IMPORT_LIMIT before reading anything from the peer.
        let mut file = Vec::with_capacity(length.min(1 << 20));
        (&mut reader).take(length as u64).read_to_end(&mut file)?;
        if file.len() != length {
            return respond(
                &mut out,
                "400 Bad Request",
                "text/plain",
                b"incomplete upload",
            );
        }
        let query = |key: &str| query_value(query, key);
        let body = json!({
            "op": "import",
            "name": query("name").unwrap_or_default(),
            "unit": query("unit").and_then(|u| u.parse::<f64>().ok()),
            "keep": query("keep").as_deref() == Some("1"),
            // What the file is for: a model, or the site's drawing.
            "as": import_as,
        });
        let (tx, rx) = mpsc::channel();
        let asked = robot.send(RobotRequest {
            body: body.to_string(),
            reply: tx,
            local,
            file: Some(file),
        });
        return match asked
            .ok()
            .and_then(|_| rx.recv_timeout(IMPORT_DEADLINE).ok())
        {
            Some(answer) => respond(&mut out, "200 OK", "application/json", answer.as_bytes()),
            None => respond(
                &mut out,
                "503 Service Unavailable",
                "application/json",
                br#"{"ok":false,"error":"timeout"}"#,
            ),
        };
    }
    // Local-only CORS fallback for AI providers (e.g. EXAONE or a corporate /
    // self-hosted OpenAI-compatible server that does not send CORS headers).
    // Never exposed to remote LAN viewers, and requires JSON so cross-origin
    // web pages cannot trigger it.
    if method == "POST" && path == "/api/v1/ai/proxy" {
        if !local {
            return respond(&mut out, "403 Forbidden", "text/plain", b"local only");
        }
        if !json_body {
            return respond(
                &mut out,
                "415 Unsupported Media Type",
                "text/plain",
                b"JSON only",
            );
        }
        if length == 0 || length > AI_PROXY_LIMIT {
            return respond(
                &mut out,
                "413 Payload Too Large",
                "text/plain",
                b"0 or too large",
            );
        }
        let mut raw = Vec::with_capacity(length.min(1 << 20));
        (&mut reader).take(length as u64).read_to_end(&mut raw)?;
        if raw.len() != length {
            return respond(
                &mut out,
                "400 Bad Request",
                "text/plain",
                b"incomplete body",
            );
        }
        return handle_ai_proxy(&mut out, &raw);
    }
    if method != "GET" {
        return respond(
            &mut out,
            "405 Method Not Allowed",
            "text/plain",
            b"GET only",
        );
    }
    let extra_cookie = cookie_header(set_cookie.as_deref());
    if path == "/scene.bin" {
        // Made under the lock, written after it, as the stream's opening is.
        let bin = {
            let mut hub = hub.lock().expect("viewer hub");
            if !hub.has_scene {
                drop(hub);
                return respond_with(
                    &mut out,
                    "404 Not Found",
                    "text/plain",
                    &extra_cookie,
                    b"no scene yet",
                );
            }
            if hub.bin.is_none() {
                hub.bin = Some(Arc::new(hub.view.scene_bin()));
            }
            hub.bin.clone().unwrap()
        };
        return respond_with(
            &mut out,
            "200 OK",
            "application/octet-stream",
            &extra_cookie,
            &bin,
        );
    }
    if path == "/api/v1/health" {
        let body = {
            let hub = hub.lock().expect("viewer hub");
            let status: serde_json::Value =
                serde_json::from_str(&hub.status).unwrap_or(serde_json::Value::Null);
            json!({
                "ok": true,
                "api": "v1",
                "version": assets::VERSION,
                "has_scene": hub.has_scene,
                "status": status,
            })
            .to_string()
        };
        return respond_with(
            &mut out,
            "200 OK",
            "application/json",
            &extra_cookie,
            body.as_bytes(),
        );
    }
    if path == "/api/v1/state" {
        let body = {
            let hub = hub.lock().expect("viewer hub");
            let mut map = serde_json::Map::new();
            for (name, told) in &hub.states {
                let raw = if local {
                    Some(told.local.as_str())
                } else {
                    told.remote.as_deref()
                };
                if let Some(raw) = raw {
                    let parsed = serde_json::from_str(raw)
                        .unwrap_or_else(|_| serde_json::Value::String(raw.to_string()));
                    map.insert(name.clone(), parsed);
                }
            }
            let status: serde_json::Value =
                serde_json::from_str(&hub.status).unwrap_or(serde_json::Value::Null);
            json!({
                "ok": true,
                "api": "v1",
                "has_scene": hub.has_scene,
                "status": status,
                "states": map,
            })
            .to_string()
        };
        return respond_with(
            &mut out,
            "200 OK",
            "application/json",
            &extra_cookie,
            body.as_bytes(),
        );
    }
    if let Some(channel) = path.strip_prefix("/api/v1/state/") {
        let raw = {
            let hub = hub.lock().expect("viewer hub");
            hub.states.get(channel).and_then(|told| {
                if local {
                    Some(told.local.clone())
                } else {
                    told.remote.clone()
                }
            })
        };
        return match raw {
            Some(body) => respond_with(
                &mut out,
                "200 OK",
                "application/json",
                &extra_cookie,
                body.as_bytes(),
            ),
            None => respond_with(
                &mut out,
                "404 Not Found",
                "application/json",
                &extra_cookie,
                br#"{"ok":false,"error":"unknown state channel"}"#,
            ),
        };
    }
    if path == "/events" {
        return stream_events(out, hub, local, admitted_with, &extra_cookie);
    }
    match assets::get(path) {
        Some((mime, body)) => respond_with(&mut out, "200 OK", mime, &extra_cookie, body),
        None => respond_with(
            &mut out,
            "404 Not Found",
            "text/plain",
            &extra_cookie,
            b"not found",
        ),
    }
}

/// The cookie a tablet's browser keeps the access code in.
const COOKIE: &str = "kynex_key";

/// What another computer is shown when it is not let in.
const REFUSED_PAGE: &str = "<!doctype html><meta charset=utf-8>\
<meta name=viewport content=\"width=device-width,initial-scale=1\"><title>KYNEX</title>\
<body style=\"margin:0;display:grid;place-items:center;min-height:100vh;background:#15181d;color:#e6e8eb;font:16px system-ui,sans-serif\">\
<div style=\"max-width:520px;padding:24px;line-height:1.6\"><h2 style=\"color:#ff8a3d\">KYNEX</h2>\
<p>이 KYNEX는 지금 다른 기기에 공유되어 있지 않거나, 접속 코드가 맞지 않습니다.</p>\
<p>KYNEX를 실행한 컴퓨터에서 <b>도구 ▸ 태블릿·모바일에서 열기</b>를 켜고, 거기 나온 QR 코드나 주소로 다시 여세요.</p>\
<p style=\"color:#9aa3ad\">This KYNEX is not shared, or the access code is wrong. On the computer running KYNEX, turn on <b>Tools ▸ Open on a tablet or phone</b> and open the QR code or address it shows.</p></div>";

/// Whether a request is let in, and whether its browser is to keep the
/// access code it came with.
#[derive(Debug, PartialEq)]
enum Admit {
    No,
    Yes,
    Remember(String),
}

/// This computer always (unless `local_key` isolates loopback on Android);
/// another only while the viewer is shared (`lan_key`), with the access code
/// in its cookie or in the address.
fn admit(
    local: bool,
    local_key: Option<&str>,
    lan_key: Option<&str>,
    cookie: &str,
    given: Option<&str>,
) -> Admit {
    let required = if local {
        match local_key {
            Some(key) => key,
            None => return Admit::Yes,
        }
    } else {
        match lan_key {
            Some(key) => key,
            None => return Admit::No,
        }
    };
    if given.is_some_and(|g| same(g, required)) {
        return Admit::Remember(required.to_string());
    }
    let kept = cookie
        .split(';')
        .filter_map(|c| c.trim().split_once('='))
        .any(|(name, value)| name == COOKIE && same(value, required));
    if kept {
        Admit::Yes
    } else {
        Admit::No
    }
}

/// `a` is `b`, taking as long whichever byte differs.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// The value of `key` in `query` (`a=1&b=2`), decoded.
fn query_value(query: &str, key: &str) -> Option<String> {
    query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| percent_decode(v))
}

/// Whether a request named a host this server answers to: `localhost`, or
/// an address by its number.
///
/// A web page elsewhere can point a name it owns at 127.0.0.1 (DNS
/// rebinding) and then read this server as if it were its own origin; its
/// requests still carry its own name in `Host`. So a name other than
/// `localhost` is turned away, and numbers — which no outside page can
/// claim — are let in, which keeps `--lan` working by IP.
fn host_allowed(host: Option<&str>) -> bool {
    let Some(host) = host.map(str::trim).filter(|h| !h.is_empty()) else {
        return false;
    };
    if let Some(rest) = host.strip_prefix('[') {
        let Some((ip, tail)) = rest.split_once(']') else {
            return false;
        };
        if ip.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        return match tail {
            "" => true,
            _ => tail
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .is_some_and(|p| p > 0),
        };
    }
    let name = match host.split_once(':') {
        Some((name, port)) => {
            if port.parse::<u16>().ok().filter(|&p| p > 0).is_none() {
                return false;
            }
            name
        }
        None => host,
    };
    name.eq_ignore_ascii_case("localhost") || name.parse::<std::net::Ipv4Addr>().is_ok()
}

fn respond(out: &mut TcpStream, status: &str, mime: &str, body: &[u8]) -> io::Result<()> {
    respond_with(out, status, mime, "", body)
}

/// [`respond`], with `extra` headers (each ending `\r\n`).
fn respond_with(
    out: &mut TcpStream,
    status: &str,
    mime: &str,
    extra: &str,
    body: &[u8],
) -> io::Result<()> {
    write!(
        out,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\
         Cache-Control: no-cache\r\nX-Content-Type-Options: nosniff\r\n{extra}Connection: close\r\n\r\n",
        body.len()
    )?;
    out.write_all(body)?;
    out.flush()
}

/// Headers the local AI proxy lets through to the upstream provider.
const AI_PROXY_HEADERS: [&str; 7] = [
    "content-type",
    "authorization",
    "x-api-key",
    "x-goog-api-key",
    "anthropic-version",
    "anthropic-beta",
    "anthropic-dangerous-direct-browser-access",
];

struct AiProxyRequest {
    url: String,
    headers: Vec<(String, String)>,
    body: String,
}

fn has_ctrl(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

fn parse_ai_proxy_request(raw: &[u8]) -> Result<AiProxyRequest, &'static str> {
    let v: serde_json::Value = serde_json::from_slice(raw).map_err(|_| "invalid JSON")?;
    let url = v
        .get("url")
        .and_then(|u| u.as_str())
        .map(str::trim)
        .filter(|u| !u.is_empty() && u.len() <= 2048 && !has_ctrl(u))
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
        .ok_or("url must be http(s)")?
        .to_string();
    let mut headers = Vec::new();
    let mut has_content_type = false;
    if let Some(map) = v.get("headers").and_then(|h| h.as_object()) {
        for (name, val) in map {
            let lower = name.trim().to_ascii_lowercase();
            if !AI_PROXY_HEADERS.contains(&lower.as_str()) {
                return Err("header not allowed");
            }
            let Some(text) = val.as_str().filter(|t| t.len() <= 4096 && !has_ctrl(t)) else {
                return Err("invalid header value");
            };
            if lower == "content-type" {
                has_content_type = true;
            }
            headers.push((lower, text.to_string()));
        }
    }
    if !has_content_type {
        headers.push(("content-type".into(), "application/json".into()));
    }
    let body = match v.get("body") {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(other) if !other.is_null() => other.to_string(),
        _ => String::new(),
    };
    Ok(AiProxyRequest { url, headers, body })
}

fn escape_curl_config(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out
}

fn http_status_line(code: u16) -> String {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        529 => "Overloaded",
        _ => "Upstream",
    };
    format!("{code} {reason}")
}

struct TempFile(std::path::PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_temp_body(bytes: &[u8]) -> io::Result<TempFile> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    for attempt in 0..8u64 {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let path = std::env::temp_dir().join(format!(
            "kynex-ai-proxy-{pid}-{seq}-{nonce:08x}-{attempt}.tmp"
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(mut file) => {
                file.write_all(bytes)?;
                file.flush()?;
                return Ok(TempFile(path));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not create unique temp file",
    ))
}

fn extract_retry_after(raw_headers: &str) -> String {
    for line in raw_headers.lines().rev() {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("retry-after") {
                let val = v.trim();
                if !val.is_empty() && val.len() <= 64 && !has_ctrl(val) {
                    return format!("Retry-After: {val}\r\n");
                }
            }
        }
    }
    String::new()
}

fn split_helper_spec(spec: &str) -> (&str, Option<&str>) {
    // `127.0.0.1:port` or `127.0.0.1:port:token`
    let mut parts = spec.splitn(3, ':');
    let Some(host) = parts.next() else {
        return (spec, None);
    };
    let Some(port) = parts.next() else {
        return (spec, None);
    };
    let addr_len = host.len() + 1 + port.len();
    match parts.next() {
        Some(tok) if !tok.is_empty() => (&spec[..addr_len], Some(tok)),
        _ => (spec, None),
    }
}

fn proxy_via_helper(spec: &str, req: &AiProxyRequest) -> Result<(u16, String, Vec<u8>), String> {
    let (addr, token) = split_helper_spec(spec);
    let mut stream = TcpStream::connect(addr).map_err(|e| format!("helper connect: {e}"))?;
    let timeout = Some(Duration::from_secs(185));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    let mut headers_obj = serde_json::Map::new();
    for (k, v) in &req.headers {
        headers_obj.insert(k.clone(), serde_json::Value::String(v.clone()));
    }
    let payload = json!({
        "url": req.url,
        "headers": headers_obj,
        "body": req.body,
    })
    .to_string();
    let head = match token {
        Some(tok) => format!("AUTH {tok} POST_AI {}\n", payload.len()),
        None => format!("POST_AI {}\n", payload.len()),
    };
    stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(payload.as_bytes()))
        .and_then(|()| stream.flush())
        .map_err(|e| format!("helper send: {e}"))?;
    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .map_err(|e| format!("helper read: {e}"))?;
    let status_line = status_line.trim_end_matches(['\r', '\n']);
    if let Some(err) = status_line.strip_prefix("ERR ") {
        return Err(err.to_string());
    }
    let Some(rest) = status_line.strip_prefix("HTTP ") else {
        return Err("invalid helper response".into());
    };
    let mut parts = rest.splitn(2, ' ');
    let code: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .filter(|&c| (100..=599).contains(&c))
        .ok_or_else(|| "invalid helper HTTP status".to_string())?;
    let retry_extra = parts
        .next()
        .map(str::trim)
        .filter(|v| !v.is_empty() && v.len() <= 64 && !has_ctrl(v))
        .map(|v| format!("Retry-After: {v}\r\n"))
        .unwrap_or_default();
    let mut out = Vec::new();
    reader
        .take((AI_PROXY_RESPONSE_LIMIT + 1) as u64)
        .read_to_end(&mut out)
        .map_err(|e| format!("helper body: {e}"))?;
    if out.len() > AI_PROXY_RESPONSE_LIMIT {
        return Err("upstream response too large".into());
    }
    Ok((code, retry_extra, out))
}

/// Forwards an AI API POST request through the Android loopback helper (when
/// present) or the system's `curl` (so OS proxy settings and certificates
/// apply and API keys travel over stdin via `-K -`, never on the command line
/// or on disk).
fn handle_ai_proxy(out: &mut TcpStream, raw: &[u8]) -> io::Result<()> {
    let req = match parse_ai_proxy_request(raw) {
        Ok(r) => r,
        Err(msg) => {
            let body = json!({"error": {"message": msg}}).to_string();
            return respond(out, "400 Bad Request", "application/json", body.as_bytes());
        }
    };
    if let Ok(helper) = std::env::var("KYNEX_HTTP_HELPER") {
        let helper = helper.trim();
        if !helper.is_empty() {
            return match proxy_via_helper(helper, &req) {
                Ok((code, extra, upstream_body)) => {
                    let status = http_status_line(code);
                    respond_with(out, &status, "application/json", &extra, &upstream_body)
                }
                Err(msg) => {
                    let body = json!({"error": {"message": msg}}).to_string();
                    respond(out, "502 Bad Gateway", "application/json", body.as_bytes())
                }
            };
        }
    }
    let tmp = match write_temp_body(req.body.as_bytes()) {
        Ok(t) => t,
        Err(e) => {
            let body = json!({"error": {"message": format!("proxy temp file: {e}")}}).to_string();
            return respond(
                out,
                "500 Internal Server Error",
                "application/json",
                body.as_bytes(),
            );
        }
    };
    let hdr_tmp = write_temp_body(&[]).ok();
    let mut cfg = format!("url = \"{}\"\n", escape_curl_config(&req.url));
    for (name, val) in &req.headers {
        cfg.push_str(&format!(
            "header = \"{}: {}\"\n",
            escape_curl_config(name),
            escape_curl_config(val)
        ));
    }
    let mut data_arg = std::ffi::OsString::from("@");
    data_arg.push(tmp.0.as_os_str());
    let max_size = AI_PROXY_RESPONSE_LIMIT.to_string();
    let mut cmd = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    cmd.args([
        "-sS",
        "--proto",
        "=http,https",
        "--proto-redir",
        "=http,https",
        "--connect-timeout",
        "20",
        "--max-time",
        "180",
        "--max-filesize",
        &max_size,
        "-X",
        "POST",
        "-K",
        "-",
        "--data-binary",
    ])
    .arg(data_arg);
    if let Some(ref h) = hdr_tmp {
        cmd.arg("-D").arg(&h.0);
    }
    cmd.args(["-w", "\n%{http_code}"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let body = json!({"error": {"message": format!("curl unavailable: {e}")}}).to_string();
            return respond(out, "502 Bad Gateway", "application/json", body.as_bytes());
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(cfg.as_bytes());
    }
    let mut stdout = Vec::new();
    if let Some(out_pipe) = child.stdout.take() {
        let _ = out_pipe
            .take((AI_PROXY_RESPONSE_LIMIT + 64) as u64)
            .read_to_end(&mut stdout);
    }
    let mut stderr = Vec::new();
    if let Some(err_pipe) = child.stderr.take() {
        let _ = err_pipe.take(8192).read_to_end(&mut stderr);
    }
    let status_res = child.wait();
    drop(tmp);
    let extra_headers = hdr_tmp
        .as_ref()
        .and_then(|h| std::fs::read_to_string(&h.0).ok())
        .map(|s| extract_retry_after(&s))
        .unwrap_or_default();
    drop(hdr_tmp);
    match status_res {
        Ok(st) if st.success() => {}
        Ok(_) => {
            let err = String::from_utf8_lossy(&stderr).trim().to_string();
            let msg = if err.is_empty() {
                "upstream request failed".to_string()
            } else {
                err
            };
            let body = json!({"error": {"message": msg}}).to_string();
            return respond(out, "502 Bad Gateway", "application/json", body.as_bytes());
        }
        Err(e) => {
            let body = json!({"error": {"message": format!("proxy failed: {e}")}}).to_string();
            return respond(out, "502 Bad Gateway", "application/json", body.as_bytes());
        }
    }
    let Some(split) = stdout.iter().rposition(|&b| b == b'\n') else {
        let body = json!({"error": {"message": "invalid proxy response"}}).to_string();
        return respond(out, "502 Bad Gateway", "application/json", body.as_bytes());
    };
    let code = std::str::from_utf8(&stdout[split + 1..])
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .filter(|&c| (100..=599).contains(&c));
    let Some(code) = code else {
        let body = json!({"error": {"message": "invalid upstream status"}}).to_string();
        return respond(out, "502 Bad Gateway", "application/json", body.as_bytes());
    };
    let upstream_body = &stdout[..split];
    let status = http_status_line(code);
    respond_with(
        out,
        &status,
        "application/json",
        &extra_headers,
        upstream_body,
    )
}

fn stream_events(
    mut out: TcpStream,
    hub: &Mutex<Hub>,
    local: bool,
    admitted_with: Option<String>,
    extra_cookie: &str,
) -> io::Result<()> {
    out.set_read_timeout(None)?;
    out.set_nodelay(true)?;
    // What there is now, then everything from here on. Taking the one and
    // joining the other under the same lock means no edit falls between the
    // two; the writing happens after it is let go, so a viewer that reads
    // slowly — or not at all — holds up only its own thread, never the hub.
    let (tx, rx): (SyncSender<Arc<str>>, Receiver<Arc<str>>) =
        mpsc::sync_channel(VIEWER_QUEUE_LIMIT);
    let opening = {
        let mut hub = hub.lock().expect("viewer hub");
        // The code changed, or sharing stopped, since this was let in.
        if !local && (hub.lan_key.is_none() || hub.lan_key != admitted_with) {
            drop(hub);
            return respond(&mut out, "403 Forbidden", "text/plain", b"not shared");
        }
        let mut opening = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\
             {extra_cookie}Connection: keep-alive\r\n\r\n",
        );
        opening.push_str(&frame(
            "hello",
            &format!(
                "{{\"build\":\"{}\",\"version\":\"{}\",\"commit\":\"{}\",\"instance\":\"{}\"}}",
                assets::build_id(),
                assets::VERSION,
                assets::COMMIT,
                hub.instance
            ),
        ));
        opening.push_str(&frame("status", &hub.status));
        for (event, told) in &hub.states {
            match (local, &told.remote) {
                (true, _) => opening.push_str(&frame(event, &told.local)),
                (false, Some(remote)) => opening.push_str(&frame(event, remote)),
                (false, None) => {}
            }
        }
        if hub.has_scene {
            opening.push_str(&frame("scene", &scene_notice(&hub.view)));
        }
        hub.viewers.push((tx, local));
        opening
    };
    out.write_all(opening.as_bytes())?;
    out.flush()?;
    loop {
        match rx.recv_timeout(KEEPALIVE) {
            Ok(message) => out.write_all(message.as_bytes())?,
            Err(RecvTimeoutError::Timeout) => out.write_all(b": keepalive\n\n")?,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        out.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn get(addr: SocketAddr, path: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: localhost:8090\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn the_page_and_its_scripts_are_served() {
        let server = Server::start("127.0.0.1:0").unwrap();
        let page = get(server.addr(), "/");
        assert!(page.starts_with("HTTP/1.1 200"));
        assert!(page.contains("text/html"));
        assert!(get(server.addr(), "/vendor/three.module.min.js").contains("javascript"));
        assert!(get(server.addr(), "/nope").starts_with("HTTP/1.1 404"));
    }

    fn post(addr: SocketAddr, path: &str, mime: &str, body: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap();
        write!(
            s,
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: {mime}\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        // What came before a reset: a server answering a request it turns
        // away before reading its body may close on what is left of it.
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn a_robot_request_is_answered_by_whatever_takes_them() {
        let server = Server::start("127.0.0.1:0").unwrap();
        let addr = server.addr();
        let json = "application/json";
        assert!(post(addr, "/robot", json, "{}").starts_with("HTTP/1.1 404"));
        let requests = server.robot_requests();
        let answering = thread::spawn(move || {
            let r = requests.recv().unwrap();
            r.reply.send(format!("{{\"echo\":{}}}", r.body)).unwrap();
        });
        let out = post(addr, "/robot", json, "{\"op\":\"jog\"}");
        assert!(out.starts_with("HTTP/1.1 200"), "{out}");
        assert!(out.ends_with("{\"echo\":{\"op\":\"jog\"}}"), "{out}");
        answering.join().unwrap();
        // A form, which any page may send here unasked, is not taken.
        let form = "application/x-www-form-urlencoded";
        assert!(post(addr, "/robot", form, "op=jog").starts_with("HTTP/1.1 415"));
    }

    /// A model's bytes reach whatever takes requests, with its name and
    /// unit from the query; not as a form or as text, not empty.
    #[test]
    fn a_model_file_is_handed_on_with_its_name() {
        let server = Server::start("127.0.0.1:0").unwrap();
        let addr = server.addr();
        let requests = server.robot_requests();
        let answering = thread::spawn(move || {
            let r = requests.recv().unwrap();
            let file = r.file.clone().unwrap();
            r.reply
                .send(format!("{{\"got\":{},\"bytes\":{}}}", r.body, file.len()))
                .unwrap();
        });
        let octet = "application/octet-stream";
        let out = post(
            addr,
            "/import?name=%EB%B8%94%EB%A1%9D+1.stl&unit=0.001",
            octet,
            "solid x",
        );
        assert!(out.starts_with("HTTP/1.1 200"), "{out}");
        assert!(out.contains("\"name\":\"블록 1.stl\""), "{out}");
        assert!(out.contains("\"unit\":0.001"), "{out}");
        assert!(out.ends_with("\"bytes\":7}"), "{out}");
        answering.join().unwrap();
        for mime in ["text/plain", "multipart/form-data", "application/json"] {
            assert!(
                post(addr, "/import?name=a.stl", mime, "x").starts_with("HTTP/1.1 415"),
                "{mime}"
            );
        }
        assert!(post(addr, "/import?name=a.stl", octet, "").starts_with("HTTP/1.1 413"));
        assert_eq!(percent_decode("a%2Fb+c%zz%4"), "a/b c%zz%4");
    }

    #[test]
    fn the_scene_is_fetched_whole_and_as_bytes() {
        let server = Server::start("127.0.0.1:0").unwrap();
        let fetch = || {
            let mut s = TcpStream::connect(server.addr()).unwrap();
            write!(s, "GET /scene.bin HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
            let mut out = Vec::new();
            s.read_to_end(&mut out).unwrap();
            out
        };
        assert!(fetch().starts_with(b"HTTP/1.1 404"), "nothing to fetch yet");
        let mut doc = Document::new();
        doc.add_mesh_object("Cube", kreate_mesh::primitives::cube(1.0));
        server.reset(&doc);
        let out = fetch();
        assert!(out.starts_with(b"HTTP/1.1 200"));
        assert!(out.windows(4).any(|w| w == crate::scene::SCENE_MAGIC));
        // The same bytes for the next viewer, until the scene changes.
        assert_eq!(fetch(), out);
    }

    #[test]
    fn a_page_from_another_name_is_turned_away() {
        let server = Server::start("127.0.0.1:0").unwrap();
        let ask = |host: &str| {
            let mut s = TcpStream::connect(server.addr()).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            write!(s, "GET /events HTTP/1.1\r\n{host}\r\n").unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            out
        };
        // A rebound name: the page's own, pointing here.
        assert!(ask("Host: evil.example:8090\r\n").starts_with("HTTP/1.1 403"));
        assert!(ask("").starts_with("HTTP/1.1 403"), "no Host at all");
    }

    #[test]
    fn a_viewer_that_never_reads_holds_up_nobody() {
        let server = Server::start("127.0.0.1:0").unwrap();
        // A scene of some megabytes: more than any socket buffer holds.
        let mut doc = Document::new();
        for i in 0..400 {
            doc.add_mesh_object(
                format!("Ball{i}"),
                kreate_mesh::primitives::uv_sphere(1.0, 48, 24),
            );
        }
        server.reset(&doc);

        // Asks for the stream and then reads nothing, ever.
        let mut stuck = TcpStream::connect(server.addr()).unwrap();
        write!(stuck, "GET /events HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        while server.viewers() == 0 {
            thread::sleep(Duration::from_millis(5));
        }

        // Edits keep flowing to everyone else without waiting on it.
        let started = std::time::Instant::now();
        let first = doc.objects().next().unwrap().0;
        for k in 0..20 {
            doc.object_mut(first).unwrap().transform.translation.z = k as f64;
            server.update(&doc, None);
        }
        server.status(&Status::Waiting {
            address: "x".into(),
        });
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        assert!(get(server.addr(), "/").starts_with("HTTP/1.1 200"));
        drop(stuck);
    }

    #[test]
    fn one_machine_cannot_hold_every_connection() {
        let gate = Mutex::new(Gate::default());
        let other: IpAddr = "192.168.0.20".parse().unwrap();
        let near: IpAddr = "192.168.0.21".parse().unwrap();
        for _ in 0..MAX_PER_PEER {
            assert!(Gate::enter(&gate, other));
        }
        // Its share is used up; someone else's is not.
        assert!(!Gate::enter(&gate, other));
        assert!(Gate::enter(&gate, near));
        // Letting one go frees one.
        Gate::leave(&gate, other);
        assert!(Gate::enter(&gate, other));
    }

    #[test]
    fn this_machine_shares_only_the_total() {
        let gate = Mutex::new(Gate::default());
        let here: IpAddr = "127.0.0.1".parse().unwrap();
        for _ in 0..MAX_CONNECTIONS {
            assert!(Gate::enter(&gate, here), "past its share, within the total");
        }
        assert!(!Gate::enter(&gate, here), "but not past the total");
    }

    #[test]
    fn a_full_server_closes_the_door() {
        let server = Server::start("127.0.0.1:0").unwrap();
        // Every connection it will serve, held open and silent.
        let held: Vec<TcpStream> = (0..MAX_CONNECTIONS)
            .map(|_| TcpStream::connect(server.addr()).unwrap())
            .collect();
        thread::sleep(Duration::from_millis(300));
        let mut s = TcpStream::connect(server.addr()).unwrap();
        // Before the server can close it (see `a_header_with_no_end_is_cut_off`).
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let _ = write!(s, "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        assert!(out.is_empty(), "closed unanswered");
        drop(held);
        thread::sleep(Duration::from_millis(300));
        assert!(get(server.addr(), "/").starts_with("HTTP/1.1 200"));
    }

    #[test]
    fn hosts_by_name_and_by_number() {
        assert!(host_allowed(Some("localhost:8090")));
        assert!(host_allowed(Some("LOCALHOST")));
        assert!(host_allowed(Some("127.0.0.1:8090")));
        assert!(host_allowed(Some("192.168.0.12:8090")));
        assert!(host_allowed(Some("[::1]:8090")));
        assert!(host_allowed(Some("[::1]")));
        assert!(!host_allowed(Some("[::1")));
        assert!(!host_allowed(Some("[::1].evil.example")));
        assert!(!host_allowed(Some("localhost:evil")));
        assert!(!host_allowed(Some("localhost.evil.example")));
        assert!(!host_allowed(Some("evil.example:8090")));
        assert!(!host_allowed(Some("[not-an-ip]:1")));
        assert!(!host_allowed(None));
    }

    #[test]
    fn a_header_with_no_end_is_cut_off() {
        let server = Server::start("127.0.0.1:0").unwrap();
        let mut s = TcpStream::connect(server.addr()).unwrap();
        // Set before anything is sent: the server may cut the connection
        // while it is being written, and macOS then refuses to set it
        // (EINVAL) on the socket reset.
        s.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        // Far past the limit, never ending the line.
        let junk = vec![b'a'; 200 * 1024];
        let started = std::time::Instant::now();
        let _ = s.write_all(b"GET / HTTP/1.1\r\nX: ");
        let _ = s.write_all(&junk);
        let mut out = Vec::new();
        // The server answers and closes rather than reading for ever. Its
        // close may arrive as a reset, with the rest of ours unread: either
        // way the read ends well before the timeout.
        let _ = s.read_to_end(&mut out);
        assert!(started.elapsed() < Duration::from_secs(6));
        // And it still serves.
        assert!(get(server.addr(), "/").starts_with("HTTP/1.1 200"));
    }

    #[test]
    fn a_viewer_gets_the_scene_then_each_edit() {
        let server = Server::start("127.0.0.1:0").unwrap();
        let mut doc = Document::new();
        let cube = doc.add_mesh_object("Cube", kreate_mesh::primitives::cube(1.0));
        server.reset(&doc);

        let mut s = TcpStream::connect(server.addr()).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(s, "GET /events HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut reader = BufReader::new(s);
        let mut seen = String::new();
        let mut line = String::new();
        while !seen.contains("event: scene") {
            line.clear();
            reader.read_line(&mut line).unwrap();
            seen.push_str(&line);
        }
        while server.viewers() == 0 {
            thread::sleep(Duration::from_millis(5));
        }

        doc.object_mut(cube).unwrap().transform.translation.z = 1.5;
        server.update(&doc, None);
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            if line.starts_with("event: update") {
                break;
            }
        }
        line.clear();
        reader.read_line(&mut line).unwrap();
        let data: serde_json::Value =
            serde_json::from_str(line.trim_start_matches("data: ").trim()).unwrap();
        assert_eq!(data["objects"][0]["matrix"][14], 1.5);
    }

    /// This computer always; another only while shared, with the code.
    #[test]
    fn other_computers_need_the_access_code() {
        assert_eq!(admit(true, None, None, "", None), Admit::Yes);
        assert_eq!(admit(true, Some("loc"), None, "", None), Admit::No);
        assert_eq!(
            admit(true, Some("loc"), None, "", Some("loc")),
            Admit::Remember("loc".into())
        );
        assert_eq!(
            admit(true, Some("loc"), None, "kynex_key=loc", None),
            Admit::Yes
        );
        assert_eq!(admit(false, None, None, "", Some("abc")), Admit::No);
        assert_eq!(admit(false, None, Some("abc"), "", None), Admit::No);
        assert_eq!(admit(false, None, Some("abc"), "", Some("abd")), Admit::No);
        assert_eq!(
            admit(false, None, Some("abc"), "", Some("abc")),
            Admit::Remember("abc".into())
        );
        assert_eq!(
            admit(false, None, Some("abc"), "a=1; kynex_key=abc", None),
            Admit::Yes
        );
        assert_eq!(
            admit(false, None, Some("abc"), "kynex_key=ab", None),
            Admit::No
        );
        // A code no longer shared: the old one kept is not enough.
        assert_eq!(
            admit(false, None, Some("new"), "kynex_key=abc", None),
            Admit::No
        );
    }

    /// A second listener serves the same viewer.
    #[test]
    fn a_shared_listener_serves_the_same_viewer() {
        let server = Server::start("127.0.0.1:0").unwrap();
        let shared = server.share("127.0.0.1:0").unwrap();
        assert_ne!(shared.port(), server.addr().port());
        assert!(get(shared, "/").starts_with("HTTP/1.1 200"));
    }

    /// Another device's stream: refused once the code it came with is no
    /// longer the code; let go of when the code changes; never told what is
    /// this computer's alone.
    #[test]
    fn another_device_is_let_go_with_its_code_and_told_only_its_share() {
        let server = Server::start("127.0.0.1:0").unwrap();
        server.set_lan_key(Some("old".into()));
        server.state_for("share", "{\"key\":\"old\"}", None);
        server.state_for(
            "project",
            "{\"path\":\"C:/Users/me\"}",
            Some("{\"path\":null}"),
        );
        let remote = |admitted: Option<&str>| {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let mut client = TcpStream::connect(addr).unwrap();
            client
                .set_read_timeout(Some(Duration::from_millis(500)))
                .unwrap();
            let (conn, _) = listener.accept().unwrap();
            let hub = server.hub.clone();
            let admitted = admitted.map(str::to_string);
            thread::spawn(move || stream_events(conn, &hub, false, admitted, ""));
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = client.read(&mut buf) {
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            String::from_utf8_lossy(&got).into_owned()
        };
        let seen = remote(Some("old"));
        assert!(seen.starts_with("HTTP/1.1 200"), "{seen}");
        assert!(!seen.contains("event: share"), "{seen}");
        assert!(
            seen.contains("{\"path\":null}") && !seen.contains("C:/Users"),
            "{seen}"
        );
        assert_eq!(server.hub.lock().unwrap().viewers.len(), 1);
        // A new code: the device watching is let go, and comes back only
        // with the new one.
        server.set_lan_key(Some("new".into()));
        assert_eq!(server.hub.lock().unwrap().viewers.len(), 0);
        assert!(remote(Some("old")).starts_with("HTTP/1.1 403"));
        server.set_lan_key(None);
        assert!(remote(None).starts_with("HTTP/1.1 403"));
    }

    #[test]
    fn api_v1_health_state_and_op_endpoints() {
        let server = Server::start("127.0.0.1:0").unwrap();
        let addr = server.addr();
        server.state("cell", "{\"sunk\":12}");
        server.state_for("share", "{\"code\":\"secret\"}", None);

        let health = get(addr, "/api/v1/health");
        assert!(health.starts_with("HTTP/1.1 200"), "{health}");
        assert!(health.contains("\"api\":\"v1\""), "{health}");
        assert!(health.contains("\"ok\":true"), "{health}");

        let state = get(addr, "/api/v1/state");
        assert!(state.starts_with("HTTP/1.1 200"), "{state}");
        assert!(state.contains("\"sunk\":12"), "{state}");

        let cell = get(addr, "/api/v1/state/cell");
        assert!(cell.starts_with("HTTP/1.1 200"), "{cell}");
        assert!(cell.ends_with("{\"sunk\":12}"), "{cell}");

        let missing = get(addr, "/api/v1/state/does_not_exist");
        assert!(missing.starts_with("HTTP/1.1 404"), "{missing}");

        let rx = server.robot_requests();
        let handle = thread::spawn(move || {
            let req = rx.recv().unwrap();
            assert_eq!(req.body, "{\"op\":\"flow_summary\"}");
            let _ = req.reply.send("{\"ok\":true,\"sunk\":12}".into());
        });
        let resp = post(
            addr,
            "/api/v1/op",
            "application/json",
            "{\"op\":\"flow_summary\"}",
        );
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert!(resp.contains("\"sunk\":12"), "{resp}");
        handle.join().unwrap();
    }

    #[test]
    fn ai_proxy_validates_url_and_headers() {
        let server = Server::start("127.0.0.1:0").unwrap();
        let addr = server.addr();

        // Non-JSON rejected (CSRF guard).
        let form = post(
            addr,
            "/api/v1/ai/proxy",
            "text/plain",
            "{\"url\":\"https://api.exaone.ai/v1/chat/completions\"}",
        );
        assert!(form.starts_with("HTTP/1.1 415"), "{form}");

        // Non-http(s) URL rejected.
        let file_url = post(
            addr,
            "/api/v1/ai/proxy",
            "application/json",
            "{\"url\":\"file:///etc/passwd\",\"body\":\"{}\"}",
        );
        assert!(file_url.starts_with("HTTP/1.1 400"), "{file_url}");

        // Disallowed header rejected.
        let bad_header = post(
            addr,
            "/api/v1/ai/proxy",
            "application/json",
            "{\"url\":\"https://api.exaone.ai/v1/chat/completions\",\"headers\":{\"cookie\":\"a=b\"},\"body\":\"{}\"}",
        );
        assert!(bad_header.starts_with("HTTP/1.1 400"), "{bad_header}");

        // Control characters in header rejected.
        let crlf = post(
            addr,
            "/api/v1/ai/proxy",
            "application/json",
            "{\"url\":\"https://api.exaone.ai/v1/chat/completions\",\"headers\":{\"authorization\":\"Bearer x\\r\\nEvil: 1\"},\"body\":\"{}\"}",
        );
        assert!(crlf.starts_with("HTTP/1.1 400"), "{crlf}");
    }

    #[test]
    fn ai_proxy_forwards_post_and_status() {
        let server = Server::start("127.0.0.1:0").unwrap();
        let addr = server.addr();

        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let up_addr = upstream.local_addr().unwrap();
        let mock = thread::spawn(move || {
            for (status, reply_body) in [
                (
                    "200 OK",
                    r#"{"choices":[{"message":{"role":"assistant","content":"안녕"}}]}"#,
                ),
                (
                    "429 Too Many Requests",
                    r#"{"error":{"message":"rate limit exceeded"}}"#,
                ),
            ] {
                let (mut conn, _) = upstream.accept().unwrap();
                conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(conn.try_clone().unwrap());
                let mut head = String::new();
                let mut content_len = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line == "\n" || line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                    head.push_str(&line);
                }
                let mut body = vec![0u8; content_len];
                reader.read_exact(&mut body).unwrap();
                let body = String::from_utf8_lossy(&body);
                assert!(
                    head.to_ascii_lowercase()
                        .contains("authorization: bearer ex-test-key"),
                    "{head}"
                );
                assert!(body.contains("\"k-exaone_v2.5\""), "{body}");
                write!(
                    conn,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply_body}",
                    reply_body.len()
                )
                .unwrap();
                conn.flush().unwrap();
            }
        });

        let payload = json!({
            "url": format!("http://{up_addr}/v1/chat/completions"),
            "headers": {
                "content-type": "application/json",
                "authorization": "Bearer ex-test-key",
            },
            "body": json!({"model": "k-exaone_v2.5", "reasoning_effort": "low"}).to_string(),
        })
        .to_string();

        let ok_resp = post(addr, "/api/v1/ai/proxy", "application/json", &payload);
        assert!(ok_resp.starts_with("HTTP/1.1 200 OK"), "{ok_resp}");
        assert!(ok_resp.contains("안녕"), "{ok_resp}");

        let limited = post(addr, "/api/v1/ai/proxy", "application/json", &payload);
        assert!(
            limited.starts_with("HTTP/1.1 429 Too Many Requests"),
            "{limited}"
        );
        assert!(limited.contains("rate limit exceeded"), "{limited}");

        mock.join().unwrap();
    }
}
