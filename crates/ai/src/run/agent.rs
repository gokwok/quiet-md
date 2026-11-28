//! Agent 核心：ReAct 式循环。每一轮把对话、工具调用和结果整段发给模型，模型要调工具就调，不调了它说的就是回答。
//! 工具是读的（`tools`）和写的（`write`），一轮可以调好几个。最多 `rounds` 轮（助手的核心配置，默认 `ROUNDS`），到了就不再给工具，让它照已经读到的回答。
//!
//! 一轮的调用照顺序做：要用户先点头的（`write::confirm`）单独交出 `Act::Confirm`，它前后不用问的成批交出 `Act::Use`；
//! `load_tools` 核心自己答（`deferred`），不交给宿主；都有了结果（不同意的结果是 `write::DECLINED`）才照原来的顺序交回模型、问下一轮。
//! 给模型的工具照 `deferred::offered`：延迟加载的组加载过才给完整定义，加载过的这次 run 一直在。
//!
//! 之前的对话太长时先压缩（`compact`）：交出 `Act::Compact`，总结回来（`compacted`）再拼第一份请求；总结在系统提示词后面单独一条，后面接没总结的原文。
//!
//! 系统提示词照 `prompt` 拼：基础提示词、工具段、助手设定和 `SPACE.md`、现场（空间概况和这句话附带的资源，只给个开头、要更多自己去读）。
//!
//! 输出按 Markdown 成形（和粘贴 Markdown 同一套）。
use fdl_core::model::Block;
use serde_json::{Value, json};

use std::collections::VecDeque;

use std::collections::BTreeSet;

use super::{Act, Call, Core, Reply, Role, Shaped, Shelf, Turn, compact, deferred, prompt, write};

/// 默认最多几轮工具调用。
pub const ROUNDS: usize = 8;

/// `queue`：这一轮还没做的调用；`done`：做完的（照顺序）；`loaded`：这次 run 加载过的几组工具；
/// `budget`：之前的对话超过多少 token 就压缩（`compact::BUDGET`）；`waiting`：等总结时先记着的这句话和之前的对话。
pub struct Agent { limit: usize, messages: Vec<Value>, rounds: usize, queue: VecDeque<Call>, done: Vec<(Call, String)>, loaded: BTreeSet<String>, budget: usize, waiting: Option<(String, Vec<Turn>)> }

impl Agent {
    pub fn new(limit: usize) -> Agent { Agent { limit: limit.max(1), messages: vec![], rounds: 0, queue: VecDeque::new(), done: vec![], loaded: BTreeSet::new(), budget: compact::BUDGET, waiting: None } }
    /// 换一个压缩预算（token）。
    pub fn budget(mut self, n: usize) -> Agent { self.budget = n.max(1); self }

    /// 拼第一份请求：系统提示词、总结（有的话）、没总结的原文、这句话。
    fn start(&mut self, input: &str, history: &[Turn], summary: Option<&compact::Summary>, shelf: &Shelf) -> Act {
        self.messages = vec![json!({ "role": "system", "content": prompt::system(shelf) })];
        if let Some(s) = summary { self.messages.push(compact::message(s)); }
        // 用户的每句话前面标上当时的时间（历史里的用各自的），系统提示词里就不用放「现在」。
        let tagged = |text: &str, at: u64| match shelf.stamp(at) { t if t.is_empty() => text.to_owned(), t => format!("{t} {text}") };
        for t in &history[summary.map_or(0, |s| s.upto)..] {
            let (role, content) = match t.role { Role::User => ("user", tagged(&t.text, t.at)), Role::Assistant => ("assistant", t.text.clone()), Role::System => ("system", t.text.clone()) };
            self.messages.push(json!({ "role": role, "content": content }));
        }
        self.messages.push(json!({ "role": "user", "content": tagged(input, shelf.now) }));
        Act::Ask(self.body(shelf))
    }

    /// 这一轮接着做什么：排头要问用户就问；不然把到下一个要问的为止的那几样一起交出去；都做完了交回模型。
    fn next(&mut self, shelf: &Shelf) -> Act {
        while self.queue.front().is_some_and(|c| c.name == deferred::LOAD) {
            let c = self.queue.pop_front().unwrap();
            let out = deferred::load(shelf, &mut self.loaded, &c.args);
            self.done.push((c, out));
        }
        if let Some(summary) = self.queue.front().and_then(|c| write::confirm(shelf, c)) { return Act::Confirm { call: self.queue.pop_front().unwrap(), summary }; }
        let n = self.queue.iter().position(|c| c.name == deferred::LOAD || write::confirm(shelf, c).is_some()).unwrap_or(self.queue.len());
        if n > 0 { return Act::Use(self.queue.drain(..n).collect()); }
        for (c, out) in std::mem::take(&mut self.done) { self.messages.push(json!({ "role": "tool", "tool_call_id": c.id, "content": out })); }
        Act::Ask(self.body(shelf))
    }

    fn body(&self, shelf: &Shelf) -> Value {
        let mut body = json!({ "messages": self.messages });
        if self.rounds < self.limit { body["tools"] = deferred::offered(shelf, &self.loaded); }
        body
    }
}

/// 「空间「名字」」，没起名就是「空间」。
pub fn space(shelf: &Shelf) -> String { if shelf.space.trim().is_empty() { "空间".into() } else { format!("空间「{}」", shelf.space.trim()) } }

pub(super) fn title(t: &str) -> &str { if t.trim().is_empty() { "无标题" } else { t.trim() } }

impl Core for Agent {
    fn begin(&mut self, input: &str, history: &[Turn], shelf: &Shelf) -> Act {
        (self.rounds, self.queue, self.done, self.loaded, self.waiting) = (0, VecDeque::new(), vec![], BTreeSet::new(), None);
        let summary = shelf.summary.as_ref().filter(|s| s.fits(history));
        if let Some(p) = compact::plan(shelf, history, summary, input, self.budget) {
            self.waiting = Some((input.to_owned(), history.to_vec()));
            return Act::Compact(p);
        }
        self.start(input, history, summary, shelf)
    }

    fn compacted(&mut self, shelf: &Shelf, summary: Option<compact::Summary>) -> Act {
        let (input, history) = self.waiting.take().unwrap_or_default();
        // 没总结成：还用记着的那段（对得上的话），不然整段原文照发。
        let summary = summary.filter(|s| s.fits(&history)).or_else(|| shelf.summary.clone().filter(|s| s.fits(&history)));
        self.start(&input, &history, summary.as_ref(), shelf)
    }

    fn reply(&mut self, shelf: &Shelf, reply: Reply) -> Act {
        if reply.calls.is_empty() || self.rounds >= self.limit { return Act::Finish(reply.text); }
        let calls: Vec<Value> = reply.calls.iter().map(|c| json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": c.args } })).collect();
        let mut m = json!({ "role": "assistant", "content": reply.text, "tool_calls": calls });
        if reply.text.is_empty() { m["content"] = Value::Null; }
        self.messages.push(m);
        self.rounds += 1;
        self.queue = reply.calls.into();
        self.next(shelf)
    }

    fn results(&mut self, shelf: &Shelf, results: Vec<(Call, String)>) -> Act {
        self.done.extend(results);
        self.next(shelf)
    }

    fn confirmed(&mut self, shelf: &Shelf, call: Call, yes: bool) -> Act {
        if yes { return Act::Use(vec![call]); }
        self.done.push((call, write::DECLINED.into()));
        self.next(shelf)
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
