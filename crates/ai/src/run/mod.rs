//! 助手的一次 run：接到一句话，由选定的核心一步步驱动到说完。
//!
//! 核心不碰网络、不碰文档库（sans-IO）：宿主把这次要的素材备成快照（`Shelf`），核心拼出请求体（`Act::Ask`），
//! 宿主发出去、把模型说的交回来（`Reply`）；核心要调工具就交出调用（`Act::Use`），宿主照 `tools` 执行、把结果交回来；
//! 直到核心说完（`Act::Finish`）。宿主一路把核心报的步骤和文字放给界面看，用户随时可以停。
//!
//! 两个核心：
//! - 酒馆（`tavern`）：照酒馆预设拼一次请求，模型说完就完，不调工具；
//! - Agent（`agent`）：ReAct 式循环，带只读的文档工具（`tools`：列文件夹、搜索、读文档、待办、反向链接、回收站），
//!   自己决定读什么、读几轮。正文用 `fdl_core::dialect` 读出，块带短号；一次 run 的短号记在 `Shelf::refs`，各工具一致。
//!   还有写的工具（`write`：改正文、新建、移动、改名、删除、恢复），在主线程上照 `write::Host` 落到文档库里，
//!   改了什么记进改动日志（`changes`），挂在那一轮回复上，可以回滚。没有只读：难撤销的几样（`write::confirm`）核心先交出 `Act::Confirm`，
//!   宿主问用户，同意了才执行，不同意（或者用户停了）就把「用户没同意」当结果交回模型。
//!
//! 每次都带上：空间的 `SPACE.md`、用的那个助手（名字和设定）、这句话附带的资源（`Resource`：文件夹、文档、文档里的几块）。
//! 素材怎么填由核心自己定：酒馆把能塞的一次塞进去，Agent 只给个开头、要更多自己去读。
//! 对话记录（`chat`）和核心无关，两个核心共用。
pub mod agent;
pub mod changes;
pub mod chat;
pub mod compact;
pub mod deferred;
pub mod docs;
pub mod prompt;
pub mod tavern;
pub mod tools;
pub mod write;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use fdl_core::dialect::Refs;
use fdl_core::model::{Block, Document};
use serde_json::Value;

pub use crate::assistants::Kind;
pub use crate::tavern::assemble::Identity;
pub use crate::tavern::preset::Role;

/// 一句话附带的资源：一个文件夹、一篇文档、一篇文档里的几块。默认的照从哪儿进来（文档页是这篇，选中块是这几块，
/// 文件夹页是这个文件夹，主页什么都不带：整个空间本来就是范围），也可以 @ 进来、删掉。
/// 块的标识不跨启动，选中的内容（Markdown）记在资源里。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resource { Folder { id: String }, Document { id: String }, Blocks { doc: String, blocks: Vec<String>, text: String } }

impl Resource {
    /// 是哪篇文档里的（文件夹不是）。
    pub fn doc(&self) -> Option<&str> { match self { Resource::Folder { .. } => None, Resource::Document { id } | Resource::Blocks { doc: id, .. } => Some(id) } }
}

/// 文档库里的一篇（快照）。`text` 是纯文字正文，搜索和片段用；要块（读、在一篇里搜、待办）找 `Shelf::document`。
/// `parent` 是它挂在哪个文件夹或哪篇文档下面，`folder` 是那个文件夹的名字。`links` 是它 @ 了哪些文档（标识和那一行的字）。
#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub id: String,
    pub title: String,
    pub folder: Option<String>,
    pub parent: Option<String>,
    pub created: u64,
    pub modified: u64,
    pub tags: Vec<String>,
    pub links: Vec<(String, String)>,
    pub text: Arc<str>,
}

/// 一个文件夹：`parent` 是上一层文件夹。
#[derive(Clone, Debug, Default)]
pub struct Folder { pub id: String, pub name: String, pub parent: Option<String> }

