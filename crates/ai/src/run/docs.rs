//! Margin 的内置说明（`margin-docs/`）：几篇讲功能的 Markdown（`prompt/docs/*.md`），编进 App，只读。
//! 助手照基础提示词的要求，回答「你能做什么」「这个功能怎么用」之前先读这里。不在空间里、不进快照：
//! `list_folder("margin-docs")` 列出来，`read_document("margin-docs/xxx.md")` 读全文（不带块号，不能拿来改），写的工具碰到就说只读。
use serde_json::Value;

/// 说明的「文件夹」。
pub const DIR: &str = "margin-docs";

/// 每篇：文件名和原文（第一行是 `# 标题`）。
pub const DOCS: [(&str, &str); 7] = [
    ("spaces-and-documents.md", include_str!("prompt/docs/spaces-and-documents.md")),
    ("blocks-and-formatting.md", include_str!("prompt/docs/blocks-and-formatting.md")),
    ("tasks-and-reminders.md", include_str!("prompt/docs/tasks-and-reminders.md")),
    ("assistants.md", include_str!("prompt/docs/assistants.md")),
    ("memory.md", include_str!("prompt/docs/memory.md")),
    ("computer.md", include_str!("prompt/docs/computer.md")),
    ("undo-and-confirmation.md", include_str!("prompt/docs/undo-and-confirmation.md")),
];

/// 写的工具碰到说明时的回答。
pub const READ_ONLY: &str = "margin-docs/ 里是 Margin 团队写的内置说明，只读：不能改、移动、改名或删除。";

/// 是不是指说明（`margin-docs`、`margin-docs/…`，不分大小写）。
pub fn is_doc(id: &str) -> bool {
    let id = id.trim().trim_start_matches('/').to_ascii_lowercase();
    id == DIR || id.starts_with(&format!("{DIR}/"))
}

/// 一篇的标题（第一行去掉 `#`）。
fn title(text: &str) -> &str { text.lines().next().unwrap_or_default().trim_start_matches('#').trim() }

/// 列出所有说明：路径、标题。
pub fn list() -> String {
    let mut s = format!("{DIR}/（Margin 的内置说明，只读，{} 篇）：\n", DOCS.len());
    for (name, text) in DOCS { s += &format!("- 《{}》 id: {DIR}/{name}\n", title(text)); }
    s + "用 read_document 读，id 写上面的路径。"
}

/// 读一篇：`margin-docs/xxx.md`（`.md` 可省）。
pub fn read(id: &str) -> Result<String, String> {
    let id = id.trim().trim_start_matches('/');
    let name = id.split_once('/').map_or("", |(_, n)| n).trim();
    if name.is_empty() { return Ok(list()); }
    let name = name.to_ascii_lowercase();
    let found = DOCS.iter().find(|(n, _)| *n == name || n.trim_end_matches(".md") == name);
    let (n, text) = found.ok_or_else(|| format!("{DIR}/ 里没有「{name}」。有这几篇：{}。", DOCS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join("、")))?;
    Ok(format!("{DIR}/{n}（内置说明，只读）：\n\n{}", text.trim()))
}

/// 写的调用指没指向说明（文档、文件夹那几个参数）。
pub fn touches(a: &Value) -> bool {
    ["id", "ids", "doc", "folder", "parent", "to"].iter().any(|k| match a.get(*k) {
        Some(Value::String(s)) => is_doc(s),
        Some(Value::Array(v)) => v.iter().any(|x| x.as_str().is_some_and(is_doc)),
        _ => false,
    })
}
