//! 助手自己的电脑：一台远程 Linux 沙箱（envd），有终端和文件系统。这里不做网络（sans-IO）：
//! `request` 把一次工具调用变成要发的 HTTP 请求，宿主发出去，`finish` 把回来的状态码和正文变成给模型看的文字。
//!
//! 三样工具，都在延迟加载的 `computer` 组里（`run::deferred`），只在配了电脑（`Shelf::computer`）时出现：
//! - `computer_exec`：`/bin/sh -c` 跑一条命令，回 stdout、stderr 和退出码（`POST /process.Process/Start`，Connect 流式：
//!   每帧 1 字节标志 + 4 字节大端长度 + JSON，标志带 2 的是收尾帧）；
//! - `computer_read_file`：读一个文件（`GET /files?path=`）；
//! - `computer_write_file`：写一个文件，已有就盖掉（`POST /files?path=`，multipart 的 `file` 字段）。
//!
//! 沙箱是一台常驻的，所以每段对话一个自己的工作目录（`workdir`：`/workspace/margin/<对话标识>`），命令在那里跑，相对路径也照它算；
//! 绝对路径照写。结果太长取头尾（`OUTPUT`）。每个请求都带 `X-Access-Token`（`Config::key`，宿主从钥匙串读，这里不存）。
use serde_json::{Value, json};

use crate::run::{Call, clip, ends};

/// 电脑在哪、用什么 Key。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config { pub url: String, pub key: String }

/// 要发的请求。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request { pub method: &'static str, pub url: String, pub headers: Vec<(String, String)>, pub body: Vec<u8> }

pub const NAMES: [&str; 3] = ["computer_exec", "computer_read_file", "computer_write_file"];
pub fn is_computer(name: &str) -> bool { NAMES.contains(&name) }
/// 交回模型的输出最多几个字（取头尾）。
pub const OUTPUT: usize = 8000;
/// 一次最多写多大（envd 一次请求 64 MiB，留些给表单）。
pub const WRITE: usize = 32 << 20;
const BOUNDARY: &str = "----margin-computer-boundary";

/// 这段对话在电脑上的工作目录。
pub fn workdir(chat: &str) -> String {
    let id: String = chat.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
    format!("/workspace/margin/{}", if id.is_empty() { "default" } else { &id })
}

pub fn defs() -> Value {
    let f = |name: &str, desc: &str, params: Value| json!({ "type": "function", "function": { "name": name, "description": desc, "parameters": params } });
    let s = |d: &str| json!({ "type": "string", "description": d });
    json!([
        f("computer_exec", "在你的电脑（远程 Linux 沙箱）上用 /bin/sh 跑一条命令，回 stdout、stderr 和退出码。工作目录是这段对话自己的文件夹。没有浏览器，也看不到用户的空间。",
            json!({ "type": "object", "properties": { "command": s("要跑的 shell 命令，如 python3 -c 'print(1+1)'") }, "required": ["command"] })),
        f("computer_read_file", "读你电脑上的一个文本文件。相对路径从这段对话的工作目录算。",
            json!({ "type": "object", "properties": { "path": s("文件路径") }, "required": ["path"] })),
        f("computer_write_file", "在你的电脑上写一个文件（已有就盖掉，没有的文件夹会建好）。相对路径从这段对话的工作目录算。",
            json!({ "type": "object", "properties": { "path": s("文件路径"), "content": s("文件内容") }, "required": ["path", "content"] })),
    ])
}

fn args(call: &Call) -> Value { serde_json::from_str(&call.args).unwrap_or(Value::Null) }
fn arg<'a>(a: &'a Value, k: &str) -> &'a str { a.get(k).and_then(Value::as_str).unwrap_or_default() }

/// 界面上这一步怎么写。
pub fn label(call: &Call) -> String {
    let a = args(call);
    match call.name.as_str() {
        "computer_exec" => format!("在电脑上运行 {}", clip(arg(&a, "command").lines().next().unwrap_or_default().trim(), 30)),
        "computer_read_file" => format!("读取电脑上的 {}", clip(arg(&a, "path").trim(), 30)),
        "computer_write_file" => format!("写入电脑上的 {}", clip(arg(&a, "path").trim(), 30)),
        other => other.to_owned(),
    }
}

/// 单引号包起来给 shell。
fn quote(s: &str) -> String { format!("'{}'", s.replace('\'', r"'\''")) }
/// 照工作目录把相对路径补全。
fn resolve(dir: &str, path: &str) -> String { if path.starts_with('/') { path.to_owned() } else { format!("{dir}/{}", path.trim_start_matches("./")) } }
/// 查询参数的百分号编码（不保留的字节都编）。
fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
fn connect(json: &Value) -> Vec<u8> {
    let body = json.to_string().into_bytes();
    let mut out = vec![0];
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(body);
    out
}

