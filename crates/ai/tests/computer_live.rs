//! 真电脑上跑一遍 `computer` 的请求和解析（要网络，默认不跑）：地址和 Key 只从环境变量读，不写进任何文件。
//! `AGENT_SANDBOX_URL=https://… AGENT_SANDBOX_TOKEN=… cargo test --release -p fdl_ai --test computer_live -- --ignored`
//! 请求用 curl 发（`fdl_ai` 不带网络），Key 经标准输入交给 curl，不出现在命令行上。
use std::io::Write;
use std::process::{Command, Stdio};

use fdl_ai::computer::{self, Config, Request};
use fdl_ai::run::Call;

fn send(r: &Request) -> (u16, Vec<u8>) {
    let dir = std::env::temp_dir().join(format!("fdl-ai-computer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (body, out) = (dir.join("body"), dir.join("out"));
    std::fs::write(&body, &r.body).unwrap();
    let mut c = Command::new("curl");
    c.args(["-sS", "--max-time", "120", "-X", r.method, "-H", "@-", "-o"]).arg(&out).args(["-w", "%{http_code}"]);
    if !r.body.is_empty() { c.arg("--data-binary").arg(format!("@{}", body.display())); }
    let mut child = c.arg(&r.url).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let headers: String = r.headers.iter().map(|(k, v)| format!("{k}: {v}\n")).collect();
    child.stdin.take().unwrap().write_all(headers.as_bytes()).unwrap();
    let done = child.wait_with_output().unwrap();
    let status = String::from_utf8_lossy(&done.stdout).trim().parse().unwrap_or(0);
    let got = std::fs::read(&out).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    (status, got)
}

fn run(cfg: &Config, dir: &str, name: &str, args: serde_json::Value) -> String {
    let call = Call { id: "c".into(), name: name.into(), args: args.to_string() };
    let r = computer::request(cfg, dir, &call).unwrap();
    let (status, body) = send(&r);
    computer::finish(&call, status, &body)
}

#[test]
#[ignore]
fn real_sandbox() {
    let (Ok(url), Ok(key)) = (std::env::var("AGENT_SANDBOX_URL"), std::env::var("AGENT_SANDBOX_TOKEN")) else { panic!("要 AGENT_SANDBOX_URL 和 AGENT_SANDBOX_TOKEN") };
    let cfg = Config { url, key };
    let dir = computer::workdir(&format!("live-test-{}", std::process::id()));
    let out = run(&cfg, &dir, "computer_exec", serde_json::json!({ "command": "pwd; echo oops >&2; exit 2" }));
    assert_eq!(out, format!("退出码 2\n[stdout]\n{dir}\n[stderr]\noops\n"));
    assert!(run(&cfg, &dir, "computer_write_file", serde_json::json!({ "path": "sub/笔记 1.txt", "content": "你好\n" })).starts_with("写好了"));
    assert_eq!(run(&cfg, &dir, "computer_read_file", serde_json::json!({ "path": "sub/笔记 1.txt" })), "你好\n");
    assert!(run(&cfg, &dir, "computer_read_file", serde_json::json!({ "path": "nope.txt" })).starts_with("错误：电脑回了 404"));
    assert!(run(&Config { key: "wrong".into(), ..cfg.clone() }, &dir, "computer_exec", serde_json::json!({ "command": "true" })).contains("Key 不对"));
    assert!(run(&cfg, &dir, "computer_exec", serde_json::json!({ "command": format!("rm -rf {dir}") })).starts_with("退出码 0"));
}
