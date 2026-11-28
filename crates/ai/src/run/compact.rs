//! 长对话的压缩：之前的对话太长（估出来超过预算 `BUDGET`，按模型上下文 `CONTEXT` 的六成算）时，把最早的一截交给模型总结成一段（`Summary`），
//! 这次和以后的请求里那一截只放总结，原文留在对话记录里（`read_conversation` 往前翻）。总结记进对话文件（`chat::Chat::summary`），下次不用重算。
//!
//! 顺序由 Agent 核心定（sans-IO）：`begin` 发现超了就先交出 `Act::Compact`（带总结用的请求体），宿主照常发给模型、收齐文字（不预览、不给工具），
//! 用 `Pending::done` 做成 `Summary` 记下来，再交回 `Core::compacted`；没总结成（出错、空的）交回 `None`，这次照不压缩的发。
//! 再超了就把上一段总结和新的一截一起再总结一次，前面只留一段。
//!
//! 总结按 `Chat::history` 的第几句算（`upto` 句，从 0 起的前 `upto` 句），还记着最后一句的时间（`until`）：重问（`retry`）会拿掉后面的几句，
//! 对不上了这段总结就不算（`Summary::fits`），需要时重算。
//! 模型的上下文长度这条路上不知道（服务商的 `/models` 没给），先按 128k 估；字数按中文一字一个 token、其他四个字符一个 token 估。
use serde_json::{Value, json};

use super::{Role, Shelf, Turn, ends};

/// 假定的模型上下文（token）。
pub const CONTEXT: usize = 128_000;
/// 之前的对话（含总结和这句话）估出来超过这么多 token 就压缩。
pub const BUDGET: usize = CONTEXT * 6 / 10;
/// 压缩后留几成预算给最近的原文（远低于预算，下一句话不至于又要压）。
const KEEP: usize = 4;
/// 交去总结的那一截里，每句最多几个字。
const TURN: usize = 4000;

/// 一段总结：替代 `Chat::history` 的前 `upto` 句；`until` 是第 `upto` 句的时间，对得上才算。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary { pub upto: usize, pub until: u64, pub text: String }

impl Summary {
    /// 这段总结还对得上这些历史吗（重问拿掉了后面的就对不上）。
    pub fn fits(&self, history: &[Turn]) -> bool { self.upto > 0 && !self.text.trim().is_empty() && history.get(self.upto - 1).is_some_and(|t| t.at == self.until) }
    pub fn to_json(&self) -> Value { json!({ "upto": self.upto, "until": self.until, "text": self.text }) }
    pub fn read(v: &Value) -> Option<Summary> {
        let s = Summary { upto: v.get("upto")?.as_u64()? as usize, until: v.get("until").and_then(Value::as_u64).unwrap_or(0), text: v.get("text")?.as_str()?.to_owned() };
        (s.upto > 0 && !s.text.trim().is_empty()).then_some(s)
    }
}

/// 粗估 token：中日韩的字一个算一个，其余四个字符算一个。
pub fn tokens(s: &str) -> usize {
    let (wide, narrow) = s.chars().fold((0usize, 0usize), |(w, n), c| if c as u32 >= 0x2E80 { (w + 1, n) } else { (w, n + 1) });
    wide + narrow.div_ceil(4)
}

/// 在宿主那头等着的一次总结：发 `body`，收到的文字交给 `done`。
#[derive(Clone, Debug)]
pub struct Pending { pub body: Value, upto: usize, until: u64 }

impl Pending {
    /// 模型交回的总结；空的不算。
    pub fn done(&self, text: &str) -> Option<Summary> { let t = text.trim(); (!t.is_empty()).then(|| Summary { upto: self.upto, until: self.until, text: t.to_owned() }) }
}

/// 给总结用的模型的说明（英文）。
const INSTRUCTIONS: &str = "You compact a long conversation between a user and their assistant so the assistant can continue it. \
    Write a summary the assistant will read in place of the turns below (and in place of the earlier summary, if one is given). Keep: \
    what the user asked for and why; decisions, agreements and corrections; facts about the user and their situation; \
    what the assistant did or changed (document titles and ids, files, commands) and the outcome; open tasks, promises and unanswered questions. \
    Keep names, titles, ids, numbers and dates exactly. Note the turn numbers (#n) of important moments so the originals can be looked up. \
    Write in the conversation's language, as plain notes, at most about 800 words. Output only the summary.";

/// 一句话在总结请求和 `read_conversation` 里的样子：`#12 [时间] user: …`（`#` 从 1 起）。
pub fn line(shelf: &Shelf, n: usize, t: &Turn, cap: usize) -> String {
    let who = match t.role { Role::User => "user", Role::Assistant => "assistant", Role::System => "system" };
    let at = shelf.stamp(t.at);
    format!("#{} {}{who}: {}", n + 1, if at.is_empty() { String::new() } else { format!("{at} ") }, ends(t.text.trim(), cap * 3 / 4, cap / 4))
}

