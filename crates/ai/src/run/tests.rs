use std::collections::HashMap;
use std::sync::Arc;

use fdl_core::model::Document;

use serde_json::Value;

use super::*;

fn at(y: i64, m: u32, d: u32) -> u64 { fdl_core::time::local_to_unix(y, m, d, 10, 0) as u64 }

/// 台北时间的一刻（unix 秒）。
fn taipei(y: i64, m: u32, d: u32, h: u32, mi: u32) -> u64 { (fdl_core::time::days_from_civil(y, m, d) * 86_400 + (h * 3600 + mi * 60) as i64 - 8 * 3600) as u64 }

/// 一篇：快照里的那条和它的块（正文用 Markdown 写）。
fn mk(id: &str, title: &str, md: &str, parent: Option<&str>, tags: &[&str], modified: u64) -> (Doc, Document) {
    let doc = fdl_core::markdown::parse_file(md, title, None);
    let text: String = doc.blocks.iter().map(|b| b.text.plain_text()).collect::<Vec<_>>().join("\n");
    (Doc { id: id.into(), title: title.into(), parent: parent.map(Into::into), created: modified, modified, tags: tags.iter().map(|t| t.to_string()).collect(), text: Arc::from(text), ..Default::default() }, doc)
}

/// 「工作 / 周报」里一篇周报（带待办和提醒），顶层一篇读书笔记（@ 了周报，下面挂一篇子文档）。
fn shelf() -> Shelf {
    let (mut a, mut weekly) = mk("a", "周报", "# 本周\n\n本周完成了导出功能。\n\n- [ ] 写下周计划\n- [x] 发布 0.1.9\n\n下周做同步。", Some("f2"), &["工作"], at(2026, 11, 25));
    a.folder = Some("周报".into());
    // 「写下周计划」带一个 11 月 28 日 09:00 的提醒。
    let r = fdl_core::model::InlineReminder { expire: fdl_core::time::local_to_unix(2026, 11, 28, 9, 0) * 1000, notify: 0, should_notify: true, whole_day: false };
    weekly.blocks[2].text.push(fdl_core::editor::core::EQUATION, fdl_core::model::Marks { inline: Some(fdl_core::docxml::to_inline(fdl_core::model::InlineKind::Reminder(r))), ..Default::default() });
    let (mut b, notes) = mk("b", "读书笔记", "《沉默的大多数》里写道……\n\n读完再对照周报。", None, &["读书"], at(2026, 11, 10));
    b.links = vec![("a".into(), "读完再对照周报。".into())];
    let (c, sub) = mk("c", "子文档", "挂在读书笔记下面。", Some("b"), &[], at(2026, 11, 1));
    let docs: HashMap<String, Document> = [("a", weekly), ("b", notes), ("c", sub)].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    Shelf {
        space: "我的空间".into(),
        docs: vec![a, b, c],
        folders: vec![Folder { id: "f1".into(), name: "工作".into(), parent: None }, Folder { id: "f2".into(), name: "周报".into(), parent: Some("f1".into()) }],
        trash: vec![Trashed { id: "t".into(), title: "旧草稿".into(), deleted: at(2026, 11, 20), folder: false }],
        library: Library::new(move |id| docs.get(id).cloned()),
        now: taipei(2026, 11, 27, 9, 30), zone: "Asia/Taipei".into(), offset: 8 * 3600,
        ..Default::default()
    }
}

/// 宿主的循环：照剧本一轮轮交回模型说的，记下每个请求体和执行过的工具。
fn drive(core: &mut dyn Core, shelf: &Shelf, input: &str, mut script: Vec<Reply>) -> (String, Vec<Value>, Vec<String>) {
    let (mut asks, mut used) = (vec![], vec![]);
    script.reverse();
    let mut act = core.begin(input, &[], shelf);
    loop {
        act = match act {
            Act::Ask(body) => { asks.push(body); core.reply(shelf, script.pop().expect("剧本说完了还在要")) }
            Act::Use(calls) => {
                let results = calls.into_iter().map(|c| { used.push(tools::label(shelf, &c)); let out = tools::run(shelf, &c); (c, out) }).collect();
                core.results(shelf, results)
            }
            Act::Confirm { call, .. } => panic!("只读的剧本里不该问：{}", call.name),
            Act::Compact(_) => panic!("短对话不该压缩"),
            Act::Finish(text) => return (text, asks, used),
        };
    }
}

fn call(id: &str, name: &str, args: &str) -> Call { Call { id: id.into(), name: name.into(), args: args.into() } }

