//! Agent 核心的系统提示词，几层的顺序固定（越稳定的越靠前，前缀才吃得到缓存）：
//! 1. 基础提示词 `prompt/base.md`（英文，编进 App，用户看不到也改不了），填上 `{{name}}`（助手的名字）和 `{{model}}`（用户选的模型的显示名）；
//! 2. 工具段：这次有哪些工具、怎么用，几组工具哪些要先 `load_tools`（`deferred::listing`）；
//! 3. 运行时文件：助手的名字，`SOUL.md`、`IDENTITY.md`、`USER.md`、`MEMORY.md`（`crate::files`）和空间的 `SPACE.md`；空的写 (empty)，
//!    每份太长只放开头，提示用 `read_file` 读全文。用户和助手都能改，所以排在工具后面；
//! 4. 现场：空间概况（篇数和最近改过的几篇，带标识）、这句话附带的资源（只给个开头，要更多自己去读）。
//!
//! 不放时间：用户的每句话自己带时间标签（`Shelf::stamp`，Agent 拼消息时加）。
//!
//! 占位符只在基础提示词里换：运行时文件、文档里写的 `{{…}}` 原样留着。基础提示词以外的几层也用英文，文档标题照样写成《》。
use super::tools::SPACE_MD;
use super::{Attached, Shelf, clip};

/// 基础提示词（v2）。
pub const BASE: &str = include_str!("prompt/base.md");
/// 系统提示词里的 `SPACE.md` 最多放几个字。
pub const GUIDE: usize = 2000;
/// 系统提示词里的 `SOUL.md`、`IDENTITY.md`、`USER.md` 各最多放几个字。
pub const FILE: usize = 2000;
/// 系统提示词里的 `MEMORY.md` 最多放几个字（记忆要整份放进来，给得多些）。
pub const MEMORY: usize = 4000;

/// 第 1 层：基础提示词，填好名字和模型。
pub fn base(shelf: &Shelf) -> String {
    let model = if shelf.model.trim().is_empty() { "an AI model" } else { shelf.model.trim() };
    let base = BASE.replace("{{name}}", shelf.name()).replace("{{model}}", model);
    if shelf.computer { return base; }
    // 没配电脑：环境里那一行去掉（别处提到电脑的话留着，工具段会说它这次用不了）。
    base.lines().filter(|l| !l.starts_with(COMPUTER_LINE)).map(|l| format!("{l}\n")).collect()
}
/// 基础提示词「Your Environment」里讲电脑的那一行的开头。
pub const COMPUTER_LINE: &str = "- Your computer:";

/// 第 2 层：工具（读的、写的都有；难撤销的几样由应用先问用户）。
pub const TOOLS: &str = "## Tools in This Conversation\n\
        Only the tools in this request's tool list exist right now, plus the deferred namespaces listed at the end of this section \
        (call load_tools to get their tools).{missing}\n\n\
        To look around the space: list_folder (folders and an overview of the space), search (find documents, or search inside one), \
        read_document (read a document, or SPACE.md), list_tasks (tasks and reminders), backlinks (who links to a document), list_trash (recently deleted). \
        When you need what is in a document, look it up and read it first; never make up content the documents don't have. \
        Calls that don't depend on each other can go in the same round.\n\n\
        You can also change the space. Edit document bodies with insert_blocks (add new blocks), update_blocks (rewrite or delete blocks) \
        and replace_text (swap words only); create_document makes a new document; create_folder, move, rename, trash and restore manage folders and documents. \
        SPACE.md can be edited with the first three as well. Read before you edit and use the block ids you read; new blocks carry no block id, \
        and a <keep/> left as it is keeps that block untouched. Use replace_text to change a few words and update_blocks to rewrite whole blocks. \
        Don't change anything the user didn't ask you to change, and afterwards say briefly what you changed.\n\n\
        Runtime files (SPACE.md, SOUL.md, IDENTITY.md, USER.md, MEMORY.md) are plain text: read one with read_file and change it with edit_file \
        (replace the whole file, swap words, or append a line). Your name and avatar are set in the app, not in IDENTITY.md. \
        To remember something, append one line to MEMORY.md with edit_file; to recall, load the memory namespace and use memory_search, \
        which searches MEMORY.md and your earlier conversations with the user in this space. read_conversation (also in the memory namespace) \
        pages back through this conversation's original turns, including the ones compacted into a summary.\n\n\
        Moving documents or folders to the trash, and deleting five or more blocks in one update_blocks call, first show the user a confirmation card. \
        Just make the call; the app asks for you. If the user declines, the result says so: leave it undone and don't try another way around it.\n\n\
        When the user asks for a picture, use generate_image: write the prompt as English tags, pass me=true when you draw yourself, \
        and pass doc and a position to put it in a document (otherwise it appears in the conversation). Each image takes a while and spends the user's credits, \
        so don't draw unless asked.\n";