/// 最近删除里的一样：文档或文件夹。
#[derive(Clone, Debug, Default)]
pub struct Trashed { pub id: String, pub title: String, pub deleted: u64, pub folder: bool }

/// 读一篇文档的块：宿主给的读法（后台线程上调），读过的留着，同一次 run 里块的标识不变，短号才对得上。
#[derive(Clone, Default)]
pub struct Library {
    load: Option<Arc<dyn Fn(&str) -> Option<Document> + Send + Sync>>,
    cache: Arc<Mutex<HashMap<String, Arc<Document>>>>,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("Library") }
}

impl Library {
    pub fn new(load: impl Fn(&str) -> Option<Document> + Send + Sync + 'static) -> Library { Library { load: Some(Arc::new(load)), cache: Default::default() } }
    /// 这篇已经在手上（比如编辑器里开着、可能还没存的那篇）：就用它。
    pub fn put(&self, id: &str, doc: Document) { self.cache.lock().unwrap().insert(id.to_owned(), Arc::new(doc)); }
    /// 已经在手上的（不去读）。
    pub fn cached(&self, id: &str) -> Option<Arc<Document>> { self.cache.lock().unwrap().get(id).cloned() }
    pub fn forget(&self, id: &str) { self.cache.lock().unwrap().remove(id); }
    pub fn get(&self, id: &str) -> Option<Arc<Document>> {
        if let Some(d) = self.cache.lock().unwrap().get(id) { return Some(d.clone()); }
        let doc = Arc::new((self.load.as_ref()?)(id)?);
        Some(self.cache.lock().unwrap().entry(id.to_owned()).or_insert(doc).clone())
    }
}

/// 附带的一篇（或里面的几块）：完整的 Markdown，选中的块（Markdown）。
#[derive(Clone, Debug, Default)]
pub struct Focus { pub id: String, pub title: String, pub markdown: String, pub picked: Option<String> }

/// 宿主照 `Resource` 备好的一样：文件夹是标识、名字和里面的文档（标识），文档和块是 `Focus`。
#[derive(Clone, Debug)]
pub enum Attached { Folder { id: String, name: String, docs: Vec<String> }, Doc(Focus) }

/// 宿主在 run 开始时备好的素材。
#[derive(Clone, Debug, Default)]
pub struct Shelf {
    pub space: String,
    /// 空间的 `SPACE.md`（用户写给助手看的空间说明），没有是空的。
    pub guide: String,
    /// 用的那个助手：名字和设定（`SOUL.md`，酒馆核心填进 `{{description}}`）。
    pub assistant: Identity,
    /// 用的那个助手的标识（运行时文件按它找，`files`）。
    pub who: String,
    /// 助手的运行时文件（`USER.md`、`SOUL.md`、`IDENTITY.md`、`MEMORY.md`），run 开始时读的；助手改了跟着换。
    pub files: crate::files::Files,
    /// 配了电脑没有（`crate::computer`）：没配时没有 `computer` 这组工具，基础提示词里也不提电脑。
    pub computer: bool,
    /// 这个助手在这个空间里以前的对话（不含这一段），最近的在前；`memory_search` 在里面找。
    pub past: Vec<Past>,
    /// 这一段对话之前说过的（和交给核心的 `history` 一样，`#` 从 1 起），`read_conversation` 往前翻原文用。
    pub conversation: Arc<Vec<Turn>>,
    /// 这一段记着的总结（`compact`）：对得上 `history` 的才用。
    pub summary: Option<compact::Summary>,
    pub docs: Vec<Doc>,
    pub folders: Vec<Folder>,
    /// 最近删除，新删的在前。
    pub trash: Vec<Trashed>,
    /// 文档的块。
    pub library: Library,
    /// 这次 run 的块短号（`[b12]`），所有工具共用，写的工具也照它找块。
    pub refs: Arc<Mutex<Refs>>,
    /// 这句话附带的资源（照 `Resource` 的顺序；找不到的不在）。
    pub attached: Vec<Attached>,
    /// 用户选的模型的显示名（填进基础提示词的 `{{model}}`）。
    pub model: String,
    /// 现在（unix 秒，0 是不知道）和设备的时区：IANA 名字（`Asia/Taipei`，不知道是空的）、现在离 UTC 几秒。
    /// 用户的每句话照它标上时间（`stamp`），系统提示词里不放时间，前缀才稳定。整段对话按现在的偏移算（夏令时前后的旧话会差一小时）。
    pub now: u64,
    pub zone: String,
    pub offset: i64,
}

impl Shelf {
    pub fn find(&self, id: &str) -> Option<&Doc> { self.docs.iter().find(|d| d.id == id) }
    pub fn folder(&self, id: &str) -> Option<&Folder> { self.folders.iter().find(|f| f.id == id) }
    /// `SPACE.md` 按 Markdown 读成的块（读过的留着，短号才对得上）。
    pub fn space_doc(&self) -> Arc<Document> {
        if let Some(d) = self.library.cached(tools::SPACE_MD) { return d; }
        self.library.put(tools::SPACE_MD, fdl_core::markdown::parse_file(&self.guide, "", None));
        self.library.cached(tools::SPACE_MD).unwrap_or_default()
    }
    /// 一篇文档的块（读不出来是 None：不在文档库里、还没下载……）。
    pub fn document(&self, id: &str) -> Option<Arc<Document>> { self.find(id)?; self.library.get(id) }
    /// `id`（文档或文件夹）是不是在 `under`（文件夹或文档）下面，隔几层都算。
    pub fn inside(&self, id: &str, under: &str) -> bool {
        let up = |x: &str| self.find(x).and_then(|d| d.parent.clone()).or_else(|| self.folder(x).and_then(|f| f.parent.clone()));
        let mut at = up(id);
        for _ in 0..64 { match at { Some(p) if p == under => return true, Some(p) => at = up(&p), None => return false } }
        false
    }
    /// 文件夹的路径：「工作 / 周报」。
    pub fn path(&self, folder: &str) -> String {
        let mut names = vec![];
        let mut at = self.folder(folder);
        while let Some(f) = at { names.push(f.name.as_str()); if names.len() > 64 { break; } at = f.parent.as_deref().and_then(|p| self.folder(p)); }
        names.reverse();
        names.join(" / ")
    }
    /// 最近改过的几篇。
    pub fn recent(&self, n: usize) -> Vec<&Doc> {
        let mut v: Vec<&Doc> = self.docs.iter().collect();
        v.sort_by_key(|d| std::cmp::Reverse(d.modified));
        v.truncate(n);
        v
    }
    /// 附带的这篇（完整的 Markdown）。
    pub fn focus(&self, id: &str) -> Option<&Focus> { self.attached.iter().find_map(|a| match a { Attached::Doc(f) if f.id == id => Some(f), _ => None }) }
    /// 某一刻在设备时区里的年、月、日、时、分。
    pub fn civil(&self, at: u64) -> (i64, u32, u32, u32, u32) { fdl_core::time::civil_at(at as i64, self.offset) }
    /// 用户一句话的时间标签：`[Sat 2026-11-28 21:24 Asia/Taipei]`（没有时区名写偏移，如 `UTC+08:00`）；不知道时间（0）是空的。
    pub fn stamp(&self, at: u64) -> String {
        if at == 0 { return String::new(); }
        let (y, m, d, h, min) = self.civil(at);
        let day = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][fdl_core::time::weekday(y, m, d) as usize];
        let zone = if self.zone.trim().is_empty() {
            let o = self.offset.abs() / 60;
            format!("UTC{}{:02}:{:02}", if self.offset < 0 { '-' } else { '+' }, o / 60, o % 60)
        } else { self.zone.trim().to_owned() };
        format!("[{day} {y}-{m:02}-{d:02} {h:02}:{min:02} {zone}]")
    }
    /// 助手的名字，没起名是「Margin」。
    pub fn name(&self) -> &str { if self.assistant.name.trim().is_empty() { "Margin" } else { self.assistant.name.trim() } }
}