/// 一次调用要发的请求。参数不对是给模型看的错。
pub fn request(cfg: &Config, dir: &str, call: &Call) -> Result<Request, String> {
    let a = args(call);
    let base = cfg.url.trim().trim_end_matches('/');
    let key = ("X-Access-Token".to_owned(), cfg.key.clone());
    match call.name.as_str() {
        "computer_exec" => {
            let cmd = arg(&a, "command");
            if cmd.trim().is_empty() { return Err("没有给 command。".into()); }
            let script = format!("mkdir -p {d} && cd {d} && {cmd}", d = quote(dir));
            let body = connect(&json!({ "process": { "cmd": "/bin/sh", "args": ["-c", script], "cwd": "/workspace" }, "stdin": false }));
            Ok(Request { method: "POST", url: format!("{base}/process.Process/Start"), body,
                headers: vec![key, ("Content-Type".into(), "application/connect+json".into()), ("Connect-Protocol-Version".into(), "1".into())] })
        }
        "computer_read_file" => {
            let path = arg(&a, "path").trim();
            if path.is_empty() { return Err("没有给 path。".into()); }
            Ok(Request { method: "GET", url: format!("{base}/files?path={}", encode(&resolve(dir, path))), headers: vec![key], body: vec![] })
        }
        "computer_write_file" => {
            let path = arg(&a, "path").trim();
            if path.is_empty() { return Err("没有给 path。".into()); }
            let content = arg(&a, "content");
            if content.len() > WRITE { return Err(format!("内容太大了（{} 字节），一次最多写 {} MiB。", content.len(), WRITE >> 20)); }
            let name = path.rsplit('/').next().unwrap_or("file").replace(['"', '\r', '\n'], "_");
            let mut body = format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
            body.extend(content.as_bytes());
            body.extend(format!("\r\n--{BOUNDARY}--\r\n").into_bytes());
            Ok(Request { method: "POST", url: format!("{base}/files?path={}", encode(&resolve(dir, path))), body,
                headers: vec![key, ("Content-Type".into(), format!("multipart/form-data; boundary={BOUNDARY}"))] })
        }
        other => Err(format!("没有叫 {other} 的电脑工具。")),
    }
}

/// Base64（标准字母表，补位可有可无）。
fn base64(s: &str) -> Vec<u8> {
    let val = |c: u8| match c { b'A'..=b'Z' => Some(c - b'A'), b'a'..=b'z' => Some(c - b'a' + 26), b'0'..=b'9' => Some(c - b'0' + 52), b'+' | b'-' => Some(62), b'/' | b'_' => Some(63), _ => None };
    let (mut out, mut acc, mut bits) = (vec![], 0u32, 0);
    for v in s.bytes().filter_map(val) {
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8); }
    }
    out
}

/// 服务回的错误正文里的说法（`{"message": …}` 或原文）。
fn message(body: &[u8]) -> String {
    let raw = String::from_utf8_lossy(body);
    serde_json::from_slice::<Value>(body).ok().and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_owned)).unwrap_or_else(|| clip(raw.trim(), 300))
}

/// 回来的状态码和正文 → 给模型看的文字。`status` 为 0 是没连上（`body` 是原因）。
pub fn finish(call: &Call, status: u16, body: &[u8]) -> String {
    match status {
        0 => return format!("错误：连不上你的电脑（{}）。告诉用户电脑现在用不了。", String::from_utf8_lossy(body).trim()),
        401 | 403 => return "错误：电脑的 Key 不对或过期了，请用户在 设置 › 模型 › 电脑 里重新填。".into(),
        200 => {}
        s => return format!("错误：电脑回了 {s}：{}", message(body)),
    }
    let a = args(call);
    match call.name.as_str() {
        "computer_exec" => exec_output(body),
        "computer_read_file" => match std::str::from_utf8(body) {
            Ok("") => "这个文件是空的。".into(),
            Ok(t) => { let n = t.chars().count(); if n > OUTPUT { format!("（{n} 字，只给头尾）\n{}", ends(t, OUTPUT / 2, OUTPUT / 2)) } else { t.to_owned() } }
            Err(_) => format!("这是二进制文件（{} 字节），读不成文字；要看内容用 computer_exec（比如 xxd、file）。", body.len()),
        },
        "computer_write_file" => format!("写好了 {}（{} 字节）。", arg(&a, "path").trim(), arg(&a, "content").len()),
        other => format!("没有叫 {other} 的电脑工具。"),
    }
}

