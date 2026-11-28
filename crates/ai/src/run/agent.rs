//! Agent 核心：ReAct 式循环。每一轮把对话、工具调用和结果整段发给模型，模型要调工具就调，不调了它说的就是回答。
//! 工具是只读的文档工具（`tools`），对话可编辑时加上写的（`write`），一轮可以调好几个。最多 `rounds` 轮（助手的核心配置，默认 `ROUNDS`），到了就不再给工具，让它照已经读到的回答。
//!
//! 系统提示词照 `prompt` 拼：基础提示词、工具段、助手设定和 `SPACE.md`、现场（空间概况和这句话附带的资源，只给个开头、要更多自己去读）。
//!
//! 输出按 Markdown 成形（和粘贴 Markdown 同一套）。
use fdl_core::model::Block;
use serde_json::{Value, json};

use super::{Act, Call, Core, Permission, Reply, Role, Shaped, Shelf, Turn, prompt, tools, write};

/// 默认最多几轮工具调用。
pub const ROUNDS: usize = 8;

/// `write`：这次能不能改文档（对话的权限，`begin` 时定）。
pub struct Agent { limit: usize, messages: Vec<Value>, rounds: usize, write: bool }

impl Agent {
    pub fn new(limit: usize) -> Agent { Agent { limit: limit.max(1), messages: vec![], rounds: 0, write: false } }

    fn body(&self) -> Value {
        let mut body = json!({ "messages": self.messages });
        if self.rounds < self.limit {
            let mut defs = tools::defs();
            if self.write && let (Some(all), Value::Array(more)) = (defs.as_array_mut(), write::defs()) { all.extend(more); }
            body["tools"] = defs;
        }
        body
    }
}

/// 「空间「名字」」，没起名就是「空间」。
pub fn space(shelf: &Shelf) -> String { if shelf.space.trim().is_empty() { "空间".into() } else { format!("空间「{}」", shelf.space.trim()) } }

pub(super) fn title(t: &str) -> &str { if t.trim().is_empty() { "无标题" } else { t.trim() } }

impl Core for Agent {
    fn begin(&mut self, input: &str, history: &[Turn], shelf: &Shelf) -> Act {
        self.messages = vec![json!({ "role": "system", "content": prompt::system(shelf) })];
        // 用户的每句话前面标上当时的时间（历史里的用各自的），系统提示词里就不用放「现在」。
        let tagged = |text: &str, at: u64| match shelf.stamp(at) { t if t.is_empty() => text.to_owned(), t => format!("{t} {text}") };
        for t in history {
            let (role, content) = match t.role { Role::User => ("user", tagged(&t.text, t.at)), Role::Assistant => ("assistant", t.text.clone()), Role::System => ("system", t.text.clone()) };
            self.messages.push(json!({ "role": role, "content": content }));
        }
        self.messages.push(json!({ "role": "user", "content": tagged(input, shelf.now) }));
        self.rounds = 0;
        self.write = shelf.permission == Permission::Write;
        Act::Ask(self.body())
    }

    fn reply(&mut self, reply: Reply) -> Act {
        if reply.calls.is_empty() || self.rounds >= self.limit { return Act::Finish(reply.text); }
        let calls: Vec<Value> = reply.calls.iter().map(|c| json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": c.args } })).collect();
        let mut m = json!({ "role": "assistant", "content": reply.text, "tool_calls": calls });
        if reply.text.is_empty() { m["content"] = Value::Null; }
        self.messages.push(m);
        self.rounds += 1;
        Act::Use(reply.calls)
    }

    fn results(&mut self, _: &Shelf, results: Vec<(Call, String)>) -> Act {
        for (c, out) in results { self.messages.push(json!({ "role": "tool", "tool_call_id": c.id, "content": out })); }
        Act::Ask(self.body())
    }

    /// 稳了的前缀：到最后一个空行为止（代码块没合上的不算）。
    fn settled(&self, raw: &str) -> usize {
        let Some(cut) = raw.rfind("\n\n") else { return 0 };
        let head = &raw[..cut];
        if head.matches("```").count() % 2 == 1 { return head.rfind("```").map_or(0, |i| head[..i].rfind("\n\n").unwrap_or(0)); }
        cut
    }

    fn shape(&mut self, raw: &str, _: &str, _: bool) -> Shaped {
        let text = raw.trim();
        let blocks: Vec<Block> = if text.is_empty() { vec![] } else { fdl_core::markdown::parse_file(text, "", None).blocks };
        Shaped { stored: text.to_owned(), blocks }
    }
}
