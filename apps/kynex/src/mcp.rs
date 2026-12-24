//! Model Context Protocol (MCP) server for KYNEX.
//!
//! Exposes a running KYNEX instance's REST API (`/api/v1/*`) to external AI
//! clients (Claude Desktop, Cursor, Claude Code, Antigravity, etc.) over
//! standard newline-delimited JSON-RPC 2.0 on stdio, or Streamable HTTP
//! (`POST /mcp`) when `--http ADDR` is passed.
//!
//! ```text
//! kynex mcp [--url http://127.0.0.1:8090] [--key CODE] [--allow-unsafe]
//! kynex mcp --http 127.0.0.1:8091 [--url http://127.0.0.1:8090] [--key CODE]
//! ```

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use serde_json::{json, Value};

const DEFAULT_URL: &str = "http://127.0.0.1:8090";
const DEFAULT_PROTOCOL: &str = "2025-03-26";
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a tool waits for a study to end, before it says how far it is.
const STUDY_WAIT: Duration = Duration::from_secs(50);
const MAX_HTTP_BODY: usize = 16 * 1024 * 1024;

/// Ops blocked from `kynex_op` unless `--allow-unsafe` is explicitly passed,
/// mirroring the browser AI chat's safety boundary.
const BLOCKED_OPS: &[&str] = &[
    "ai_settings",
    "plc_link",
    "plc",
    "signals",
    "mirror",
    "follow",
    "share",
    "update",
    "project",
    "open_url",
];

const MCP_INSTRUCTIONS: &str = "\
KYNEX is a 3D cross-industry factory simulation, discrete-event process flow, \
and robot OLP (offline programming) studio. \
Use `kynex_health` and `get_state` first to inspect the open project, placed \
equipment items, process-flow components, and KPIs. \
Use `list_templates` to discover equipment keys and parameter ranges before \
calling `place_equipment`. Use `link_flow` and `set_rework_route` to wire \
process flows, `run_flow` / `set_speed` to run simulations, and `get_timeline` \
/ `get_contacts` / `compare_scenarios` to inspect bottlenecks, OEE, and collisions. \
Use `run_study` to find the warm-up time, what is most worth improving, or the best \
settings together, and `fit_times` to turn measured times into a distribution. Differences \
come with a 95% interval: do not call one an improvement unless it is marked `sure`.";

/// CLI entrypoint for `kynex mcp ...`.
pub fn run(args: Vec<String>) -> Result<(), String> {
    let mut url = std::env::var("KYNEX_URL").unwrap_or_else(|_| DEFAULT_URL.to_string());
    let mut key = std::env::var("KYNEX_KEY").ok().filter(|k| !k.is_empty());
    let mut allow_unsafe = false;
    let mut http_bind: Option<String> = None;

    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--url" => url = it.next().ok_or("--url needs a value")?,
            "--key" => {
                let k = it.next().ok_or("--key needs a value")?;
                key = (!k.is_empty()).then_some(k);
            }
            "--http" => http_bind = Some(it.next().ok_or("--http needs an address")?),
            "--allow-unsafe" => allow_unsafe = true,
            "-h" | "--help" => {
                eprintln!(
                    "kynex mcp [--url {DEFAULT_URL}] [--key CODE] [--http ADDR] [--allow-unsafe]"
                );
                return Ok(());
            }
            other => return Err(format!("unknown option {other:?}")),
        }
    }

    let client = Client::new(&url, key)?;
    let server = McpServer {
        client,
        allow_unsafe,
    };

    if let Some(addr) = http_bind {
        serve_http(&server, &addr)
    } else {
        let stdin = io::stdin();
        let stdout = io::stdout();
        serve_stdio(&server, BufReader::new(stdin.lock()), stdout.lock())
    }
}

/// Minimal HTTP/1.1 client talking to KYNEX's `/api/v1/*` endpoints.
#[derive(Clone, Debug)]
struct Client {
    host: String,
    port: u16,
    base_path: String,
    key: Option<String>,
}

impl Client {
    fn new(url: &str, key: Option<String>) -> Result<Self, String> {
        let rest = url
            .trim()
            .strip_prefix("http://")
            .ok_or_else(|| format!("unsupported URL {url:?}: expected http://host[:port]"))?;
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], rest[i..].trim_end_matches('/')),
            None => (rest, ""),
        };
        if authority.is_empty() {
            return Err(format!("missing host in URL {url:?}"));
        }
        let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
            let end = bracketed
                .find(']')
                .ok_or_else(|| format!("unclosed IPv6 host in {url:?}"))?;
            let h = format!("[{}]", &bracketed[..end]);
            let after = &bracketed[end + 1..];
            let p = match after.strip_prefix(':') {
                Some(ps) => ps
                    .parse::<u16>()
                    .map_err(|_| format!("bad port in {url:?}"))?,
                None if after.is_empty() => 80,
                None => return Err(format!("bad authority in {url:?}")),
            };
            (h, p)
        } else if let Some((h, ps)) = authority.rsplit_once(':') {
            let p = ps
                .parse::<u16>()
                .map_err(|_| format!("bad port in {url:?}"))?;
            (h.to_string(), p)
        } else {
            (authority.to_string(), 80)
        };
        Ok(Self {
            host,
            port,
            base_path: path.to_string(),
            key,
        })
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
    ) -> Result<(u16, Vec<u8>), String> {
        let addr = format!("{}:{}", self.host, self.port);
        let mut stream = TcpStream::connect(&addr).map_err(|e| {
            format!(
                "cannot reach KYNEX at http://{addr} ({e}). Start KYNEX first (e.g. `kynex view`)."
            )
        })?;
        let _ = stream.set_read_timeout(Some(HTTP_TIMEOUT));
        let _ = stream.set_write_timeout(Some(HTTP_TIMEOUT));

        let full_path = format!("{}{}", self.base_path, path);
        let mut head = format!(
            "{method} {full_path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nAccept: application/json\r\n"
        );
        if let Some(key) = &self.key {
            head.push_str(&format!("Cookie: kynex_key={key}\r\n"));
        }
        if let Some(b) = body {
            head.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                b.len()
            ));
        }
        head.push_str("\r\n");

        stream
            .write_all(head.as_bytes())
            .map_err(|e| format!("HTTP write failed: {e}"))?;
        if let Some(b) = body {
            stream
                .write_all(b)
                .map_err(|e| format!("HTTP body write failed: {e}"))?;
        }
        let _ = stream.flush();

        let mut raw = Vec::new();
        stream
            .take((MAX_HTTP_BODY + 65536) as u64)
            .read_to_end(&mut raw)
            .map_err(|e| format!("HTTP read failed: {e}"))?;

        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or_else(|| "malformed HTTP response from KYNEX".to_string())?;
        let header_str = std::str::from_utf8(&raw[..split])
            .map_err(|_| "non-UTF-8 HTTP headers from KYNEX".to_string())?;
        let mut lines = header_str.lines();
        let status_line = lines.next().unwrap_or_default();
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or_else(|| format!("bad HTTP status line: {status_line:?}"))?;
        let chunked = lines.any(|l| {
            let low = l.to_ascii_lowercase();
            low.starts_with("transfer-encoding:") && low.contains("chunked")
        });
        let rest = &raw[split + 4..];
        let payload = if chunked {
            decode_chunked(rest)?
        } else {
            rest.to_vec()
        };
        Ok((status, payload))
    }

    fn get_json(&self, path: &str) -> Result<Value, String> {
        let (status, bytes) = self.request("GET", path, None)?;
        let text = String::from_utf8_lossy(&bytes);
        let parsed: Value = serde_json::from_str(&text)
            .map_err(|e| format!("KYNEX returned non-JSON ({status}) for {path}: {e}"))?;
        if status >= 400 {
            let msg = parsed["error"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| format!("HTTP {status} for {path}"));
            return Err(msg);
        }
        Ok(parsed)
    }

    fn post_op(&self, op: &Value) -> Result<Value, String> {
        let bytes = serde_json::to_vec(op).map_err(|e| e.to_string())?;
        let (status, resp) = self.request("POST", "/api/v1/op", Some(&bytes))?;
        let text = String::from_utf8_lossy(&resp);
        if status >= 400 {
            return Err(format!("KYNEX HTTP {status}: {}", text.trim()));
        }
        serde_json::from_str(&text)
            .map_err(|e| format!("KYNEX returned non-JSON for /api/v1/op: {e}"))
    }
}