/// 以前的一段对话：标识、标题和说过的话（照顺序）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Past { pub id: String, pub title: String, pub turns: Vec<Turn> }

/// 之前的对话（按顺序，不含这次的话）。`at`：说的时候（unix 秒，0 是不知道），Agent 给用户的话标时间用。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn { pub role: Role, pub text: String, pub at: u64 }

/// 模型要调的一个工具：`args` 是它给的 JSON 原文。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call { pub id: String, pub name: String, pub args: String }

/// 模型这一轮说完的：文字和要调的工具。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reply { pub text: String, pub calls: Vec<Call> }

/// 核心下一步要宿主做的。
#[derive(Debug)]
pub enum Act {
    /// 发这个请求体（不含 `model`、`stream`，宿主补）。
    Ask(Value),
    /// 执行这些工具（`tools::run`），结果交回 `Core::results`。
    Use(Vec<Call>),
    /// 这一样要用户先点头（`write::confirm`）：给用户看 `summary`，答案交回 `Core::confirmed`。用户停了就当不同意。
    Confirm { call: Call, summary: String },
    /// 之前的对话太长：先把这个总结请求发给模型（不预览、不给工具），收齐的文字照 `Pending::done` 做成总结记进对话，再交回 `Core::compacted`。
    Compact(compact::Pending),
    /// 说完了：最终的原文（存下来的样子）。
    Finish(String),
}