/// 要不要压缩：之前的对话（现有总结之后的原文、总结本身和这句话）超了预算，就把最早的到某句用户的话之前总结掉，交出总结用的请求。
/// 留下的从一句用户的话开始，尽量不超过预算的 1/`KEEP`；至少要往前推进一句，推不动（只剩一句用户的话）就不压。
pub fn plan(shelf: &Shelf, history: &[Turn], summary: Option<&Summary>, input: &str, budget: usize) -> Option<Pending> {
    let from = summary.map_or(0, |s| s.upto);
    let size = |ts: &[Turn]| ts.iter().map(|t| tokens(&t.text)).sum::<usize>();
    if summary.map_or(0, |s| tokens(&s.text)) + size(&history[from..]) + tokens(input) <= budget { return None; }
    let starts: Vec<usize> = (from + 1..history.len()).filter(|&i| history[i].role == Role::User).collect();
    let cut = starts.iter().copied().find(|&i| size(&history[i..]) <= budget / KEEP).or_else(|| starts.last().copied())?;
    let mut text = String::new();
    if let Some(s) = summary { text += &format!("Earlier summary (turns #1–#{}):\n{}\n\n", s.upto, s.text.trim()); }
    text += &format!("Turns #{}–#{}:\n", from + 1, cut);
    // 太老的对话一截也可能很长：整个请求按 token 估不超过预算，超了从两头往中间留，中间省掉（原文还在，能翻）。
    let lines: Vec<String> = history.iter().enumerate().take(cut).skip(from).map(|(i, t)| line(shelf, i, t, TURN)).collect();
    let cap = budget.saturating_sub(tokens(&text) + tokens(INSTRUCTIONS)).max(budget / 2);
    let (mut head, mut tail, mut used) = (0, lines.len(), 0);
    while head < tail {
        let mut moved = false;
        for front in [true, false] {
            if head >= tail { break; }
            let t = tokens(&lines[if front { head } else { tail - 1 }]) + 1;
            if used + t > cap { continue; }
            used += t;
            if front { head += 1 } else { tail -= 1 }
            moved = true;
        }
        if !moved { break; }
    }
    text += &lines[..head].join("\n\n");
    if head < tail { text += &format!("\n\n[… turns #{}–#{} are left out here to fit; they are still in the conversation …]", from + head + 1, from + tail); }
    if tail < lines.len() { text += "\n\n"; text += &lines[tail..].join("\n\n"); }
    let body = json!({ "messages": [{ "role": "system", "content": INSTRUCTIONS }, { "role": "user", "content": text }] });
    Some(Pending { body, upto: cut, until: history[cut - 1].at })
}

/// 总结放进请求里的样子（系统提示词后面单独一条，系统提示词不变）。
pub fn message(s: &Summary) -> Value {
    json!({ "role": "system", "content": format!("## Earlier in This Conversation\n\
        Turns #1–#{n} of this conversation were compacted into the summary below; the conversation continues from turn #{next}. \
        The originals are kept: read them with read_conversation (load the memory namespace), paging back from before={next}.\n\n{}", s.text.trim(), n = s.upto, next = s.upto + 1) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn talk(n: usize, text: &str) -> Vec<Turn> { (0..n).map(|i| Turn { role: if i % 2 == 0 { Role::User } else { Role::Assistant }, text: format!("{i} {text}"), at: i as u64 + 1 }).collect() }
    fn asked(p: &Pending) -> usize { p.body["messages"].as_array().unwrap().iter().map(|m| tokens(m["content"].as_str().unwrap())).sum() }

    /// 英文按四个字符一个 token 估：刚超预算时整截都交去总结，不省中间。
    #[test]
    fn english_chunks_go_whole() {
        let h = talk(170, &"word ".repeat(400));
        let p = plan(&Shelf::default(), &h, None, "next", BUDGET).expect("超了预算");
        let text = p.body["messages"][1]["content"].as_str().unwrap();
        assert!(!text.contains("left out") && text.contains(&format!("#{} ", p.upto)) && asked(&p) <= BUDGET, "{}", asked(&p));
    }

    /// 积压很多的中文对话：请求照样压在预算（也就在上下文）以内，省掉的是中间，头尾都在。
    #[test]
    fn huge_backlogs_fit_the_context() {
        let h = talk(400, &"长".repeat(1000));
        let p = plan(&Shelf::default(), &h, None, "接着说", BUDGET).expect("超了预算");
        let text = p.body["messages"][1]["content"].as_str().unwrap();
        assert!(asked(&p) <= BUDGET && BUDGET < CONTEXT, "{}", asked(&p));
        assert!(text.contains("#1 [") && text.contains("user: 0 长") && text.contains(&format!("#{} ", p.upto)) && text.contains("left out here"));
    }
}