fn decode_chunked(mut data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let end = data
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| "truncated chunked HTTP body".to_string())?;
        let size_str = std::str::from_utf8(&data[..end])
            .map_err(|_| "invalid chunk size".to_string())?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_str, 16)
            .map_err(|_| format!("invalid hex chunk size {size_str:?}"))?;
        data = &data[end + 2..];
        if size == 0 {
            break;
        }
        if data.len() < size + 2 {
            return Err("truncated chunk payload".into());
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
    Ok(out)
}

/// Whether `uid` belongs to the placed item rooted at `root`: exact match for
/// session/non-library objects (`root < library::EQUIPMENT`), or within the
/// item's `[root, root + library::PER_ITEM)` block for library equipment.
fn uid_under_item_root(uid: u64, root: u64) -> bool {
    uid == root
        || (root >= crate::library::EQUIPMENT
            && uid >= root
            && uid < root.saturating_add(crate::library::PER_ITEM))
}

fn touches_plc_step(step: &Value) -> bool {
    matches!(
        step.get("type").and_then(Value::as_str),
        Some("signal_set" | "signal_wait")
    ) || step
        .get("cond")
        .and_then(|c| c.get("kind"))
        .and_then(Value::as_str)
        == Some("plc")
}

fn unsafe_op_reason(op: &str, req: &Value) -> Option<&'static str> {
    if BLOCKED_OPS.contains(&op) {
        return Some("sensitive op is blocked unless --allow-unsafe is enabled");
    }
    if op == "steps_paste" {
        return Some("steps_paste may inject PLC signal steps and is blocked unless --allow-unsafe is enabled");
    }
    if op == "scenario" && req.get("action").and_then(Value::as_str) == Some("load") {
        return Some("scenario load may activate PLC-linked programs and is blocked unless --allow-unsafe is enabled");
    }
    if matches!(op, "add" | "edit") && req.get("step").is_some_and(touches_plc_step) {
        return Some("PLC signal program steps are blocked unless --allow-unsafe is enabled");
    }
    None
}

/// MCP JSON-RPC 2.0 protocol server backed by a KYNEX HTTP [`Client`].
#[derive(Clone)]
struct McpServer {
    client: Client,
    allow_unsafe: bool,
}

impl McpServer {
    /// Handles one JSON-RPC 2.0 message (or batch array). Returns `None` for notifications.
    fn handle(&self, msg: &Value) -> Option<Value> {
        if let Some(batch) = msg.as_array() {
            if batch.is_empty() {
                return Some(rpc_error(
                    Value::Null,
                    -32600,
                    "Invalid Request: empty batch",
                ));
            }
            let replies: Vec<Value> = batch.iter().filter_map(|m| self.handle_one(m)).collect();
            return if replies.is_empty() {
                None
            } else {
                Some(Value::Array(replies))
            };
        }
        self.handle_one(msg)
    }

