//! 工具的命名空间和延迟加载（`load_tools`）。工具分成几组：
//! - `space`：空间里的文档、文件夹、待办和最近删除（读的 `tools`、写的 `write`），总是给全；
//! - `files`：运行时文件（`read_file`、`edit_file`），总是给全；
//! - `memory`：回想（`memory_search`、往前翻这段对话的 `read_conversation`），延迟加载；
//! - `computer`：自己的电脑（远程沙箱），延迟加载；没配电脑的不出现（`Shelf::computer`）。
//!
//! 延迟加载的组在工具段里只列名字和一行说明，标 `[deferred: use load_tools to load full schema]`，`tools` 里没有它的定义；
//! 模型调 `load_tools(namespace)`，Agent 自己答（不交给宿主），下一轮起 `tools` 里就有这一组的完整定义。加载过的这次 run 一直在。
//! 没加载就直接调也照常做（定义宿主那头都有），不为这个卡住模型。
use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{Shelf, tools, write};

/// 一组工具：名字、一行说明（英文，进工具段）、有哪几样、是不是延迟加载。
pub struct Namespace { pub name: &'static str, pub about: &'static str, pub deferred: bool }

pub const LOAD: &str = "load_tools";
pub const MEMORY_TOOLS: [&str; 2] = ["memory_search", "read_conversation"];
pub const FILE_TOOLS: [&str; 2] = ["read_file", "edit_file"];

pub const SPACE: Namespace = Namespace { name: "space", about: "documents, folders, tasks, reminders and the trash in this space", deferred: false };
pub const FILES: Namespace = Namespace { name: "files", about: "your runtime files: read_file, edit_file", deferred: false };
pub const MEMORY: Namespace = Namespace { name: "memory", about: "memory_search: search MEMORY.md and your earlier conversations with the user; read_conversation: page back through this conversation's original turns", deferred: true };
pub const COMPUTER: Namespace = Namespace { name: "computer", about: "your computer, a remote Linux sandbox: computer_exec, computer_read_file, computer_write_file", deferred: true };

/// 这次有的几组（照顺序）；没配电脑没有 `computer`。
pub fn namespaces(shelf: &Shelf) -> Vec<Namespace> {
    let mut v = vec![SPACE, FILES, MEMORY];
    if shelf.computer { v.push(COMPUTER); }
    v
}

/// 一样工具在哪一组。
pub fn namespace_of(name: &str) -> &'static str {
    if MEMORY_TOOLS.contains(&name) { MEMORY.name } else if FILE_TOOLS.contains(&name) { FILES.name } else if crate::computer::is_computer(name) { COMPUTER.name } else { SPACE.name }
}

/// 所有工具的完整定义（读的、写的、电脑的），不管给不给。
fn all() -> Vec<Value> {
    let mut v = tools::defs().as_array().cloned().unwrap_or_default();
    v.extend(write::defs().as_array().cloned().unwrap_or_default());
    v.extend(crate::computer::defs().as_array().cloned().unwrap_or_default());
    v
}
fn name(def: &Value) -> &str { def["function"]["name"].as_str().unwrap_or_default() }

/// 这一轮给模型的工具：不延迟的几组、加载过的几组，还有延迟的没加载完时的 `load_tools`。
pub fn offered(shelf: &Shelf, loaded: &BTreeSet<String>) -> Value {
    let groups = namespaces(shelf);
    let on = |ns: &str| groups.iter().any(|g| g.name == ns && (!g.deferred || loaded.contains(ns)));
    let mut out: Vec<Value> = all().into_iter().filter(|d| on(namespace_of(name(d)))).collect();
    let left: Vec<&str> = groups.iter().filter(|g| g.deferred && !loaded.contains(g.name)).map(|g| g.name).collect();
    if !left.is_empty() {
        out.push(json!({ "type": "function", "function": { "name": LOAD,
            "description": "加载一组延迟加载的工具：下一轮起就能用这一组的完整定义。工具段里标了 [deferred] 的才要加载。",
            "parameters": { "type": "object", "properties": { "namespace": { "type": "string", "description": format!("哪一组：{}", left.join("、")) } }, "required": ["namespace"] } } }));
    }
    Value::Array(out)
}

/// 答一次 `load_tools`：记下加载了哪组，告诉模型里面有什么。
pub fn load(shelf: &Shelf, loaded: &mut BTreeSet<String>, args: &str) -> String {
    let a: Value = serde_json::from_str(args).unwrap_or(Value::Null);
    let want = a.get("namespace").and_then(Value::as_str).unwrap_or_default().trim().to_lowercase();
    let groups = namespaces(shelf);
    let Some(g) = groups.iter().find(|g| g.name == want) else {
        return format!("错误：没有叫「{want}」的一组。能加载的是 {}。", groups.iter().filter(|g| g.deferred).map(|g| g.name).collect::<Vec<_>>().join("、"));
    };
    if !g.deferred { return format!("「{}」一直在，不用加载，直接调用。", g.name); }
    let fresh = loaded.insert(g.name.to_owned());
    let lines: Vec<String> = all().iter().filter(|d| namespace_of(name(d)) == g.name)
        .map(|d| format!("- {}：{}", name(d), d["function"]["description"].as_str().unwrap_or_default())).collect();
    format!("{}「{}」：\n{}\n下一轮起工具列表里就有它们的完整定义，照常调用。", if fresh { "加载好了" } else { "已经加载过了" }, g.name, lines.join("\n"))
}

/// 工具段里列出的几组（英文）。
pub fn listing(shelf: &Shelf) -> String {
    namespaces(shelf).iter().map(|g| format!("- {}{}: {}\n", g.name, if g.deferred { " [deferred: use load_tools to load full schema]" } else { "" }, g.about)).collect()
}
