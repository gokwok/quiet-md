//! Agent 核心的系统提示词，几层的顺序固定（越稳定的越靠前，前缀才吃得到缓存）：
//! 1. 基础提示词 `prompt/base.md`（英文，编进 App，用户看不到也改不了），填上 `{{name}}`（助手的名字）和 `{{model}}`（用户选的模型的显示名）；
//! 2. 工具段：这次有哪些工具、怎么用；
//! 3. 用户能改的：助手的名字和设定、空间的 `SPACE.md`（太长只放开头，全文用 `read_document("SPACE.md")`）；
//! 4. 现场：空间概况（篇数和最近改过的几篇，带标识）、这句话附带的资源（只给个开头，要更多自己去读）。
//!
//! 占位符只在基础提示词里换：设定、`SPACE.md`、文档里写的 `{{…}}` 原样留着。基础提示词以外的几层也用英文，文档标题照样写成《》。
use super::{Attached, Permission, Shelf, clip};

/// 基础提示词（v2）。
pub const BASE: &str = include_str!("prompt/base.md");
/// 系统提示词里的 `SPACE.md` 最多放几个字。
pub const GUIDE: usize = 2000;

/// 第 1 层：基础提示词，填好名字和模型。
pub fn base(shelf: &Shelf) -> String {
    let model = if shelf.model.trim().is_empty() { "an AI model" } else { shelf.model.trim() };
    BASE.replace("{{name}}", shelf.name()).replace("{{model}}", model)
}

/// 第 2 层：工具。
pub fn tools(shelf: &Shelf) -> String {
    let mut s = String::from("## Tools in This Conversation\n\
        Only the tools in this request's tool list exist right now. Anything else these instructions mention that is not in the list \
        (such as memory_search, read_conversation, load_tools, your computer, margin-docs/, or runtime files other than SPACE.md) is not available yet: \
        don't claim to use it, and tell the user plainly when a task needs it.\n\n\
        To look around the space: list_folder (folders and an overview of the space), search (find documents, or search inside one), \
        read_document (read a document, or SPACE.md), list_tasks (tasks and reminders), backlinks (who links to a document), list_trash (recently deleted). \
        When you need what is in a document, look it up and read it first; never make up content the documents don't have. \
        Calls that don't depend on each other can go in the same round.\n");
    s += if shelf.permission == Permission::Write {
        "\nIn this conversation you can change the space. Edit document bodies with insert_blocks (add new blocks), update_blocks (rewrite or delete blocks) \
        and replace_text (swap words only); create_document makes a new document; create_folder, move, rename, trash and restore manage folders and documents. \
        SPACE.md can be edited with the first three as well. Read before you edit and use the block ids you read; new blocks carry no block id, \
        and a <keep/> left as it is keeps that block untouched. Use replace_text to change a few words and update_blocks to rewrite whole blocks. \
        Don't change anything the user didn't ask you to change, and afterwards say briefly what you changed.\n\n\
        When the user asks for a picture, use generate_image: write the prompt as English tags, pass me=true when you draw yourself, \
        and pass doc and a position to put it in a document (otherwise it appears in the conversation). Each image takes a while and spends the user's credits, \
        so don't draw unless asked.\n"
    } else { "\nThis conversation is read-only: you cannot change documents. If the user asks for a change, tell them to switch the conversation to \"Can edit\".\n" };
    s
}

/// 第 3 层：用户能改的（助手的名字和设定、`SPACE.md`）。
pub fn files(shelf: &Shelf) -> String {
    let mut s = format!("## Your Persona\nYour name is {}.\n", shelf.name());
    let desc = shelf.assistant.description.trim();
    if !desc.is_empty() { s += &format!("\n{desc}\n"); }
    let guide = shelf.guide.trim();
    if !guide.is_empty() {
        s += &format!("\n## SPACE.md\nWhat the user wrote for you about this space:\n\n{}\n", clip(guide, GUIDE));
        if guide.chars().count() > GUIDE { s += "\n(SPACE.md is long and this is only the beginning; read all of it with read_document(\"SPACE.md\").)\n"; }
    }
    s
}

/// 标题，没起名是 Untitled。
fn title(t: &str) -> &str { if t.trim().is_empty() { "Untitled" } else { t.trim() } }

/// 第 4 层：现场。
pub fn context(shelf: &Shelf) -> String {
    let mut s = String::from("## Right Now\n");
    if let Some((y, m, d, h, min)) = shelf.now { s += &format!("It is now {y}-{m:02}-{d:02} {h:02}:{min:02}.\n"); }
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