    fn handle_one(&self, msg: &Value) -> Option<Value> {
        if !msg.is_object() {
            return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
        }
        let method = msg.get("method").and_then(Value::as_str);
        // JSON-RPC notifications have a method and no id.
        let Some(id) = msg.get("id").cloned() else {
            return if method.is_some() {
                None
            } else {
                Some(rpc_error(
                    Value::Null,
                    -32600,
                    "Invalid Request: missing method",
                ))
            };
        };
        let Some(method) = method else {
            return Some(rpc_error(id, -32600, "Invalid Request: missing method"));
        };
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        match method {
            "initialize" => {
                let ver = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .filter(|v| !v.is_empty())
                    .unwrap_or(DEFAULT_PROTOCOL);
                Some(rpc_ok(
                    id,
                    json!({
                        "protocolVersion": ver,
                        "capabilities": {
                            "tools": {},
                            "resources": {}
                        },
                        "serverInfo": {
                            "name": "kynex",
                            "version": env!("KYNEX_VERSION")
                        },
                        "instructions": MCP_INSTRUCTIONS
                    }),
                ))
            }
            "ping" => Some(rpc_ok(id, json!({}))),
            "resources/list" => Some(rpc_ok(id, json!({ "resources": resource_defs() }))),
            "resources/read" => {
                let uri = params
                    .get("uri")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                match self.read_resource(uri) {
                    Ok(val) => {
                        let text = serde_json::to_string_pretty(&val).unwrap_or_default();
                        Some(rpc_ok(
                            id,
                            json!({
                                "contents": [{
                                    "uri": uri,
                                    "mimeType": "application/json",
                                    "text": text
                                }]
                            }),
                        ))
                    }
                    Err(e) => Some(rpc_error(id, -32002, &e)),
                }
            }
            "tools/list" => Some(rpc_ok(id, json!({ "tools": tool_defs() }))),
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match self.call_tool(name, &args) {
                    Ok(val) => {
                        let is_err = val.get("ok") == Some(&Value::Bool(false));
                        let text = serde_json::to_string_pretty(&val).unwrap_or_default();
                        Some(rpc_ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": text }],
                                "isError": is_err
                            }),
                        ))
                    }
                    Err(e) => Some(rpc_ok(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": json!({ "ok": false, "error": e }).to_string() }],
                            "isError": true
                        }),
                    )),
                }
            }
            _ => Some(rpc_error(
                id,
                -32601,
                &format!("Method not found: {method}"),
            )),
        }
    }

    fn read_resource(&self, uri: &str) -> Result<Value, String> {
        match uri {
            "kynex://health" => self.client.get_json("/api/v1/health"),
            "kynex://state" => self.client.get_json("/api/v1/state"),
            "kynex://state/timeline" => Ok(self
                .client
                .get_json("/api/v1/state/timeline")
                .unwrap_or(Value::Null)),
            "kynex://state/contacts" => Ok(self
                .client
                .get_json("/api/v1/state/contacts")
                .unwrap_or_else(|_| json!([]))),
            _ => {
                let channel = uri
                    .strip_prefix("kynex://state/")
                    .ok_or_else(|| format!("unknown resource URI: {uri}"))?;
                if channel.is_empty()
                    || !channel
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    return Err(format!("invalid state channel in URI: {uri}"));
                }
                self.client.get_json(&format!("/api/v1/state/{channel}"))
            }
        }
    }

    fn ensure_plc_not_live_for_mutation(&self) -> Result<(), String> {
        if self.allow_unsafe {
            return Ok(());
        }
        if let Ok(plc) = self.client.get_json("/api/v1/state/plc") {
            if plc.get("on").and_then(Value::as_bool) == Some(true) {
                return Err(
                    "live PLC link is active; mutating ops are blocked unless `kynex mcp --allow-unsafe` is enabled"
                        .into(),
                );
            }
        }
        Ok(())
    }

    fn call_tool(&self, name: &str, a: &Value) -> Result<Value, String> {
        match name {
            "kynex_health" => self.client.get_json("/api/v1/health"),
            "get_state" => self.tool_get_state(a.get("name_contains").and_then(Value::as_str)),
            "list_templates" => {
                self.tool_list_templates(a.get("group_contains").and_then(Value::as_str))
            }
            "place_equipment" => {
                self.ensure_plc_not_live_for_mutation()?;
                let template = req_str(a, "template")?;
                let x = req_f64(a, "x")?;
                let y = req_f64(a, "y")?;
                let z = a.get("z").and_then(Value::as_f64).unwrap_or(0.0);
                let yaw = a
                    .get("yaw_deg")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
                    .to_radians();
                let params = obj_arg(a.get("params"))?;
                let r = self.client.post_op(&json!({
                    "op": "place",
                    "template": template,
                    "at": [x, y, z],
                    "yaw": yaw,
                    "params": params
                }))?;
                if r.get("ok") != Some(&Value::Bool(true)) {
                    return Ok(r);
                }
                let mut assigned_name = r.get("name").cloned().unwrap_or(Value::Null);
                let mut rename_error: Option<Value> = None;
                if let Some(custom_name) = a.get("name").and_then(Value::as_str) {
                    if !custom_name.is_empty() {
                        let ren = self.client.post_op(&json!({
                            "op": "rename",
                            "item": r["item"],
                            "name": custom_name
                        }))?;
                        if ren.get("ok") == Some(&Value::Bool(true)) {
                            assigned_name = Value::String(custom_name.to_string());
                        } else {
                            rename_error = ren.get("error").cloned();
                        }
                    }
                }
                let mut out = json!({
                    "ok": true,
                    "item": r["item"],
                    "root": r["root"],
                    "name": assigned_name
                });
                if let Some(err) = rename_error {
                    out["rename_error"] = err;
                }
                Ok(out)
            }
            "move_equipment" => {
                self.ensure_plc_not_live_for_mutation()?;
                let item_ref = req_str(a, "item")?;
                let item = self.find_item(item_ref)?;
                let cur_at = item["at"].as_array();
                let cur_x = cur_at
                    .and_then(|v| v.first())
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                let cur_y = cur_at
                    .and_then(|v| v.get(1))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                let cur_z = cur_at
                    .and_then(|v| v.get(2))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                let x = a.get("x").and_then(Value::as_f64).unwrap_or(cur_x);
                let y = a.get("y").and_then(Value::as_f64).unwrap_or(cur_y);
                let z = a.get("z").and_then(Value::as_f64).unwrap_or(cur_z);
                let yaw = a
                    .get("yaw_deg")
                    .and_then(Value::as_f64)
                    .map(f64::to_radians)
                    .or_else(|| item["yaw"].as_f64())
                    .unwrap_or(0.0);
                self.client.post_op(&json!({
                    "op": "move",
                    "item": item["id"],
                    "at": [x, y, z],
                    "yaw": yaw
                }))
            }
            "set_equipment_params" => {
                self.ensure_plc_not_live_for_mutation()?;
                let item_ref = req_str(a, "item")?;
                let item = self.find_item(item_ref)?;
                let params = obj_arg(a.get("params"))?;
                self.client.post_op(&json!({
                    "op": "resize",
                    "item": item["id"],
                    "params": params
                }))
            }
            "remove_equipment" => {
                self.ensure_plc_not_live_for_mutation()?;
                let item_ref = req_str(a, "item")?;
                let item = self.find_item(item_ref)?;
                self.client.post_op(&json!({
                    "op": "remove",
                    "item": item["id"]
                }))
            }
            "set_flow_role" => {
                self.ensure_plc_not_live_for_mutation()?;
                let comp_ref = req_str(a, "component")?;
                let kind = req_str(a, "kind")?;
                let props = obj_arg(a.get("props"))?;
                let object = self.resolve_component_or_item_object(comp_ref)?;
                self.client.post_op(&json!({
                    "op": "role",
                    "object": object,
                    "kind": kind,
                    "props": props
                }))
            }
            "link_flow" => {
                self.ensure_plc_not_live_for_mutation()?;
                let from_ref = req_str(a, "from")?;
                let to_arr = a
                    .get("to")
                    .and_then(Value::as_array)
                    .ok_or("missing required array 'to'")?;
                let mode = a.get("mode").and_then(Value::as_str).unwrap_or("set");
                let cell = self.client.get_json("/api/v1/state/cell")?;
                let lib = self.client.get_json("/api/v1/state/library").ok();
                let from = find_component_in(&cell, lib.as_ref(), from_ref)?;
                let from_obj = from["object"]
                    .as_str()
                    .ok_or("source component has no object id")?;
                let mut next: Vec<String> = if mode == "add" {
                    from["flow"]["next"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                } else {
                    Vec::new()
                };
                for target in to_arr {
                    let t_name = target
                        .as_str()
                        .ok_or("each entry in 'to' must be a component name or object id")?;
                    let c = find_component_in(&cell, lib.as_ref(), t_name)?;
                    let obj = c["object"]
                        .as_str()
                        .ok_or("target component has no object id")?
                        .to_string();
                    if !next.contains(&obj) {
                        next.push(obj);
                    }
                }
                self.client.post_op(&json!({
                    "op": "flow_next",
                    "object": from_obj,
                    "next": next
                }))
            }
            "set_rework_route" => {
                self.ensure_plc_not_live_for_mutation()?;
                let station_ref = req_str(a, "station")?;
                let cell = self.client.get_json("/api/v1/state/cell")?;
                let lib = self.client.get_json("/api/v1/state/library").ok();
                let station = find_component_in(&cell, lib.as_ref(), station_ref)?;
                let station_obj = station["object"]
                    .as_str()
                    .ok_or("station has no object id")?;
                let target_obj = match a.get("target").and_then(Value::as_str) {
                    Some(t) if !t.trim().is_empty() => {
                        let target = find_component_in(&cell, lib.as_ref(), t)?;
                        Some(
                            target["object"]
                                .as_str()
                                .ok_or("target has no object id")?
                                .to_string(),
                        )
                    }
                    _ => None,
                };
                self.client.post_op(&json!({
                    "op": "flow_rework",
                    "object": station_obj,
                    "target": target_obj
                }))
            }
            "run_flow" => {
                self.ensure_plc_not_live_for_mutation()?;
                let action = req_str(a, "action")?;
                let op = match action {
                    "reset" => json!({ "op": "reset_run" }),
                    "pause" => json!({ "op": "pause" }),
                    "resume" => json!({ "op": "resume" }),
                    "stop" => json!({ "op": "flow", "action": "stop" }),
                    "start" => json!({ "op": "flow", "action": "start" }),
                    other => {
                        return Err(format!(
                        "unknown action {other:?}: expected start, pause, resume, stop, or reset"
                    ))
                    }
                };
                self.client.post_op(&op)
            }
            "set_speed" => {
                let speed = req_f64(a, "speed")?;
                self.client
                    .post_op(&json!({ "op": "speed", "speed": speed }))
            }
            "get_contacts" => {
                let contacts = self
                    .client
                    .get_json("/api/v1/state/contacts")
                    .unwrap_or_else(|_| json!([]));
                Ok(json!({ "ok": true, "contacts": contacts }))
            }
            "get_timeline" => {
                let timeline = self
                    .client
                    .get_json("/api/v1/state/timeline")
                    .unwrap_or(Value::Null);
                Ok(json!({ "ok": true, "timeline": timeline }))
            }
            "compare_scenarios" => {
                if let Some(save_name) = a.get("save_name").and_then(Value::as_str) {
                    if !save_name.trim().is_empty() {
                        let saved = self.client.post_op(&json!({
                            "op": "scenario",
                            "action": "save",
                            "name": save_name
                        }))?;
                        if saved.get("ok") == Some(&Value::Bool(false)) {
                            return Ok(saved);
                        }
                    }
                }
                let run_now = a.get("run").and_then(Value::as_bool).unwrap_or(true);
                if run_now {
                    let hours = a.get("hours").and_then(Value::as_f64).unwrap_or(1.0);
                    let reps = a.get("reps").and_then(Value::as_u64).unwrap_or(1);
                    let percent = a
                        .get("precision_percent")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let begun = self.studies_begun()?;
                    let started = self.client.post_op(&json!({
                        "op": "scenario",
                        "action": "run",
                        "seconds": (hours * 3600.0).clamp(60.0, 86400.0),
                        "reps": reps.clamp(1, 50),
                        "precision": percent / 100.0
                    }))?;
                    if started.get("ok") == Some(&Value::Bool(false)) {
                        return Ok(started);
                    }
                    let (scenarios, done) = self.when_studied(begun + 1)?;
                    return Ok(json!({ "ok": true, "finished": done, "scenarios": scenarios }));
                }
                let scenarios = self.client.get_json("/api/v1/state/scenarios")?;
                Ok(json!({ "ok": true, "scenarios": scenarios }))
            }
            "run_study" => self.tool_run_study(a),
            "fit_times" => {
                let times = a
                    .get("times")
                    .and_then(Value::as_array)
                    .ok_or("missing required array argument 'times'")?;
                self.client
                    .post_op(&json!({ "op": "fit_times", "times": times }))
            }
            "kynex_op" => {
                let req = obj_arg(a.get("request"))?;
                let op = req
                    .get("op")
                    .and_then(Value::as_str)
                    .ok_or("request object must include string field 'op'")?;
                if !self.allow_unsafe {
                    if let Some(why) = unsafe_op_reason(op, &req) {
                        return Err(format!(
                            "op {op:?} blocked: {why} (start `kynex mcp --allow-unsafe` to enable)"
                        ));
                    }
                    self.ensure_plc_not_live_for_mutation()?;
                }
                self.client.post_op(&req)
            }
            other => Err(format!("unknown tool: {other}")),
        }
    }

    /// How many comparisons and studies have been begun.
    fn studies_begun(&self) -> Result<u64, String> {
        let state = self.client.get_json("/api/v1/state/scenarios")?;
        Ok(state["begun"].as_u64().unwrap_or(0))
    }

    /// The scenarios' state once the `begun`th comparison or study has
    /// ended, or after [`STUDY_WAIT`]; and whether it had.
    fn when_studied(&self, begun: u64) -> Result<(Value, bool), String> {
        let deadline = std::time::Instant::now() + STUDY_WAIT;
        loop {
            let state = self.client.get_json("/api/v1/state/scenarios")?;
            let running = |key: &str| match state.get(key) {
                None | Some(Value::Null) => false,
                Some(v) => v.as_bool().unwrap_or(true),
            };
            // Not the state from before it began.
            let done = state["begun"].as_u64().is_none_or(|n| n >= begun)
                && !["comparing", "sweeping", "studying"]
                    .into_iter()
                    .any(running);
            if done || std::time::Instant::now() >= deadline {
                return Ok((state, done));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Runs a study of the cell as it stands and waits for its answer.
    fn tool_run_study(&self, a: &Value) -> Result<Value, String> {
        let answer = |state: &Value, done: bool| {
            if done {
                json!({ "ok": true, "finished": true, "studied": state["studied"] })
            } else {
                json!({
                    "ok": true, "finished": false, "progress_percent": state["progress"],
                    "next": "call run_study with study \"result\" to wait for the rest, or \"stop\"",
                })
            }
        };
        let study = match req_str(a, "study")? {
            "result" => {
                let (state, done) = self.when_studied(0)?;
                return Ok(answer(&state, done));
            }
            "stop" => {
                return self
                    .client
                    .post_op(&json!({ "op": "scenario", "action": "stop" }));
            }
            "optimize" => "optimise",
            study => study,
        };
        let number = |key: &str| a.get(key).and_then(Value::as_f64);
        let mut request = json!({
            "op": "scenario",
            "action": "study",
            "study": study,
            "seconds": (number("hours").unwrap_or(1.0) * 3600.0).clamp(60.0, 86400.0),
            "reps": a.get("reps").and_then(Value::as_u64).unwrap_or(5).clamp(2, 50),
            "by": number("by_percent").unwrap_or(10.0) / 100.0,
            "goal": a.get("goal").and_then(Value::as_str).unwrap_or("rate"),
            "least_rate": number("least_rate").unwrap_or(0.0),
            "tries": a.get("tries").and_then(Value::as_u64).unwrap_or(60),
        });
        if let Some(vary) = a.get("vary").and_then(Value::as_array) {
            let cell = self.client.get_json("/api/v1/state/cell")?;
            let lib = self.client.get_json("/api/v1/state/library").ok();
            request["vary"] = vary
                .iter()
                .map(|v| {
                    let c = find_component_in(&cell, lib.as_ref(), req_str(v, "component")?)?;
                    Ok(json!({
                        "object": c["object"], "prop": req_str(v, "prop")?,
                        "from": req_f64(v, "from")?, "to": req_f64(v, "to")?,
                        "step": req_f64(v, "step")?,
                    }))
                })
                .collect::<Result<Vec<_>, String>>()?
                .into();
        }
        let begun = self.studies_begun()?;
        let started = self.client.post_op(&request)?;
        if started.get("ok") == Some(&Value::Bool(false)) {
            return Ok(started);
        }
        let (state, done) = self.when_studied(begun + 1)?;
        Ok(answer(&state, done))
    }

    fn tool_get_state(&self, name_contains: Option<&str>) -> Result<Value, String> {
        let all = self.client.get_json("/api/v1/state")?;
        let states = &all["states"];
        let cell = &states["cell"];
        let lib = &states["library"];
        let pose = &states["pose"];
        let contacts = &states["contacts"];
        let project = &states["project"];

        let filter = name_contains.unwrap_or("").to_ascii_lowercase();
        let keep = |name: &str| filter.is_empty() || name.to_ascii_lowercase().contains(&filter);

        const LIMIT: usize = 150;
        let all_items = lib["items"].as_array().cloned().unwrap_or_default();
        let parent_item_name = |obj_str: &str| -> Option<String> {
            let uid: u64 = obj_str.parse().ok()?;
            all_items.iter().find_map(|item| {
                let root: u64 = item["root"].as_str()?.parse().ok()?;
                uid_under_item_root(uid, root)
                    .then(|| item["name"].as_str().unwrap_or("").to_string())
            })
        };

        let filtered_items: Vec<Value> = all_items
            .iter()
            .filter(|i| keep(i["name"].as_str().unwrap_or("")))
            .map(|i| {
                let yaw_deg = i["yaw"]
                    .as_f64()
                    .map(|r| (r.to_degrees() * 10.0).round() / 10.0);
                json!({
                    "id": i["id"],
                    "name": i["name"],
                    "template": i["template"],
                    "object": i["root"],
                    "at": i["at"],
                    "yaw_deg": yaw_deg,
                    "locked": i["locked"].as_bool().unwrap_or(false),
                    "params": i["params"]
                })
            })
            .collect();
        let total_items = filtered_items.len();

        let f = &cell["flow"];
        let stations = f["stations"].as_array().cloned().unwrap_or_default();
        let station_stats = |obj_str: &str| -> Option<&Value> {
            stations
                .iter()
                .find(|s| s["object"].as_str() == Some(obj_str))
        };
        let bottleneck = stations
            .iter()
            .filter(|s| s["busy"].as_f64().unwrap_or(0.0) > 0.0)
            .max_by(|a, b| {
                a["busy"]
                    .as_f64()
                    .unwrap_or(0.0)
                    .total_cmp(&b["busy"].as_f64().unwrap_or(0.0))
            })
            .map(|s| {
                let obj = s["object"].as_str().unwrap_or("");
                let item_name = parent_item_name(obj);
                json!({
                    "object": s["object"],
                    "name": item_name.as_deref().or_else(|| s["name"].as_str()).unwrap_or(""),
                    "busy": s["busy"],
                    "blocked": s["blocked"],
                    "oee": s["oee"]
                })
            })
            .unwrap_or(Value::Null);

        let all_comps = cell["components"].as_array().cloned().unwrap_or_default();
        let filtered_comps: Vec<Value> = all_comps
            .into_iter()
            .filter(|c| {
                let raw_name = c["name"].as_str().unwrap_or("");
                let obj = c["object"].as_str().unwrap_or("");
                let p_name = parent_item_name(obj).unwrap_or_default();
                keep(raw_name) || (!p_name.is_empty() && keep(&p_name))
            })
            .map(|c| {
                let obj = c["object"].as_str().unwrap_or("");
                let p_name = parent_item_name(obj);
                let raw_name = c["name"].as_str().unwrap_or("");
                let display_name = match p_name.as_deref() {
                    Some(pn)
                        if !pn.is_empty()
                            && (raw_name.is_empty()
                                || matches!(
                                    raw_name,
                                    "belt" | "chain" | "pallet" | "machine" | "stop"
                                )) =>
                    {
                        pn
                    }
                    _ => raw_name,
                };
                let st = station_stats(obj);
                let oee = st
                    .and_then(|s| s.get("oee"))
                    .filter(|v| !v.is_null())
                    .or_else(|| c["flow"].get("oee"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let busy = st
                    .and_then(|s| s.get("busy"))
                    .cloned()
                    .unwrap_or(Value::Null);
                json!({
                    "object": c["object"],
                    "name": display_name,
                    "raw_name": c["name"],
                    "item_name": p_name,
                    "kind": c["kind"],
                    "props": c["props"],
                    "next": c["flow"]["next"],
                    "rework": c["flow"]["rework"],
                    "made": c["flow"]["made"],
                    "busy": busy,
                    "oee": oee
                })
            })
            .collect();
        let total_comps = filtered_comps.len();

        let paused = pose["clock"]["paused"].as_bool().unwrap_or(false);
        let flow_on = f["on"].as_bool().unwrap_or(false);
        Ok(json!({
            "ok": true,
            "has_scene": all["has_scene"],
            "project": project,
            "flow": {
                "running": flow_on && !paused,
                "paused": flow_on && paused,
                "speed": pose["clock"]["speed"],
                "elapsed_s": f["elapsed"],
                "parts_out": f["sunk"],
                "scrapped": f["scrapped"],
                "per_hour": f["per_hour"],
                "wip": f["wip"],
                "lead_mean_s": f["lead_mean"],
                "products": f["products"],
                "problem": f["problem"],
                "bottleneck": bottleneck
            },
            "contacts_count": contacts.as_array().map_or(0, Vec::len),
            "items_total": total_items,
            "items": filtered_items.into_iter().take(LIMIT).collect::<Vec<_>>(),
            "components_total": total_comps,
            "components": filtered_comps.into_iter().take(LIMIT).collect::<Vec<_>>()
        }))
    }

    fn tool_list_templates(&self, group_contains: Option<&str>) -> Result<Value, String> {
        let lib = self.client.get_json("/api/v1/state/library")?;
        let want = group_contains.unwrap_or("").to_ascii_lowercase();
        let templates: Vec<Value> = lib["templates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| {
                if want.is_empty() {
                    return true;
                }
                let hay = format!(
                    "{} {} {}",
                    t["group"].as_str().unwrap_or(""),
                    t["name"].as_str().unwrap_or(""),
                    t["key"].as_str().unwrap_or("")
                )
                .to_ascii_lowercase();
                hay.contains(&want)
            })
            .map(|t| {
                json!({
                    "key": t["key"],
                    "name": t["name"],
                    "group": t["group"],
                    "params": t["params"]
                })
            })
            .collect();
        Ok(json!({ "ok": true, "templates": templates }))
    }

    fn find_item(&self, query: &str) -> Result<Value, String> {
        let lib = self.client.get_json("/api/v1/state/library")?;
        find_item_in(&lib, query)
    }

    fn resolve_component_or_item_object(&self, query: &str) -> Result<String, String> {
        let cell = self.client.get_json("/api/v1/state/cell").ok();
        let lib = self.client.get_json("/api/v1/state/library").ok();
        if let Some(ref c_val) = cell {
            if let Ok(c) = find_component_in(c_val, lib.as_ref(), query) {
                if let Some(obj) = c["object"].as_str() {
                    return Ok(obj.to_string());
                }
            }
        }
        if let Some(ref l_val) = lib {
            if let Ok(item) = find_item_in(l_val, query) {
                if let Some(root) = item["root"].as_str() {
                    return Ok(root.to_string());
                }
            }
        }
        if query.trim().parse::<u64>().is_ok() {
            return Ok(query.trim().to_string());
        }
        Err(format!("component or item not found: {query:?}"))
    }
}

fn find_item_in(lib: &Value, query: &str) -> Result<Value, String> {
    let items = lib["items"]
        .as_array()
        .ok_or("no library items available")?;
    let q = query.trim();
    let q_num = q.parse::<u64>().ok();
    items
        .iter()
        .find(|i| {
            q_num.is_some_and(|n| i["id"].as_u64() == Some(n))
                || i["name"].as_str() == Some(q)
                || i["root"].as_str() == Some(q)
        })
        .or_else(|| {
            let ql = q.to_ascii_lowercase();
            items.iter().find(|i| {
                i["name"]
                    .as_str()
                    .is_some_and(|n| n.to_ascii_lowercase() == ql)
            })
        })
        .cloned()
        .ok_or_else(|| format!("equipment item not found: {query:?}"))
}

fn find_component_in(cell: &Value, lib: Option<&Value>, query: &str) -> Result<Value, String> {
    let comps = cell["components"]
        .as_array()
        .ok_or("no cell components available")?;
    let q = query.trim();
    if let Some(found) = comps.iter().find(|c| {
        c["object"].as_str() == Some(q)
            || c["name"].as_str() == Some(q)
            || c["host"].as_str() == Some(q)
    }) {
        return Ok(found.clone());
    }
    let ql = q.to_ascii_lowercase();
    if let Some(found) = comps.iter().find(|c| {
        c["name"]
            .as_str()
            .is_some_and(|n| n.to_ascii_lowercase() == ql)
    }) {
        return Ok(found.clone());
    }
    // Fall back to resolving by parent library item (`uid_under_item_root`),
    // which locates child-roled components such as a conveyor's `"belt"`, a station's
    // `"pallet"`, or a machine's `"machine"` body by the equipment's display name.
    if let Some(lib) = lib {
        if let Ok(item) = find_item_in(lib, q) {
            if let Some(root) = item["root"].as_str().and_then(|r| r.parse::<u64>().ok()) {
                if let Some(sub) = comps.iter().find(|c| {
                    c["object"]
                        .as_str()
                        .and_then(|o| o.parse::<u64>().ok())
                        .is_some_and(|u| uid_under_item_root(u, root))
                }) {
                    return Ok(sub.clone());
                }
            }
        }
    }
    Err(format!("flow component not found: {query:?}"))
}

fn req_str<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing required string '{key}'"))
}

fn req_f64(v: &Value, key: &str) -> Result<f64, String> {
    v.get(key)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("missing required number '{key}'"))
}

fn obj_arg(v: Option<&Value>) -> Result<Value, String> {
    match v {
        None | Some(Value::Null) => Ok(json!({})),
        Some(Value::Object(m)) => Ok(Value::Object(m.clone())),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(json!({})),
        Some(Value::String(s)) => {
            let parsed: Value =
                serde_json::from_str(s).map_err(|e| format!("invalid JSON object string: {e}"))?;
            if parsed.is_object() {
                Ok(parsed)
            } else {
                Err("expected a JSON object".into())
            }
        }
        Some(_) => Err("expected a JSON object".into()),
    }
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
}

fn resource_defs() -> Value {
    json!([
        {
            "uri": "kynex://health",
            "name": "KYNEX Health",
            "description": "Server version, connection status, and whether a scene is loaded.",
            "mimeType": "application/json"
        },
        {
            "uri": "kynex://state/cell",
            "name": "Cell & Process Flow State",
            "description": "Flow components, routing, rework links, parts, and KPI summary.",
            "mimeType": "application/json"
        },
        {
            "uri": "kynex://state/library",
            "name": "Equipment Library & Placed Items",
            "description": "Available templates and currently placed equipment items.",
            "mimeType": "application/json"
        },
        {
            "uri": "kynex://state/timeline",
            "name": "Simulation Timeline & Utilization",
            "description": "Per-machine activity spans, utilization shares, and bottleneck stats.",
            "mimeType": "application/json"
        },
        {
            "uri": "kynex://state/contacts",
            "name": "Live Collision Contacts",
            "description": "Current robot link and held-workpiece collision contacts.",
            "mimeType": "application/json"
        },
        {
            "uri": "kynex://state/programs",
            "name": "Robot Programs",
            "description": "Robot routines, waypoints, actions, and estimated cycle times.",
            "mimeType": "application/json"
        },
        {
            "uri": "kynex://state/scenarios",
            "name": "Saved Scenarios & Comparisons",
            "description": "Saved simulation scenarios and comparison/DOE results.",
            "mimeType": "application/json"
        }
    ])
}

fn tool_defs() -> Value {
    json!([
        {
            "name": "kynex_health",
            "description": "Check whether KYNEX is running and reachable, returning version, scene flag, and status.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_state",
            "description": "Read the current KYNEX project, process-flow KPIs (parts out, per hour, WIP, bottleneck), collision count, placed equipment items, and flow components.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name_contains": { "type": "string", "description": "Optional substring filter on item/component names." }
                }
            }
        },
        {
            "name": "list_templates",
            "description": "List available equipment templates from the KYNEX library with their keys, groups, and parameters.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "group_contains": { "type": "string", "description": "Optional filter matching group, name, or key." }
                }
            }
        },
        {
            "name": "place_equipment",
            "description": "Place a library equipment template at (x, y, z) in metres with yaw_deg rotation.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "template": { "type": "string", "description": "Template key from list_templates." },
                    "name": { "type": "string", "description": "Optional custom name for the placed item." },
                    "x": { "type": "number", "description": "X coordinate in metres." },
                    "y": { "type": "number", "description": "Y coordinate in metres." },
                    "z": { "type": "number", "description": "Z coordinate in metres (default 0)." },
                    "yaw_deg": { "type": "number", "description": "Rotation around Z in degrees (default 0)." },
                    "params": { "type": "object", "description": "Optional template parameter overrides." }
                },
                "required": ["template", "x", "y"]
            }
        },
        {
            "name": "move_equipment",
            "description": "Move or rotate an existing equipment item by name or id. Omitted coordinates remain unchanged.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "item": { "type": "string", "description": "Equipment item name, numeric id, or root object id." },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "z": { "type": "number" },
                    "yaw_deg": { "type": "number" }
                },
                "required": ["item"]
            }
        },
        {
            "name": "set_equipment_params",
            "description": "Update template parameters (dimensions, levels, etc.) of a placed equipment item.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "item": { "type": "string", "description": "Equipment item name or id." },
                    "params": { "type": "object", "description": "Parameter key/value pairs to update." }
                },
                "required": ["item", "params"]
            }
        },
        {
            "name": "remove_equipment",
            "description": "Remove an equipment item from the scene by name or id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "item": { "type": "string", "description": "Equipment item name or id." }
                },
                "required": ["item"]
            }
        },
        {
            "name": "set_flow_role",
            "description": "Set a component's process-flow role (source, station, buffer, sink, conveyor, operator, amr, etc.) and properties (feed, cycle, capacity, carrier, rule, scrap, setup, mtbf, mttr, speed).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "component": { "type": "string", "description": "Component name, item name, or object id." },
                    "kind": { "type": "string", "description": "Role kind (source, station, buffer, sink, conveyor, etc.)." },
                    "props": { "type": "object", "description": "Optional role properties object." }
                },
                "required": ["component", "kind"]
            }
        },
        {
            "name": "link_flow",
            "description": "Connect a flow component to one or more downstream components.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "from": { "type": "string", "description": "Upstream component name or object id." },
                    "to": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Downstream component names or object ids."
                    },
                    "mode": { "type": "string", "enum": ["set", "add"], "description": "Replace existing links ('set', default) or append ('add')." }
                },
                "required": ["from", "to"]
            }
        },
        {
            "name": "set_rework_route",
            "description": "Set or clear a station's rework/reject destination for scrapped parts (empty target restores destroy-on-scrap).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "station": { "type": "string", "description": "Station name or object id." },
                    "target": { "type": "string", "description": "Target rework station, buffer, or sink name/id; omit or empty to clear." }
                },
                "required": ["station"]
            }
        },
        {
            "name": "run_flow",
            "description": "Control process-flow simulation execution: start, pause, resume, stop, or reset.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["start", "pause", "resume", "stop", "reset"] }
                },
                "required": ["action"]
            }
        },
        {
            "name": "set_speed",
            "description": "Set the simulation clock speed multiplier (e.g. 1, 10, 50, 100).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "speed": { "type": "number", "description": "Speed multiplier." }
                },
                "required": ["speed"]
            }
        },
        {
            "name": "get_contacts",
            "description": "Return current robot link and held-workpiece collision contacts in the scene.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_timeline",
            "description": "Return the simulation timeline with per-equipment utilization shares and bottleneck figures.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "compare_scenarios",
            "description": "Optionally save the current configuration as a scenario, run comparison across saved scenarios, and return scenario state.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "save_name": { "type": "string", "description": "Optional name to snapshot the current configuration before comparing." },
                    "run": { "type": "boolean", "description": "Whether to start comparing saved scenarios (default true)." },
                    "hours": { "type": "number", "description": "Simulation duration per scenario in hours (default 1)." },
                    "reps": { "type": "integer", "description": "Replications per scenario for 95% CI (default 1; use 5 or more to tell scenarios apart)." },
                    "precision_percent": { "type": "number", "description": "Instead of a fixed number of replications: repeat until parts per hour is known to within this many percent (e.g. 2)." }
                }
            }
        },
        {
            "name": "run_study",
            "description": "Study the current configuration by running it many times. warmup: how long it takes to settle and how long to run. sensitivity: improve each setting a little, one at a time, ranked by the gain in parts per hour. optimize: the best of several settings together. Waits up to 50 s; if not finished, call again with study \"result\". Nothing in the project changes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "study": { "type": "string", "enum": ["warmup", "sensitivity", "optimize", "result", "stop"] },
                    "hours": { "type": "number", "description": "Simulated hours per run (default 1)." },
                    "reps": { "type": "integer", "description": "Runs of each configuration (default 5)." },
                    "by_percent": { "type": "number", "description": "sensitivity: how much to improve each setting (default 10)." },
                    "vary": {
                        "type": "array",
                        "description": "optimize: the settings to change, each over a range, in the units get_state shows (seconds, counts).",
                        "items": {
                            "type": "object",
                            "properties": {
                                "component": { "type": "string", "description": "Component name or object id." },
                                "prop": { "type": "string", "description": "e.g. cycle, capacity, mtbf, feed, speed." },
                                "from": { "type": "number" },
                                "to": { "type": "number" },
                                "step": { "type": "number" }
                            },
                            "required": ["component", "prop", "from", "to", "step"]
                        }
                    },
                    "goal": { "type": "string", "enum": ["rate", "cost", "lead"], "description": "optimize: most parts per hour (default), lowest cost per part, or shortest lead time." },
                    "least_rate": { "type": "number", "description": "optimize: parts per hour it must reach (default none)." },
                    "tries": { "type": "integer", "description": "optimize: the most combinations to run (default 60)." }
                },
                "required": ["study"]
            }
        },
        {
            "name": "fit_times",
            "description": "Find which distribution measured times (seconds) fit best. Returns fits, best first, each with dist (the number for the `dist` prop), mean (for `cycle` or `feed`), spread (for `spread`) and whether it fits well (`good`). Changes nothing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "times": { "type": "array", "items": { "type": "number" }, "description": "At least 5 measured times in seconds." }
                },
                "required": ["times"]
            }
        },
        {
            "name": "kynex_op",
            "description": "Send a raw KYNEX JSON op to POST /api/v1/op (for advanced operations like flow_products, flow_orders, amr_lane, flow_settings). Sensitive ops (PLC/AI keys/share/project) are blocked unless --allow-unsafe is enabled.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "request": { "type": "object", "description": "JSON op payload containing an 'op' field." }
                },
                "required": ["request"]
            }
        }
    ])
}