#[test]
fn agent_loops_through_tools() {
    let mut core = agent::Agent::new(agent::ROUNDS);
    let script = vec![
        Reply { text: String::new(), calls: vec![call("c1", "search", r#"{"query":"导出"}"#)] },
        Reply { text: "先读一下".into(), calls: vec![call("c2", "read_document", r#"{"id":"a"}"#)] },
        Reply { text: "本周完成了**导出**。".into(), calls: vec![] },
    ];
    let (text, asks, used) = drive(&mut core, &shelf(), "这周做了什么", script);
    assert_eq!(text, "本周完成了**导出**。");
    assert_eq!(used, ["搜索「导出」", "读取《周报》"]);
    assert_eq!(asks.len(), 3);
    assert!(asks.iter().all(|a| a["tools"].as_array().is_some_and(|t| t.len() == 19)));
    // 最后一份请求里：系统、用户、助手调用、工具结果、助手调用、工具结果。
    let msgs = asks[2]["messages"].as_array().unwrap();
    let roles: Vec<&str> = msgs.iter().map(|m| m["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool", "assistant", "tool"]);
    assert!(msgs[0]["content"].as_str().unwrap().contains("《读书笔记》(id: b)"));
    assert_eq!(msgs[2]["content"], Value::Null);
    assert_eq!(msgs[3]["tool_call_id"], "c1");
    assert!(msgs[3]["content"].as_str().unwrap().contains("id: a"));
    assert!(msgs[5]["content"].as_str().unwrap().contains("[b2] 本周完成了导出功能"));
    let shaped = core.shape(&text, "g", false);
    assert!(!shaped.blocks.is_empty());
}

#[test]
fn agent_stops_offering_tools_after_rounds() {
    let mut core = agent::Agent::new(agent::ROUNDS);
    let mut script: Vec<Reply> = (0..agent::ROUNDS).map(|i| Reply { text: String::new(), calls: vec![call(&format!("c{i}"), "list_folder", "{}")] }).collect();
    // 到了轮数还要调：不再执行，它说的就是回答。
    script.push(Reply { text: "就这些".into(), calls: vec![call("x", "list_folder", "{}")] });
    let (text, asks, used) = drive(&mut core, &shelf(), "列一下", script);
    assert_eq!(text, "就这些");
    assert_eq!(used.len(), agent::ROUNDS);
    assert!(asks.last().unwrap().get("tools").is_none());
}

fn focus(picked: Option<&str>) -> Attached {
    Attached::Doc(Focus { id: "a".into(), title: "周报".into(), markdown: "# 周报\n\n本周完成了导出功能。".into(), picked: picked.map(str::to_owned) })
}

#[test]
fn resources_fill_context() {
    let mut s = shelf();
    assert!(prompt::system(&s).contains("attached nothing"));
    s.attached = vec![focus(None)];
    let doc = prompt::system(&s);
    assert!(doc.contains("《周报》(id: a)") && doc.contains("# 周报"));
    s.attached = vec![focus(Some("下周做同步。")), Attached::Folder { id: "f".into(), name: "工作".into(), docs: vec!["b".into()] }];
    let both = prompt::system(&s);
    assert!(both.contains("these blocks from 《周报》") && both.contains("下周做同步。") && both.contains("folder \"工作\"") && both.contains("《读书笔记》(id: b)"));
    assert!(tavern::material(&shelf()).contains("3 篇文档"));
    s.attached = vec![focus(None)];
    assert!(tavern::material(&s).contains("本周完成了导出功能"));
    assert!(both.contains("folder \"工作\" (id: f)"));
}

/// 两个核心的请求里都有空间说明、助手的设定和附带的资源。
#[test]
fn both_cores_carry_guide_persona_and_resources() {
    let mut s = shelf();
    s.guide = "这里放读书笔记，用简体中文回答。".into();
    // 设定（`SOUL.md`）：Agent 读运行时文件，酒馆照旧读 `{{description}}`，宿主两处填同一份。
    s.assistant = crate::tavern::assemble::Identity { name: "小书童".into(), description: "说话像一位老派的图书管理员。".into() };
    s.files.soul = s.assistant.description.clone();
    s.attached = vec![focus(None)];
    let (_, asks, _) = drive(&mut agent::Agent::new(agent::ROUNDS), &s, "总结", vec![Reply { text: "好".into(), calls: vec![] }]);
    let sys = asks[0]["messages"][0]["content"].as_str().unwrap().to_owned();
    assert!(sys.contains("Your name is 小书童.") && sys.contains("老派的图书管理员") && sys.contains("用简体中文回答") && sys.contains("《周报》(id: a)"));
    let preset = crate::tavern::library::default_preset();
    let me = crate::tavern::assemble::Identity { name: "我".into(), description: String::new() };
    let (_, asks, _) = drive(&mut tavern::Tavern::new(preset, s.assistant.clone(), me, "m".into(), 1), &s, "总结", vec![Reply { text: "好".into(), calls: vec![] }]);
    let all = asks[0]["messages"].to_string();
    assert!(all.contains("小书童") && all.contains("老派的图书管理员") && all.contains("用简体中文回答") && all.contains("本周完成了导出功能"));
    assert!(asks[0].get("tools").is_none());
}

#[test]
fn tavern_asks_once_with_material() {
    let preset = crate::tavern::library::default_preset();
    let id = |n: &str| crate::tavern::assemble::Identity { name: n.into(), description: String::new() };
    let mut core = tavern::Tavern::new(preset, id("写作助手"), id("我"), "m".into(), 1);
    let (text, asks, used) = drive(&mut core, &shelf(), "你好", vec![Reply { text: "你好！".into(), calls: vec![] }]);
    assert_eq!((text.as_str(), asks.len(), used.len()), ("你好！", 1, 0));
    let all = asks[0]["messages"].to_string();
    assert!(all.contains("我的空间") && all.contains("你好"));
    assert!(asks[0].get("tools").is_none());
}

#[test]
fn chat_round_trips() {
    let dir = std::env::temp_dir().join(format!("fdl-ai-chat-{}", std::process::id()));
    let mut c = chat::Chat::new("c1".into(), 5);
    (c.assistant, c.core) = (Some("helper".into()), Some(Kind::Tavern));
    let blocks = Resource::Blocks { doc: "a".into(), blocks: vec!["b1".into(), "b2".into()], text: "- 第一段\n- 第二段".into() };
    c.items.push(chat::Item { role: Role::Assistant, text: "你好，我是小书童。".into(), at: 5, ..Default::default() });
    c.items.push(chat::Item { role: Role::User, text: "总结一下这几段".into(), resources: vec![blocks.clone(), Resource::Folder { id: "f".into() }], at: 6, ..Default::default() });
    c.items.push(chat::Item { role: Role::Assistant, text: "好的".into(), steps: vec!["读取《周报》".into()], at: 7, model: "m".into(), ..Default::default() });
    c.items.push(chat::Item { role: Role::Assistant, text: String::new(), at: 8, failed: Some("超时".into()), ..Default::default() });
    chat::save(&dir, &c).unwrap();
    assert_eq!(chat::load(&dir, "c1").as_ref(), Some(&c));
    assert_eq!(chat::list(&dir).len(), 1);
    assert_eq!(c.history().len(), 3);
    assert_eq!(c.name(), "总结一下这几段");
    assert_eq!(c.last_resources().unwrap()[0], blocks);
    // 只有开场白的不进历史。
    let mut empty = chat::Chat::new("c2".into(), 9);
    empty.items.push(chat::Item { role: Role::Assistant, text: "你好".into(), at: 9, ..Default::default() });
    chat::save(&dir, &empty).unwrap();
    assert_eq!(chat::list(&dir).len(), 1);
    chat::delete(&dir, "c1").unwrap();
    chat::delete(&dir, "c2").unwrap();
    assert!(chat::list(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 旧格式：整段一个范围、选中的块记在 `picked`、一定写了核心。
#[test]
fn old_chats_still_load() {
    let v: Value = serde_json::from_str(r#"{"id":"o","title":"","scope":{"kind":"blocks","id":"a","blocks":["x"]},"core":"agent","permission":"write","created":1,"picked":"- 选中",
        "items":[{"role":"user","text":"这段讲什么","at":2},{"role":"assistant","text":"讲的是……","at":3}]}"#).unwrap();
    let c = chat::Chat::read(&v).unwrap();
    assert_eq!(c.core, Some(Kind::Agent));
    assert_eq!(c.assistant.as_deref(), None);
    // 旧版记的权限读进来不管，存回去就没了。
    assert!(c.to_json().get("permission").is_none());
    assert_eq!(c.items[0].resources, [Resource::Blocks { doc: "a".into(), blocks: vec!["x".into()], text: "- 选中".into() }]);
    let space: Value = serde_json::from_str(r#"{"id":"s","scope":{"kind":"space"},"core":"tavern","items":[{"role":"user","text":"hi"}]}"#).unwrap();
    let c = chat::Chat::read(&space).unwrap();
    assert!(c.items[0].resources.is_empty() && c.core == Some(Kind::Tavern));
}

#[test]
fn agent_settles_at_paragraphs() {
    let a = agent::Agent::new(agent::ROUNDS);
    assert_eq!(a.settled("第一段"), 0);
    assert_eq!(a.settled("第一段\n\n第二"), "第一段".len());
    // 没合上的代码块不算稳。
    assert_eq!(a.settled("开头\n\n```rust\nfn a() {}\n\n还在写"), "开头".len());
}

fn tool(s: &Shelf, name: &str, args: &str) -> String { tools::run(s, &call("t", name, args)) }

#[test]
fn list_folder_overview_folders_and_pages() {
    let s = shelf();
    let all = tool(&s, "list_folder", "{}");
    assert!(all.contains("空间「我的空间」：3 篇文档，2 个文件夹") && all.contains("#工作（1）") && all.contains("#读书（1）"), "{all}");
    assert!(all.contains("文件夹「工作」 id: f1 | 1 篇") && all.contains("《读书笔记》 id: b") && all.contains("下面有 1 篇子文档") && all.contains("《沉默的大多数》"));
    assert!(!all.contains("《周报》"));
    // 按名字找文件夹，往下展开一层。
    let work = tool(&s, "list_folder", r#"{"folder":"工作","depth":2}"#);
    assert!(work.contains("文件夹「工作」(id: f1)") && work.contains("  - 《周报》 id: a") && work.contains("标签：#工作"), "{work}");
    let weekly = tool(&s, "list_folder", r#"{"folder":"f2"}"#);
    assert!(weekly.contains("文件夹「工作 / 周报」") && weekly.contains("本周 本周完成了导出功能"), "{weekly}");
    assert!(tool(&s, "list_folder", r#"{"folder":"b"}"#).contains("《子文档》"));
    assert!(tool(&s, "list_folder", r#"{"folder":"没有这个"}"#).starts_with("错误：没有叫「没有这个」的文件夹"));
    // 空空间。
    assert!(tool(&Shelf::default(), "list_folder", "{}").contains("空间里还什么都没有"));
    // 分页。
    let mut many = Shelf::default();
    many.docs = (0..35).map(|i| Doc { id: format!("d{i}"), title: format!("第 {i} 篇"), modified: 100 - i, ..Default::default() }).collect();
    let first = tool(&many, "list_folder", "{}");
    assert!(first.contains("《第 0 篇》") && !first.contains("《第 30 篇》") && first.contains("cursor=\"30\""), "{first}");
    let rest = tool(&many, "list_folder", r#"{"cursor":"30"}"#);
    assert!(rest.contains("《第 34 篇》") && !rest.contains("cursor="));
    assert!(tool(&many, "list_folder", r#"{"cursor":"99"}"#).contains("超出了"));
    assert!(tool(&many, "list_folder", r#"{"cursor":"x"}"#).starts_with("错误：cursor"));
}

#[test]
fn search_across_and_inside_documents() {
    let s = shelf();
    let hit = tool(&s, "search", r#"{"query":"导出"}"#);
    assert!(hit.contains("共 1 篇") && hit.contains("《周报》 id: a") && hit.contains("…本周 本周完成了导出功能"), "{hit}");
    // 没有关键词，只按时间、标签、文件夹筛。
    let week = tool(&s, "search", r#"{"since":"2026-11-20","until":"2026-11-27"}"#);
    assert!(week.contains("符合条件的文档共 1 篇") && week.contains("《周报》"), "{week}");
    assert!(tool(&s, "search", r##"{"tag":"#读书"}"##).contains("《读书笔记》"));
    let work = tool(&s, "search", r#"{"folder":"工作"}"#);
    assert!(work.contains("《周报》") && !work.contains("《读书笔记》"));
    assert!(tool(&s, "search", r#"{"query":"笔记","title_only":true}"#).contains("《读书笔记》"));
    assert!(tool(&s, "search", r#"{"query":"同步","title_only":true}"#).starts_with("没有"));
    assert!(tool(&s, "search", r#"{"since":"上周"}"#).starts_with("错误：since"));
    let recent = tool(&s, "search", r#"{"sort":"title","limit":2}"#);
    assert!(recent.contains("共 3 篇，列出前 2 篇"));
    // 一篇里找：命中的块和前后各一块，带块号。
    let inside = tool(&s, "search", r#"{"doc":"a","query":"下周","context":1}"#);
    assert!(inside.contains("有 2 块含「下周」") && inside.contains("[b") && inside.contains("- [ ] 写下周计划") && inside.contains("下周做同步。"), "{inside}");
    assert!(tool(&s, "search", r#"{"doc":"a"}"#).starts_with("错误：在一篇文档里找要给 query"));
    assert!(tool(&s, "search", r#"{"doc":"a","query":"火星"}"#).contains("没有「火星」"));
    assert!(tool(&s, "search", r#"{"doc":"zzz","query":"x"}"#).starts_with("错误：没有标识为 zzz"));
}

#[test]
fn read_document_pages_outlines_and_space_md() {
    let mut s = shelf();
    let all = tool(&s, "read_document", r#"{"id":"a"}"#);
    assert!(all.contains("《周报》 id: a | 文件夹：工作 / 周报 | 标签：#工作") && all.contains("共 5 块"), "{all}");
    assert!(all.contains("[b1] # 本周\n\n[b2] 本周完成了导出功能。\n\n[b3] - [ ] 写下周计划<reminder at=\"2026-11-28 09:00\" notify=\"true\"/>\n[b4] - [x] 发布 0.1.9"), "{all}");
    assert!(!all.contains("还有"));
    // 分页：照块数，接着读用 from_block（第几块或块号）。
    let page = tool(&s, "read_document", r#"{"id":"a","limit":2}"#);
    assert!(page.contains("第 1–2 块") && page.contains("[还有 3 块没读，接着读用 from_block=2]"), "{page}");
    assert!(tool(&s, "read_document", r#"{"id":"a","from_block":2}"#).starts_with("《周报》") && tool(&s, "read_document", r#"{"id":"a","from_block":"2"}"#).contains("第 3–5 块"));
    assert!(tool(&s, "read_document", r#"{"id":"a","from_block":"b4"}"#).contains("第 4–5 块"));
    assert!(tool(&s, "read_document", r#"{"id":"a","from_block":9}"#).contains("这篇只有 5 块"));
    assert!(tool(&s, "read_document", r#"{"id":"a","from_block":"b99"}"#).starts_with("错误：没有块 b99"));
    assert!(tool(&s, "read_document", r#"{"id":"b","from_block":"b1"}"#).contains("不在这篇里"));
    assert_eq!(tool(&s, "read_document", r#"{"id":"a","outline":true}"#).lines().last(), Some("[b1] # 本周"));
    assert!(tool(&s, "read_document", r#"{"id":"zzz"}"#).starts_with("错误：没有标识为 zzz"));
    // 读得出标识但读不出正文（比如还没下载）。
    s.docs.push(Doc { id: "cloud".into(), title: "云端".into(), ..Default::default() });
    assert!(tool(&s, "read_document", r#"{"id":"cloud"}"#).contains("现在读不出来"));
    // SPACE.md。
    assert!(tool(&s, "read_document", r#"{"id":"SPACE.md"}"#).contains("还没有 SPACE.md"));
    s.guide = format!("# 空间说明\n\n{}", "长".repeat(prompt::GUIDE + 50));
    assert!(tool(&s, "read_document", r#"{"id":"space.md"}"#).ends_with(&"长".repeat(prompt::GUIDE + 50)));
    let sys = prompt::system(&s);
    assert!(sys.contains("read_file(\"SPACE.md\")") && !sys.contains(&"长".repeat(prompt::GUIDE)), "系统提示词里只放开头");
    s.guide = "短说明".into();
    assert!(!prompt::system(&s).contains("SPACE.md is long"));
    // 运行时文件：读原文，空的说空的，不认得的说能读哪几份。
    s.files.soul = "说话温和。".into();
    assert!(tool(&s, "read_file", r#"{"file":"soul.md"}"#).ends_with("说话温和。"));
    assert!(tool(&s, "read_file", r#"{"file":"SPACE.md"}"#).ends_with("短说明"));
    assert_eq!(tool(&s, "read_file", r#"{"file":"USER.md"}"#), "USER.md 现在是空的。");
    assert!(tool(&s, "read_file", r#"{"file":"notes.md"}"#).starts_with("错误：没有运行时文件「notes.md」"));
}

/// 回想：在 MEMORY.md 和以前的对话里按关键词找，命中多的在前，带时间和是谁说的。
#[test]
fn memory_search_finds_memory_and_old_chats() {
    let mut s = shelf();
    s.files.memory = "- 用户叫小周，在杭州工作\n- 周报每周五交".into();
    s.past = vec![Past { id: "c1".into(), title: "旅行".into(), turns: vec![
        Turn { role: Role::User, text: "下个月想去京都看红叶".into(), at: 1_764_300_000 },
        Turn { role: Role::Assistant, text: "京都的红叶十一月中最好。".into(), at: 1_764_300_060 },
    ] }];
    let r = tool(&s, "memory_search", r#"{"query":"京都 红叶"}"#);
    assert!(r.starts_with("找到 2 处") && r.contains("对话《旅行》") && r.contains("用户：下个月想去京都") && r.contains("你：京都的红叶"), "{r}");
    let r = tool(&s, "memory_search", r#"{"query":"周报"}"#);
    assert!(r.contains("MEMORY.md 第 2 行：- 周报每周五交") && !r.contains("旅行"), "{r}");
    assert_eq!(tool(&s, "memory_search", r#"{"query":"巴黎"}"#), "记忆里没有找到「巴黎」。");
    assert!(tool(&s, "memory_search", "{}").starts_with("错误"));
}

#[test]
fn tasks_backlinks_and_trash() {
    let s = shelf();
    // 这次 run 里头一个报块号的就是 b1。
    let open = tool(&s, "list_tasks", "{}");
    assert!(open.contains("共 1 项") && open.contains("《周报》 id: a") && open.contains("- [ ] [b1] 写下周计划（提醒 2026-11-28 09:00）") && !open.contains("发布"), "{open}");
    assert!(tool(&s, "list_tasks", r#"{"status":"done"}"#).contains("] 发布 0.1.9") && tool(&s, "list_tasks", r#"{"status":"done"}"#).contains("- [x] [b"));
    assert!(tool(&s, "list_tasks", r#"{"status":"all"}"#).contains("共 2 项"));
    assert!(tool(&s, "list_tasks", r#"{"due_before":"2026-11-28 08:00"}"#).starts_with("没有"));
    assert!(tool(&s, "list_tasks", r#"{"due_before":"2026-11-29"}"#).contains("写下周计划"));
    assert!(tool(&s, "list_tasks", r#"{"folder":"读书"}"#).starts_with("错误：没有叫「读书」"));
    assert!(tool(&s, "list_tasks", r#"{"status":"later"}"#).starts_with("错误：status"));
    let back = tool(&s, "backlinks", r#"{"id":"a"}"#);
    assert!(back.contains("有 1 篇文档链接了《周报》") && back.contains("《读书笔记》 id: b") && back.contains("「读完再对照周报。」"), "{back}");
    assert!(tool(&s, "backlinks", r#"{"id":"b"}"#).starts_with("没有文档链接《读书笔记》"));
    assert!(tool(&s, "backlinks", r#"{"id":"zzz"}"#).starts_with("错误"));
    let trash = tool(&s, "list_trash", "{}");
    assert!(trash.contains("文档「旧草稿」 id: t | 删除于 2026-11-20"), "{trash}");
    assert!(tool(&Shelf::default(), "list_trash", "{}").contains("是空的"));
    assert!(tool(&s, "rm", "{}").starts_with("错误：没有叫 rm 的工具"));
}

/// 一次 run 里块号各工具一致：待办报的、在一篇里搜到的、读出来的都是同一个号，换个顺序先读别的也一样。
#[test]
fn block_ids_agree_across_tools() {
    let s = shelf();
    let first = tool(&s, "list_tasks", r#"{"status":"done"}"#);
    let short = first.split("[x] [").nth(1).and_then(|t| t.split(']').next()).unwrap().to_owned();
    assert!(tool(&s, "search", r#"{"doc":"a","query":"发布","context":0}"#).contains(&format!("[{short}] - [x] 发布")));
    assert!(tool(&s, "read_document", r#"{"id":"a"}"#).contains(&format!("[{short}] - [x] 发布")));
    let (doc, id) = s.refs.lock().unwrap().resolve(&short).map(|(d, i)| (d.to_owned(), i)).unwrap();
    assert_eq!(doc, "a");
    let blocks = s.document("a").unwrap();
    assert!(blocks.blocks.iter().any(|b| b.id == id && b.text.text.contains("发布")));
    // 克隆的 Shelf（宿主交给后台线程的那份）共用同一份短号。
    let clone = s.clone();
    assert!(tool(&clone, "read_document", r#"{"id":"a"}"#).contains(&format!("[{short}] - [x] 发布")));
}

/// 假模型跑一遍多轮：先看空间，一轮里同时搜索和读 SPACE.md，再读一篇，最后回答。
#[test]
fn agent_runs_read_tools_over_rounds() {
    let mut s = shelf();
    s.guide = "周报放在「工作 / 周报」。".into();
    let script = vec![
        Reply { text: String::new(), calls: vec![call("c1", "list_folder", "{}")] },
        Reply { text: String::new(), calls: vec![call("c2", "search", r#"{"since":"2026-11-20"}"#), call("c3", "read_document", r#"{"id":"SPACE.md"}"#)] },
        Reply { text: String::new(), calls: vec![call("c4", "read_document", r#"{"id":"a","outline":true}"#), call("c5", "list_tasks", "{}")] },
        Reply { text: "这周写了《周报》，还有一项待办：写下周计划（b3）。".into(), calls: vec![] },
    ];
    let (text, asks, used) = drive(&mut agent::Agent::new(agent::ROUNDS), &s, "我这周写了什么", script);
    assert!(text.contains("写下周计划"));
    assert_eq!(used, ["查看空间", "筛选文档", "读取 SPACE.md", "读取《周报》", "查看待办"]);
    assert_eq!(asks.len(), 4);
    let msgs = asks[3]["messages"].as_array().unwrap();
    let roles: Vec<&str> = msgs.iter().map(|m| m["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool", "assistant", "tool", "tool", "assistant", "tool", "tool"]);
    assert_eq!(msgs[4]["tool_calls"].as_array().unwrap().len(), 2);
    assert!(msgs[6]["content"].as_str().unwrap().contains("周报放在"));
    // SPACE.md 也按块读出、带块号；周报的块号接着往下编。
    assert!(msgs[6]["content"].as_str().unwrap().contains("[b1] "));
    let tasks = msgs[9]["content"].as_str().unwrap();
    assert!(tasks.contains("- [ ] [b") && tasks.contains("] 写下周计划"), "{tasks}");
    let sys = msgs[0]["content"].as_str().unwrap();
    assert!(sys.contains("list_tasks") && sys.contains("block id") && sys.contains("confirmation card") && !sys.contains("read-only"));
}

/// 系统提示词的几层照顺序：基础提示词（原文完整，占位符已换）、工具、运行时文件、现场。用户写的 `{{…}}` 不换。
#[test]
fn system_prompt_layers_in_order() {
    let mut s = shelf();
    s.model = "Claude Opus".into();
    s.assistant = crate::tavern::assemble::Identity { name: "小书童".into(), description: String::new() };
    s.files = crate::files::Files { soul: "说话像老派的图书管理员，{{model}} 原样。".into(), user: "我叫小周。".into(), ..Default::default() };
    s.guide = "周报放在「工作 / 周报」。".into();
    s.attached = vec![focus(None)];
    let sys = prompt::system(&s);
    assert!(!sys.contains("{{name}}") && sys.contains("you are running on Claude Opus, which the user chose."));
    // 基础提示词除了占位符一字不差，在最前面。
    // 配了电脑时基础提示词除了占位符一字不差；没配时只少了讲电脑的那一行。
    let base = prompt::BASE.replace("{{model}}", "Claude Opus");
    assert!(prompt::system(&Shelf { computer: true, ..s.clone() }).starts_with(base.trim_end()), "基础提示词在最前面、原文完整");
    let without: String = base.lines().filter(|l| !l.starts_with(prompt::COMPUTER_LINE)).map(|l| format!("{l}\n")).collect();
    assert!(sys.starts_with(without.trim_end()) && base.contains(prompt::COMPUTER_LINE) && !sys.contains(prompt::COMPUTER_LINE));
    assert!(sys.contains("(such as your computer) is not available yet") && !sys.contains("- computer [deferred"));
    assert!(prompt::BASE.contains("{{model}}") && prompt::BASE.starts_with("## Who You Are") && prompt::BASE.trim_end().ends_with("Do not emit any commentary text."));
    let at = |needle: &str| sys.find(needle).unwrap_or_else(|| panic!("没有「{needle}」"));
    let order = [at("## Commentary"), at("## Tools in This Conversation"), at("## Your Runtime Files"), at("Your name is 小书童."), at("### SOUL.md\n说话像老派"), at("### IDENTITY.md\n(empty)"), at("### USER.md\n我叫小周。"), at("### MEMORY.md\n(empty)"), at("### SPACE.md\nWhat the user wrote"), at("## Right Now"), at("《周报》(id: a). It begins")];
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    assert!(sys.contains("{{model}} 原样"));
    // 没设定、没选模型：只有名字，模型有个说法。
    let plain = prompt::system(&Shelf { assistant: Default::default(), ..shelf() });
    assert!(plain.contains("Your name is Margin.") && plain.contains("running on an AI model") && plain.contains("### SPACE.md\n(empty)"));
    // 太长的只放开头，提示用 read_file。
    let long = prompt::system(&Shelf { files: crate::files::Files { user: "长".repeat(prompt::FILE + 1), ..Default::default() }, ..shelf() });
    assert!(long.contains("USER.md is long") && long.contains("read_file(\"USER.md\")"));
}

/// 用户的每句话（历史里的和这次的）前面带时间标签，星期几对；助手的话不带，系统提示词里没有时间。
#[test]
fn user_messages_carry_time_tags() {
    let s = shelf();
    let history = vec![
        Turn { role: Role::Assistant, text: "你好".into(), at: taipei(2026, 11, 20, 8, 0) },
        Turn { role: Role::User, text: "周报写了吗".into(), at: taipei(2026, 11, 22, 23, 59) },
        Turn { role: Role::Assistant, text: "还没".into(), at: taipei(2026, 11, 23, 0, 1) },
        Turn { role: Role::User, text: "旧的".into(), at: 0 },
    ];
    let Act::Ask(body) = agent::Agent::new(4).begin("那现在呢", &history, &s) else { panic!() };
    let msgs: Vec<&str> = body["messages"].as_array().unwrap().iter().map(|m| m["content"].as_str().unwrap()).collect();
    assert_eq!(msgs[1..], ["你好", "[Sun 2026-11-22 23:59 Asia/Taipei] 周报写了吗", "还没", "旧的", "[Fri 2026-11-27 09:30 Asia/Taipei] 那现在呢"]);
    assert!(!msgs[0].contains("2026-11-27") && !msgs[0].contains("09:30") && !msgs[0].contains("It is now"));
    // 同一段对话、换个时间再问：系统提示词一字不差（前缀能吃缓存）。
    let Act::Ask(later) = agent::Agent::new(4).begin("再问", &history, &Shelf { now: taipei(2026, 11, 28, 21, 24), ..shelf() }) else { panic!() };
    assert_eq!(later["messages"][0], body["messages"][0]);
    assert!(later["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().starts_with("[Sat 2026-11-28 21:24 Asia/Taipei] "));
    // 没有时区名写偏移；跨日、负偏移都照偏移算。
    let ny = Shelf { zone: String::new(), offset: -5 * 3600, ..shelf() };
    assert_eq!(ny.stamp(taipei(2026, 11, 28, 9, 0)), "[Fri 2026-11-27 20:00 UTC-05:00]");
    assert_eq!(Shelf { zone: String::new(), offset: 5 * 3600 + 1800, ..shelf() }.stamp(taipei(2024, 2, 29, 4, 0)), "[Thu 2024-02-29 01:30 UTC+05:30]");
    assert_eq!(s.stamp(0), "");
}

/// 延迟加载：没加载时 tools 里没有 memory_search、工具段标了 [deferred]；同一轮里 load_tools 核心自己答、前后的调用照顺序，
/// 下一轮起有完整定义、没了 load_tools；加载过的一直在。不认得的组说能加载哪几组。
#[test]
fn deferred_tools_load_on_demand() {
    let s = shelf();
    let names = |body: &Value| body["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let script = vec![
        Reply { text: String::new(), calls: vec![call("c1", "load_tools", r#"{"namespace":"nope"}"#), call("c2", "list_trash", "{}"), call("c3", "load_tools", r#"{"namespace":"memory"}"#), call("c4", "list_tasks", "{}")] },
        Reply { text: String::new(), calls: vec![call("c5", "memory_search", r#"{"query":"周报"}"#)] },
        Reply { text: "好".into(), calls: vec![] },
    ];
    let (_, asks, used) = drive(&mut agent::Agent::new(agent::ROUNDS), &s, "还记得吗", script);
    let first = names(&asks[0]);
    assert!(!first.iter().any(|n| n == "memory_search") && first.iter().any(|n| n == "load_tools") && first.iter().any(|n| n == "read_file"));
    let sys = asks[0]["messages"][0]["content"].as_str().unwrap();
    assert!(sys.contains("- memory [deferred: use load_tools to load full schema]: memory_search") && sys.contains("- space: ") && !sys.contains("- space [deferred"));
    // load_tools 不交给宿主。
    assert_eq!(used, ["查看最近删除", "查看待办", "回想「周报」"]);
    let msgs = asks[1]["messages"].as_array().unwrap();
    let tool_ids: Vec<&str> = msgs.iter().filter(|m| m["role"] == "tool").map(|m| m["tool_call_id"].as_str().unwrap()).collect();
    assert_eq!(tool_ids, ["c1", "c2", "c3", "c4"]);
    let content = |id: &str| msgs.iter().find(|m| m["tool_call_id"] == id).unwrap()["content"].as_str().unwrap().to_owned();
    assert!(content("c1").contains("没有叫「nope」的一组") && content("c1").contains("memory"));
    assert!(content("c3").starts_with("加载好了「memory」") && content("c3").contains("- memory_search："));
    let second = names(&asks[1]);
    assert!(second.iter().any(|n| n == "memory_search") && !second.iter().any(|n| n == "load_tools"));
    assert!(names(&asks[2]).iter().any(|n| n == "memory_search"));
    // 新的一次 run 又是没加载的。
    let (_, asks, _) = drive(&mut agent::Agent::new(agent::ROUNDS), &s, "再来", vec![Reply { text: "好".into(), calls: vec![] }]);
    assert!(!names(&asks[0]).iter().any(|n| n == "memory_search"));
}

/// 配了电脑：多一组延迟加载的 computer，加载后给三样电脑工具，工具段讲怎么用；电脑工具交给宿主跑。
#[test]
fn computer_namespace_only_when_configured() {
    let s = Shelf { computer: true, ..shelf() };
    let names = |body: &Value| body["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let mut core = agent::Agent::new(agent::ROUNDS);
    let Act::Ask(first) = core.begin("算一下", &[], &s) else { panic!() };
    let sys = first["messages"][0]["content"].as_str().unwrap();
    assert!(sys.contains("- computer [deferred: use load_tools to load full schema]") && sys.contains(prompt::COMPUTER_LINE) && sys.contains("load the computer namespace"));
    assert!(!names(&first).iter().any(|n| n.starts_with("computer_")));
    let Act::Ask(next) = core.reply(&s, Reply { text: String::new(), calls: vec![call("l", "load_tools", r#"{"namespace":"computer"}"#)] }) else { panic!() };
    assert!(crate::computer::NAMES.iter().all(|n| names(&next).iter().any(|x| x == n)));
    match core.reply(&s, Reply { text: String::new(), calls: vec![call("e", "computer_exec", r#"{"command":"date"}"#)] }) {
        Act::Use(calls) => assert_eq!(tools::label(&s, &calls[0]), "在电脑上运行 date"),
        _ => panic!("电脑工具交给宿主"),
    }
}

/// 一段 12 句的长对话：每句三百来字。
fn long_talk() -> Vec<Turn> {
    (0..12).map(|i| Turn { role: if i % 2 == 0 { Role::User } else { Role::Assistant }, text: format!("第{}句{}", i + 1, "长".repeat(300)), at: taipei(2026, 11, 20, 8, i) }).collect()
}

/// 压缩（假后端）：超了预算先交出总结请求（最早的一截，到某句用户的话之前），总结回来后请求里是系统提示词、总结、最近几轮；
/// 总结记进对话，下次直接用不重算；重问拿掉了后面的就对不上；没总结成照整段发；再超了连上一段总结一起再总结。
#[test]
fn long_conversations_compact() {
    let s = shelf();
    let history = long_talk();
    let mut core = agent::Agent::new(agent::ROUNDS).budget(3000);
    let Act::Compact(p) = core.begin("接着说", &history, &s) else { panic!("该先压缩") };
    let asked = p.body["messages"][1]["content"].as_str().unwrap();
    assert!(asked.contains("Turns #1–#10:") && asked.contains("#1 [Fri 2026-11-20 08:00 Asia/Taipei] user: 第1句") && asked.contains("#10 ") && !asked.contains("#11 "));
    assert!(p.body.get("tools").is_none() && p.done("  ").is_none());
    let summary = p.done("前面聊了十句。").unwrap();
    assert_eq!((summary.upto, summary.until), (10, history[9].at));
    let Act::Ask(body) = core.compacted(&s, Some(summary.clone())) else { panic!() };
    let msgs = body["messages"].as_array().unwrap();
    let Act::Ask(plain) = agent::Agent::new(agent::ROUNDS).begin("接着说", &history[..2], &s) else { panic!() };
    assert_eq!(msgs[0], plain["messages"][0], "系统提示词不变");
    assert!(msgs[1]["role"] == "system" && msgs[1]["content"].as_str().unwrap().contains("Turns #1–#10") && msgs[1]["content"].as_str().unwrap().ends_with("前面聊了十句。"));
    let rest: Vec<&str> = msgs[2..].iter().map(|m| m["content"].as_str().unwrap()).collect();
    assert!(rest.len() == 3 && rest[0].contains("第11句") && rest[1].starts_with("第12句") && rest[2].ends_with("接着说"));
    // 记进对话文件，读回来一样。
    let mut c = chat::Chat::new("long".into(), 1);
    c.summary = Some(summary.clone());
    assert_eq!(chat::Chat::read(&c.to_json()).unwrap().summary, Some(summary.clone()));
    // 第二次：带着记下的总结，不再压缩，请求里是总结加最近几轮。
    let mut more = history.clone();
    more.push(Turn { role: Role::User, text: "接着说".into(), at: taipei(2026, 11, 20, 9, 0) });
    more.push(Turn { role: Role::Assistant, text: "好".into(), at: taipei(2026, 11, 20, 9, 1) });
    let with = Shelf { summary: Some(summary.clone()), ..shelf() };
    let Act::Ask(second) = agent::Agent::new(agent::ROUNDS).budget(3000).begin("还有呢", &more, &with) else { panic!("不该重算") };
    let m = second["messages"].as_array().unwrap();
    assert!(m.len() == 7 && m[1]["content"].as_str().unwrap().ends_with("前面聊了十句。") && m[2]["content"].as_str().unwrap().contains("第11句"));
    // 重问拿掉了后面的几句：对不上了。
    assert!(summary.fits(&history) && !summary.fits(&history[..9]) && !summary.fits(&long_talk().into_iter().map(|t| Turn { at: 1, ..t }).collect::<Vec<_>>()));
    // 没总结成：整段原文照发。
    let mut core = agent::Agent::new(agent::ROUNDS).budget(3000);
    let Act::Compact(_) = core.begin("接着说", &history, &s) else { panic!() };
    let Act::Ask(full) = core.compacted(&s, None) else { panic!() };
    assert_eq!(full["messages"].as_array().unwrap().len(), 14);
    // 又长了：上一段总结和新的一截一起再总结。
    let mut longer = history.clone();
    longer.extend(long_talk().into_iter().map(|t| Turn { at: t.at + 86_400, ..t }));
    let Act::Compact(again) = agent::Agent::new(agent::ROUNDS).budget(3000).begin("再说", &longer, &with) else { panic!("该再压缩") };
    let asked = again.body["messages"][1]["content"].as_str().unwrap();
    assert!(asked.contains("Earlier summary (turns #1–#10):\n前面聊了十句。") && asked.contains("Turns #11–#22:") && !asked.contains("#1 "));
    assert_eq!(again.done("又聊了一些").unwrap().upto, 22);
    // 短的不压。
    assert!(compact::plan(&s, &history[..4], None, "嗯", compact::BUDGET).is_none());
}

/// 往前翻这段对话的原文：默认从最新的往前一页，带编号和时间，接着往前翻说从哪儿接。
#[test]
fn read_conversation_pages_back() {
    let s = Shelf { conversation: Arc::new(long_talk()), ..shelf() };
    let r = tool(&s, "read_conversation", "{}");
    assert!(r.starts_with("这段对话的 #3–#12（共 12 句）") && r.contains("#12 [Fri 2026-11-20 08:11 Asia/Taipei] assistant: 第12句") && r.contains("#3 [Fri 2026-11-20 08:02 Asia/Taipei] user: 第3句") && r.contains("before=3"));
    let r = tool(&s, "read_conversation", r#"{"before":3,"limit":5}"#);
    assert!(r.starts_with("这段对话的 #1–#2") && !r.contains("更早的"));
    assert!(tool(&s, "read_conversation", r#"{"before":1}"#).contains("前面没有了"));
    assert_eq!(tool(&shelf(), "read_conversation", "{}"), "这段对话之前还没有别的话。");
    assert_eq!(tools::label(&s, &call("r", "read_conversation", "{}")), "翻看前面的对话");
    assert_eq!(deferred::namespace_of("read_conversation"), "memory");
}

/// 内置说明：空间总览里提一句，list_folder 列全，每篇都能读（.md 可省，不分大小写），没有的说有哪几篇。
#[test]
fn margin_docs_list_and_read() {
    let s = shelf();
    assert!(tool(&s, "list_folder", "{}").contains("list_folder(\"margin-docs\")"));
    let list = tool(&s, "list_folder", r#"{"folder":"margin-docs"}"#);
    for (name, text) in docs::DOCS {
        assert!(text.starts_with("# ") && list.contains(&format!("id: margin-docs/{name}")), "{name}");
        assert!(tool(&s, "read_document", &format!(r#"{{"id":"margin-docs/{name}"}}"#)).ends_with(text.trim()), "{name}");
    }
    assert_eq!(tool(&s, "read_document", r#"{"id":"Margin-Docs/Assistants"}"#), tool(&s, "read_document", r#"{"id":"margin-docs/assistants.md"}"#));
    assert_eq!(tool(&s, "read_document", r#"{"id":"margin-docs/"}"#), list);
    assert!(tool(&s, "read_document", r#"{"id":"margin-docs/nope.md"}"#).contains("没有「nope.md」"));
    assert_eq!(tools::label(&s, &call("r", "read_document", r#"{"id":"margin-docs/memory.md"}"#)), "读取内置说明");
    assert_eq!(tools::label(&s, &call("r", "list_folder", r#"{"folder":"margin-docs"}"#)), "查看内置说明");
    // 提示词里不再说 margin-docs/ 用不了；配了电脑时整句「暂不可用」都没有。
    let sys = prompt::system(&s);
    assert!(sys.contains("(such as your computer) is not available yet") && !sys.contains("margin-docs/) is not"));
    assert!(!prompt::system(&Shelf { computer: true, ..shelf() }).contains("is not available yet"));
}