/// 读 Connect 流：拼出 stdout、stderr 和退出码。
fn exec_output(body: &[u8]) -> String {
    let (mut out, mut err, mut code, mut problem) = (vec![], vec![], None, None);
    let mut i = 0;
    while i + 5 <= body.len() {
        let flags = body[i];
        let n = u32::from_be_bytes([body[i + 1], body[i + 2], body[i + 3], body[i + 4]]) as usize;
        let Some(frame) = body.get(i + 5..i + 5 + n) else { break };
        i += 5 + n;
        let Ok(v) = serde_json::from_slice::<Value>(frame) else { continue };
        if flags & 2 != 0 {
            if let Some(e) = v.get("error") { problem = Some(e.get("message").and_then(Value::as_str).map_or_else(|| e.to_string(), str::to_owned)); }
            break;
        }
        let ev = &v["event"];
        if let Some(s) = ev["data"]["stdout"].as_str() { out.extend(base64(s)); }
        if let Some(s) = ev["data"]["stderr"].as_str() { err.extend(base64(s)); }
        if let Some(end) = ev.get("end") {
            if end["exited"].as_bool() == Some(true) { code = Some(end["exitCode"].as_i64().unwrap_or(0)); }
            else { problem = Some(end["error"].as_str().or(end["status"].as_str()).unwrap_or("命令被中止了").to_owned()); }
        }
    }
    let part = |b: &[u8]| { let t = String::from_utf8_lossy(b); ends(t.trim_end(), OUTPUT / 2, OUTPUT / 4) };
    let mut s = match (code, &problem) {
        (Some(c), _) => format!("退出码 {c}\n"),
        (None, Some(p)) => format!("错误：命令没跑完（{p}）\n"),
        (None, None) => "错误：没等到命令结束（可能超时了）\n".into(),
    };
    if !out.is_empty() { s += &format!("[stdout]\n{}\n", part(&out)); }
    if !err.is_empty() { s += &format!("[stderr]\n{}\n", part(&err)); }
    if out.is_empty() && err.is_empty() && code.is_some() { s += "（没有输出）\n"; }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: Value) -> Call { Call { id: "c".into(), name: name.into(), args: args.to_string() } }
    fn frame(flags: u8, v: Value) -> Vec<u8> { let mut f = connect(&v); f[0] = flags; f }

    #[test]
    fn exec_request_and_stream() {
        let cfg = Config { url: "https://box.test:8443/".into(), key: "k".into() };
        let r = request(&cfg, &workdir("chat/1"), &call("computer_exec", json!({ "command": "echo 'hi'" }))).unwrap();
        assert_eq!((r.method, r.url.as_str()), ("POST", "https://box.test:8443/process.Process/Start"));
        assert!(r.headers.contains(&("X-Access-Token".into(), "k".into())) && r.headers.contains(&("Connect-Protocol-Version".into(), "1".into())));
        let n = u32::from_be_bytes([r.body[1], r.body[2], r.body[3], r.body[4]]) as usize;
        assert_eq!((r.body[0], n), (0, r.body.len() - 5));
        let v: Value = serde_json::from_slice(&r.body[5..]).unwrap();
        assert_eq!(v["process"]["args"][1], "mkdir -p '/workspace/margin/chat1' && cd '/workspace/margin/chat1' && echo 'hi'");
        // 照 envd 实际回的样子。
        let mut body = frame(0, json!({ "event": { "start": { "pid": 59 } } }));
        body.extend(frame(0, json!({ "event": { "data": { "stdout": "aGkK" } } })));
        body.extend(frame(0, json!({ "event": { "data": { "stderr": "ZXJyCg==" } } })));
        body.extend(frame(0, json!({ "event": { "end": { "exitCode": 3, "exited": true, "status": "exit status 3" } } })));
        body.extend(frame(2, json!({})));
        let c = call("computer_exec", json!({ "command": "x" }));
        assert_eq!(finish(&c, 200, &body), "退出码 3\n[stdout]\nhi\n[stderr]\nerr\n");
        assert!(finish(&c, 401, b"").contains("Key 不对"));
        assert!(finish(&c, 0, b"timed out").starts_with("错误：连不上"));
        assert!(finish(&c, 200, &frame(2, json!({ "error": { "message": "boom" } }))).contains("boom"));
        assert!(request(&cfg, "/w", &call("computer_exec", json!({}))).is_err());
    }

    #[test]
    fn files_up_and_down() {
        let cfg = Config { url: "https://box.test".into(), key: "k".into() };
        let r = request(&cfg, "/workspace/margin/c", &call("computer_read_file", json!({ "path": "out/a b.txt" }))).unwrap();
        assert_eq!((r.method, r.url.as_str()), ("GET", "https://box.test/files?path=/workspace/margin/c/out/a%20b.txt"));
        let r = request(&cfg, "/workspace/margin/c", &call("computer_read_file", json!({ "path": "/etc/hosts" }))).unwrap();
        assert!(r.url.ends_with("path=/etc/hosts"));
        let w = call("computer_write_file", json!({ "path": "a.txt", "content": "你好" }));
        let r = request(&cfg, "/workspace/margin/c", &w).unwrap();
        let body = String::from_utf8(r.body).unwrap();
        assert!(body.contains("name=\"file\"; filename=\"a.txt\"") && body.contains("\r\n\r\n你好\r\n--") && r.headers[1].1.starts_with("multipart/form-data; boundary="));
        assert_eq!(finish(&w, 200, br#"[{"name":"a.txt"}]"#), "写好了 a.txt（6 字节）。");
        let rd = call("computer_read_file", json!({ "path": "a.txt" }));
        assert_eq!(finish(&rd, 200, "你好\n".as_bytes()), "你好\n");
        assert!(finish(&rd, 200, &[0xff, 0xfe, 0]).contains("二进制"));
        assert_eq!(finish(&rd, 404, br#"{"code":404,"message":"path '/x' does not exist"}"#), "错误：电脑回了 404：path '/x' does not exist");
        assert_eq!(base64("aGVsbG8gd29ybGQ="), b"hello world");
    }
}