/// 成形后的一段：存下来的原文和显示的块。
#[derive(Clone, Debug, Default)]
pub struct Shaped { pub stored: String, pub blocks: Vec<Block> }

/// 驱动 run 的核心。整个 run 在宿主的后台线程上跑，所以要 `Send`。
pub trait Core: Send {
    /// 开始：拼第一份请求。
    fn begin(&mut self, input: &str, history: &[Turn], shelf: &Shelf) -> Act;
    /// 模型这一轮说完了。
    fn reply(&mut self, shelf: &Shelf, reply: Reply) -> Act;
    /// 工具的结果（和 `Act::Use` 的顺序一样）。
    fn results(&mut self, shelf: &Shelf, results: Vec<(Call, String)>) -> Act;
    /// 用户对 `Act::Confirm` 的答案：同意了交出 `Act::Use` 执行它，不同意就跳过、接着往下。
    fn confirmed(&mut self, shelf: &Shelf, call: Call, yes: bool) -> Act;
    /// `Act::Compact` 的结果：总结成了是 `Some`（宿主已经记下），没成是 `None`（这次不压缩）。不交出 `Act::Compact` 的核心用不着。
    fn compacted(&mut self, _shelf: &Shelf, _summary: Option<compact::Summary>) -> Act { Act::Finish(String::new()) }
    /// 流式文字里已经稳了的前缀到哪（字节）：预览只成形这一段，免得半截的格式闪一下。
    fn settled(&self, raw: &str) -> usize;
    /// 原文变成存下来的样子和显示的块。`id` 给块编号用。
    fn shape(&mut self, raw: &str, id: &str, preview: bool) -> Shaped;
}

/// 截到 `n` 个字，截了在末尾加「…」。
pub fn clip(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) { Some((i, _)) => format!("{}…", &s[..i]), None => s.to_owned() }
}

/// 长文按字数取头尾：开头 `head` 字，结尾 `tail` 字，中间省掉。
pub fn ends(s: &str, head: usize, tail: usize) -> String {
    let n = s.chars().count();
    if n <= head + tail { return s.to_owned(); }
    let a: String = s.chars().take(head).collect();
    let b: String = s.chars().skip(n - tail).collect();
    format!("{a}\n\n[……中间省略 {} 字……]\n\n{b}", n - head - tail)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod write_tests;