/// 一份运行时文件在系统提示词里的样子：空的写 (empty)，太长只放开头。
fn section(name: &str, text: &str, cap: usize, about: &str) -> String {
    let t = text.trim();
    if t.is_empty() { return format!("\n### {name}\n(empty)\n"); }
    let mut s = format!("\n### {name}\n{about}{}\n", clip(t, cap));
    if t.chars().count() > cap { s += &format!("\n({name} is long and this is only the beginning; read all of it with read_file(\"{name}\").)\n"); }
    s
}

/// 第 2 层整段：说明，加上几组工具（延迟加载的标出来）。
pub fn tools(shelf: &Shelf) -> String {
    // 基础提示词里提到、这次还没有的（没配电脑时的电脑、还没做的 margin-docs/）：说清楚用不了。
    let missing: Vec<&str> = [(!shelf.computer).then_some("your computer"), Some("margin-docs/")].into_iter().flatten().collect();
    let missing = if missing.is_empty() { String::new() } else {
        format!(" Anything else these instructions mention that is in neither (such as {}) is not available yet: don't claim to use it, and tell the user plainly when a task needs it.", missing.join(" or "))
    };
    let mut s = TOOLS.replace("{missing}", &missing);
    if shelf.computer { s += "\nYour computer is a remote Linux sandbox: load the computer namespace, then run commands with computer_exec and move files with computer_read_file and computer_write_file. Each conversation has its own working directory there; relative paths start from it. Command output is cut to its beginning and end when long.\n"; }
    format!("{s}\nTool namespaces:\n{}", super::deferred::listing(shelf))
}

/// 第 3 层：运行时文件。
pub fn files(shelf: &Shelf) -> String {
    use crate::files::{IDENTITY, MEMORY as MEMORY_MD, SOUL, USER};
    let f = &shelf.files;
    let mut s = format!("## Your Runtime Files\nYour name is {}.\n", shelf.name());
    s += &section(SOUL, &f.soul, FILE, "");
    s += &section(IDENTITY, &f.identity, FILE, "");
    s += &section(USER, &f.user, FILE, "");
    s += &section(MEMORY_MD, &f.memory, MEMORY, "");
    s += &section(SPACE_MD, &shelf.guide, GUIDE, "What the user wrote for you about this space:\n\n");
    s
}

/// 标题，没起名是 Untitled。
fn title(t: &str) -> &str { if t.trim().is_empty() { "Untitled" } else { t.trim() } }

/// 第 4 层：现场。
pub fn context(shelf: &Shelf) -> String {
    let mut s = String::from("## Right Now\n");
    let space = if shelf.space.trim().is_empty() { "The space".to_owned() } else { format!("The space \"{}\"", shelf.space.trim()) };
    let n = shelf.docs.len();
    s += &format!("{space} has {n} document{}", if n == 1 { "" } else { "s" });
    let recent = shelf.recent(15);
    if recent.is_empty() { s += ".\n"; } else {
        s += ". Recently edited:\n";
        for d in recent { s += &format!("- 《{}》(id: {})\n", title(&d.title), d.id); }
    }
    if shelf.attached.is_empty() { s += "\nThe user attached nothing to this message; they are most likely asking about the whole space.\n"; }
    for a in &shelf.attached {
        s += "\n";
        match a {
            Attached::Folder { id, name, docs } => {
                s += &format!("The user attached the folder \"{}\" (id: {id}), which holds {} documents:\n", title(name), docs.len());
                for id in docs.iter().take(30) { s += &format!("- 《{}》(id: {id})\n", title(&shelf.find(id).map(|d| d.title.clone()).unwrap_or_default())); }
                if docs.len() > 30 { s += "- … (list_folder shows the rest)\n"; }
            }
            Attached::Doc(f) => match &f.picked {
                Some(p) => s += &format!("The user attached these blocks from 《{}》(id: {}):\n\n{}\n\nRead the rest of the document with read_document.\n", title(&f.title), f.id, clip(p, 6000)),
                None => s += &format!("The user attached 《{}》(id: {}). It begins:\n\n{}\n\nRead the whole document with read_document.\n", title(&f.title), f.id, clip(&f.markdown, 1500)),
            },
        }
    }
    s
}

/// 整份系统提示词：四层照顺序，空行隔开。
pub fn system(shelf: &Shelf) -> String {
    [base(shelf), tools(shelf), files(shelf), context(shelf)].iter().map(|s| s.trim_end()).collect::<Vec<_>>().join("\n\n") + "\n"
}