/// Runs the MCP server over a newline-delimited JSON-RPC 2.0 stdio transport.
fn serve_stdio<R: BufRead, W: Write>(
    server: &McpServer,
    mut reader: R,
    mut writer: W,
) -> Result<(), String> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("stdin read error: {e}"))?;
        if n == 0 {
            return Ok(());
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(trimmed) {
            Ok(msg) => server.handle(&msg),
            Err(e) => Some(rpc_error(Value::Null, -32700, &format!("Parse error: {e}"))),
        };
        if let Some(resp) = reply {
            let encoded = serde_json::to_string(&resp).map_err(|e| e.to_string())?;
            writer
                .write_all(encoded.as_bytes())
                .and_then(|()| writer.write_all(b"\n"))
                .and_then(|()| writer.flush())
                .map_err(|e| format!("stdout write error: {e}"))?;
        }
    }
}

fn mcp_host_allowed(host: Option<&str>) -> bool {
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
        return tail.is_empty()
            || tail
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .is_some_and(|p| p > 0);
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

fn mcp_origin_allowed(origin: Option<&str>) -> bool {
    let Some(origin) = origin.map(str::trim).filter(|o| !o.is_empty()) else {
        // Non-browser MCP clients (Claude Desktop, Cursor, curl) omit Origin.
        return true;
    };
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"));
    let Some(rest) = rest else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    mcp_host_allowed(Some(authority))
}

fn read_chunked_stream<R: BufRead>(reader: &mut R, limit: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated chunked body",
            ));
        }
        let size_str = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_str, 16)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid chunk size"))?;
        if size == 0 {
            let mut trailer = String::new();
            let _ = reader.read_line(&mut trailer);
            break;
        }
        if out.len().saturating_add(size) > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "chunked payload exceeds limit",
            ));
        }
        let start = out.len();
        out.resize(start + size, 0);
        reader.read_exact(&mut out[start..])?;
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf)?;
    }
    Ok(out)
}

/// Runs a minimal Streamable HTTP MCP endpoint (`POST /mcp`) on `addr`.
fn serve_http(server: &McpServer, addr: &str) -> Result<(), String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    const MAX_MCP_CONNS: usize = 16;
    let listener =
        TcpListener::bind(addr).map_err(|e| format!("cannot bind MCP HTTP on {addr}: {e}"))?;
    eprintln!(
        "KYNEX MCP HTTP: http://{}/mcp",
        listener.local_addr().map_err(|e| e.to_string())?
    );
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming().flatten() {
        let mut n = active.load(Ordering::Acquire);
        let acquired = loop {
            if n >= MAX_MCP_CONNS {
                break false;
            }
            match active.compare_exchange_weak(n, n + 1, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => break true,
                Err(cur) => n = cur,
            }
        };
        if !acquired {
            drop(stream);
            continue;
        }
        let srv = server.clone();
        let active_done = active.clone();
        if std::thread::Builder::new()
            .name("kynex-mcp-http".into())
            .spawn(move || {
                let _ = handle_http_conn(&srv, stream);
                active_done.fetch_sub(1, Ordering::AcqRel);
            })
            .is_err()
        {
            active.fetch_sub(1, Ordering::AcqRel);
        }
    }
    Ok(())
}

fn handle_http_conn(server: &McpServer, mut stream: TcpStream) -> io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    let mut length = 0usize;
    let mut chunked = false;
    let mut json_content = false;
    let mut host: Option<String> = None;
    let mut origin: Option<String> = None;
    let mut head_done = false;
    {
        let mut head = (&mut reader).take(16 * 1024);
        if head.read_line(&mut request_line)? == 0 {
            return Ok(());
        }
        if request_line.ends_with('\n') {
            loop {
                let mut h = String::new();
                let n = head.read_line(&mut h)?;
                if n == 0 {
                    break;
                }
                if h == "\r\n" || h == "\n" {
                    head_done = true;
                    break;
                }
                if let Some((k, v)) = h.split_once(':') {
                    let k = k.trim();
                    let v = v.trim();
                    if k.eq_ignore_ascii_case("content-length") {
                        length = v.parse().unwrap_or(0);
                    } else if k.eq_ignore_ascii_case("transfer-encoding") {
                        chunked = v.to_ascii_lowercase().contains("chunked");
                    } else if k.eq_ignore_ascii_case("content-type") {
                        json_content = v.to_ascii_lowercase().starts_with("application/json");
                    } else if k.eq_ignore_ascii_case("host") {
                        host = Some(v.to_string());
                    } else if k.eq_ignore_ascii_case("origin") {
                        origin = Some(v.to_string());
                    }
                }
            }
        }
    }
    if !head_done {
        return write_http(
            &mut stream,
            "431 Request Header Fields Too Large",
            b"{\"error\":\"headers too large\"}",
        );
    }
    if !mcp_host_allowed(host.as_deref()) || !mcp_origin_allowed(origin.as_deref()) {
        return write_http(
            &mut stream,
            "403 Forbidden",
            b"{\"error\":\"forbidden host or origin\"}",
        );
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("").split('?').next().unwrap_or("");
    if path != "/mcp" {
        return write_http(&mut stream, "404 Not Found", b"{\"error\":\"not found\"}");
    }
    if method != "POST" {
        return write_http_with(
            &mut stream,
            "405 Method Not Allowed",
            "Allow: POST\r\n",
            b"{\"error\":\"POST /mcp only\"}",
        );
    }
    if !json_content {
        return write_http(
            &mut stream,
            "415 Unsupported Media Type",
            b"{\"error\":\"Content-Type must be application/json\"}",
        );
    }
    const MAX_MCP_REQ: usize = 2 * 1024 * 1024;
    let body = if chunked {
        match read_chunked_stream(&mut reader, MAX_MCP_REQ) {
            Ok(b) => b,
            Err(_) => {
                return write_http(
                    &mut stream,
                    "400 Bad Request",
                    b"{\"error\":\"invalid chunked request\"}",
                )
            }
        }
    } else {
        if length > MAX_MCP_REQ {
            return write_http(
                &mut stream,
                "413 Payload Too Large",
                b"{\"error\":\"too large\"}",
            );
        }
        let mut b = Vec::with_capacity(length.min(65536));
        (&mut reader).take(length as u64).read_to_end(&mut b)?;
        if b.len() != length {
            return write_http(
                &mut stream,
                "400 Bad Request",
                b"{\"error\":\"incomplete body\"}",
            );
        }
        b
    };
    let reply = match serde_json::from_slice::<Value>(&body) {
        Ok(msg) => server.handle(&msg),
        Err(e) => Some(rpc_error(Value::Null, -32700, &format!("Parse error: {e}"))),
    };
    match reply {
        Some(resp) => {
            let encoded = serde_json::to_vec(&resp).unwrap_or_default();
            write_http(&mut stream, "200 OK", &encoded)
        }
        None => write_http(&mut stream, "202 Accepted", b""),
    }
}

fn write_http(stream: &mut TcpStream, status: &str, body: &[u8]) -> io::Result<()> {
    write_http_with(stream, status, "", body)
}

fn write_http_with(
    stream: &mut TcpStream,
    status: &str,
    extra: &str,
    body: &[u8],
) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::thread;

    use kynex_view::Server as ViewServer;

    use super::*;

    fn mock_kynex() -> (ViewServer, String) {
        let view = ViewServer::start("127.0.0.1:0").unwrap();
        let url = format!("http://{}", view.addr());
        let conv_root: u64 = crate::library::EQUIPMENT + 2 * crate::library::PER_ITEM;
        let conv_belt: u64 = conv_root + 1;
        view.state(
            "cell",
            &json!({
                "flow": {
                    "on": true,
                    "sunk": 42,
                    "per_hour": 120.5,
                    "wip": 3,
                    "stations": [
                        { "object": "20", "name": "Press A", "busy": 0.85, "blocked": 0.05, "oee": 0.81 }
                    ]
                },
                "components": [
                    { "object": "10", "name": "Source 1", "kind": "source", "props": {"feed": 5.0}, "flow": {"next": ["20"], "made": 45} },
                    { "object": "20", "name": "Press A", "kind": "station", "props": {"cycle": 4.0}, "flow": {"next": [conv_belt.to_string()], "rework": null, "made": 42} },
                    { "object": conv_belt.to_string(), "name": "belt", "kind": "conveyor", "props": {"speed": 0.4}, "flow": {"next": ["30"], "made": 42} },
                    { "object": "30", "name": "Sink 1", "kind": "sink", "props": {}, "flow": {"next": [], "made": 42} },
                    { "object": "40", "name": "Rework B", "kind": "station", "props": {"cycle": 6.0}, "flow": {"next": ["30"], "made": 0} }
                ]
            })
            .to_string(),
        );
        view.state(
            "library",
            &json!({
                "templates": [
                    { "key": "conveyor", "name": "컨베이어", "group": "물류", "params": [{"key": "length", "default": 2.0}] },
                    { "key": "ur10e", "name": "UR10e", "group": "로봇", "params": [] }
                ],
                "items": [
                    { "id": 1, "name": "Press A", "template": "press", "root": "20", "at": [2.0, 0.0, 0.0], "yaw": 0.0, "params": {} },
                    { "id": 2, "name": "컨베이어 1", "template": "conveyor", "root": conv_root.to_string(), "at": [3.5, 0.0, 0.0], "yaw": 0.0, "params": {} }
                ]
            })
            .to_string(),
        );
        view.state("contacts", "[]");
        view.state(
            "pose",
            &json!({ "clock": { "speed": 10.0, "paused": false } }).to_string(),
        );
        view.state("project", &json!({ "name": "demo" }).to_string());
        view.state(
            "timeline",
            &json!({ "elapsed": 120.0, "lanes": [] }).to_string(),
        );
        view.state(
            "scenarios",
            &json!({ "scenarios": [], "compared": [] }).to_string(),
        );

        let rx = view.robot_requests();
        thread::spawn(move || {
            while let Ok(req) = rx.recv() {
                let v: Value = serde_json::from_str(&req.body).unwrap_or_default();
                let op = v["op"].as_str().unwrap_or("");
                let reply = match op {
                    "place" => {
                        json!({ "ok": true, "item": 99, "root": "999", "name": "컨베이어 2" })
                    }
                    "rename" | "flow_rework" | "flow_next" | "flow" | "speed" => {
                        json!({ "ok": true, "echo": v })
                    }
                    _ => json!({ "ok": true, "op": op }),
                };
                let _ = req.reply.send(reply.to_string());
            }
        });
        (view, url)
    }

    #[test]
    fn mcp_stdio_initialize_resources_tools_and_safety_guard() {
        let (_view, url) = mock_kynex();
        let server = McpServer {
            client: Client::new(&url, None).unwrap(),
            allow_unsafe: false,
        };

        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"resources/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"kynex://state/cell"}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"get_state","arguments":{"name_contains":"Press"}}}),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"list_templates","arguments":{"group_contains":"로봇"}}}),
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"set_rework_route","arguments":{"station":"Press A","target":"Rework B"}}}),
            json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"kynex_op","arguments":{"request":{"op":"plc_link","on":true}}}}),
            json!({"jsonrpc":"2.0","id":9,"method":"unknown/method"}),
            json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"link_flow","arguments":{"from":"컨베이어 1","to":["Sink 1"]}}}),
            json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"kynex_op","arguments":{"request":{"op":"add","step":{"type":"signal_set","signal":1,"value":1}}}}}),
        ]
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
            + "\n";

        let mut out = Vec::new();
        serve_stdio(&server, Cursor::new(input.as_bytes()), &mut out).unwrap();
        let responses: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();

        // 12 requests minus 1 notification = 11 responses.
        assert_eq!(responses.len(), 11, "{responses:?}");
        assert_eq!(responses[0]["result"]["serverInfo"]["name"], "kynex");
        assert_eq!(responses[0]["result"]["protocolVersion"], "2025-03-26");
        assert!(
            responses[1]["result"]["resources"]
                .as_array()
                .unwrap()
                .len()
                >= 6
        );
        let cell_text = responses[2]["result"]["contents"][0]["text"]
            .as_str()
            .unwrap();
        assert!(cell_text.contains("Press A"), "{cell_text}");
        assert_eq!(
            responses[3]["result"]["tools"].as_array().unwrap().len(),
            18
        );

        let state_payload: Value = serde_json::from_str(
            responses[4]["result"]["content"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(state_payload["flow"]["parts_out"], 42);
        assert_eq!(state_payload["flow"]["bottleneck"]["name"], "Press A");
        assert_eq!(state_payload["items"].as_array().unwrap().len(), 1);
        assert_eq!(state_payload["components"].as_array().unwrap().len(), 1);
        assert_eq!(state_payload["components"][0]["oee"], 0.81);

        let tpl_payload: Value = serde_json::from_str(
            responses[5]["result"]["content"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(tpl_payload["templates"].as_array().unwrap().len(), 1);
        assert_eq!(tpl_payload["templates"][0]["key"], "ur10e");

        let rework_payload: Value = serde_json::from_str(
            responses[6]["result"]["content"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(rework_payload["ok"], true);
        assert_eq!(rework_payload["echo"]["op"], "flow_rework");
        assert_eq!(rework_payload["echo"]["object"], "20");
        assert_eq!(rework_payload["echo"]["target"], "40");

        // Blocked sensitive op refused when allow_unsafe == false.
        assert_eq!(responses[7]["result"]["isError"], true);
        assert!(responses[7]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("blocked"));

        // Unknown JSON-RPC method returns -32601.
        assert_eq!(responses[8]["error"]["code"], -32601);

        // Conveyor parent item name resolves to its child `"belt"` flow object!
        let conv_payload: Value = serde_json::from_str(
            responses[9]["result"]["content"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(conv_payload["ok"], true);
        assert_eq!(
            conv_payload["echo"]["object"],
            (crate::library::EQUIPMENT + 2 * crate::library::PER_ITEM + 1).to_string()
        );

        // PLC signal step injection blocked when allow_unsafe == false.
        assert_eq!(responses[10]["result"]["isError"], true);
    }

    #[test]
    fn mcp_streamable_http_endpoint_handles_rpc_notifications_and_csrf_guards() {
        let (_view, url) = mock_kynex();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mcp_addr = listener.local_addr().unwrap();
        let server = McpServer {
            client: Client::new(&url, None).unwrap(),
            allow_unsafe: false,
        };
        let srv_thread = thread::spawn(move || {
            for _ in 0..5 {
                if let Ok((conn, _)) = listener.accept() {
                    let _ = handle_http_conn(&server, conn);
                }
            }
        });

        let raw_req = |req: &str| -> String {
            let mut s = TcpStream::connect(mcp_addr).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut raw = String::new();
            s.read_to_string(&mut raw).unwrap();
            raw
        };

        let post_mcp = |body: &str| -> String {
            raw_req(&format!(
                "POST /mcp HTTP/1.1\r\nHost: {mcp_addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ))
        };

        let resp = post_mcp(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"kynex_health","arguments":{}}}"#,
        );
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
        assert!(
            resp.contains("\"api\": \"v1\"") || resp.contains("\\\"api\\\": \\\"v1\\\""),
            "{resp}"
        );

        let notif = post_mcp(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        assert!(notif.starts_with("HTTP/1.1 202 Accepted"), "{notif}");

        // GET /mcp returns 405 Method Not Allowed per MCP Streamable HTTP spec.
        let get_resp = raw_req(&format!("GET /mcp HTTP/1.1\r\nHost: {mcp_addr}\r\n\r\n"));
        assert!(
            get_resp.starts_with("HTTP/1.1 405 Method Not Allowed"),
            "{get_resp}"
        );

        // Cross-origin Origin rejected with 403 Forbidden.
        let csrf_origin = raw_req(&format!(
            "POST /mcp HTTP/1.1\r\nHost: {mcp_addr}\r\nOrigin: https://evil.example\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"
        ));
        assert!(
            csrf_origin.starts_with("HTTP/1.1 403 Forbidden"),
            "{csrf_origin}"
        );

        // Non-JSON Content-Type rejected with 415 Unsupported Media Type.
        let csrf_form = raw_req(&format!(
            "POST /mcp HTTP/1.1\r\nHost: {mcp_addr}\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\n{{}}"
        ));
        assert!(
            csrf_form.starts_with("HTTP/1.1 415 Unsupported Media Type"),
            "{csrf_form}"
        );

        srv_thread.join().unwrap();
    }
}
