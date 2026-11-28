//! 助手的运行时文件：塑造助手是谁、知道什么的几份纯文本，用户和助手都能改，每次 run 注进系统提示词（`run::prompt`）。
//! 都在全局库（`global`）里，跟着它走 iCloud：
//! - `USER.md`：用户是谁（名字、怎么称呼、在意什么），全局一份，放在全局库根目录；
//! - `SOUL.md`：这个助手的性格和语气（原来助手的「设定」）；
//! - `IDENTITY.md`：这个助手是谁：角色、气质、标志 emoji 几栏（`Identity`），加上别的文字；名字、头像仍以 `assistants.json` 为准；
//! - `MEMORY.md`：这个助手记下的长期记忆。
//!
//! 后三份每个助手一份，放在 `assistants/<标识>/`。空间的 `SPACE.md` 不在这里（`space_md`），但对助手来说是同一类文件。
//! 谁最后改的（用户在设置里，还是助手用 `edit_file`）记在旁边的小账里（`write_by`、`edited`），设置页的卡片上看。
//! 新助手的 `SOUL.md`、`MEMORY.md` 有只放小标题的初稿（`template`），只剩小标题的算没写（`blank`）。
//! 迁移（`migrate`）：旧的助手「设定」搬进它的 `SOUL.md`（已经有内容的不盖），字段从 `assistants.json` 里去掉；
//! 还没有 `USER.md` 时拿写作设置里选中的人设当初稿。
use std::io;
use std::path::{Path, PathBuf};

use fdl_core::file_io;

use crate::assistants::Assistants;
use crate::tavern::library::{self, Settings};

pub const USER: &str = "USER.md";
pub const SOUL: &str = "SOUL.md";
pub const IDENTITY: &str = "IDENTITY.md";
pub const MEMORY: &str = "MEMORY.md";
/// 助手的几份（全局的 `USER.md` 除外）。
pub const OWN: [&str; 3] = [SOUL, IDENTITY, MEMORY];

/// 认得的文件名（不分大小写）→ 规范的写法。
pub fn name(s: &str) -> Option<&'static str> { [USER, SOUL, IDENTITY, MEMORY].into_iter().find(|n| n.eq_ignore_ascii_case(s.trim())) }

/// 这个助手的文件夹；标识里有路径的字是 `None`（不出全局库）。
fn own_dir(dir: &Path, assistant: &str) -> Option<PathBuf> {
    let ok = !assistant.is_empty() && !assistant.contains(['/', '\\']) && assistant != "." && assistant != "..";
    ok.then(|| dir.join("assistants").join(assistant))
}

/// 一份文件放哪：`USER.md` 在全局库根目录，别的在助手自己的文件夹。
pub fn path(dir: &Path, assistant: &str, file: &str) -> Option<PathBuf> {
    let file = name(file)?;
    if file == USER { Some(dir.join(USER)) } else { Some(own_dir(dir, assistant)?.join(file)) }
}

/// 读出来；没有、读不了是空的。
pub fn read(dir: &Path, assistant: &str, file: &str) -> String {
    path(dir, assistant, file).and_then(|p| file_io::read(p).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

pub fn write(dir: &Path, assistant: &str, file: &str, text: &str) -> io::Result<()> {
    let p = path(dir, assistant, file).ok_or_else(|| io::Error::other(format!("不认得的文件：{file}")))?;
    library::write(&p, text.as_bytes())
}

/// 谁最后改的一份：用户在设置里改的，还是助手自己用 `edit_file` 改的。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By { User, Assistant }

/// 记谁改的那份小账（文件名 → `{by, at}`）：助手的几份记在它文件夹的 `edits.json`，`USER.md` 记在全局库根目录的 `USER.edits.json`。
fn edits_path(dir: &Path, assistant: &str, file: &str) -> Option<PathBuf> {
    if name(file)? == USER { Some(dir.join("USER.edits.json")) } else { Some(own_dir(dir, assistant)?.join("edits.json")) }
}
fn edits(p: &Path) -> serde_json::Map<String, serde_json::Value> {
    file_io::read(p).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}
fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

/// 同 `write`，顺带记下是谁改的、什么时候（小账写不成不算失败）。
pub fn write_by(dir: &Path, assistant: &str, file: &str, text: &str, by: By) -> io::Result<()> {
    write(dir, assistant, file, text)?;
    let (Some(p), Some(file)) = (edits_path(dir, assistant, file), name(file)) else { return Ok(()) };
    let mut all = edits(&p);
    all.insert(file.to_owned(), serde_json::json!({ "by": if by == By::User { "user" } else { "assistant" }, "at": now() }));
    if let Ok(bytes) = serde_json::to_vec_pretty(&all) { let _ = library::write(&p, &bytes); }
    Ok(())
}

/// 最后一次改：什么时候（Unix 秒）、谁改的。小账里没有（迁移、复制来的，旧版本写的）就按文件的修改时间、不知道是谁；文件不在是 `None`。
pub fn edited(dir: &Path, assistant: &str, file: &str) -> Option<(u64, Option<By>)> {
    let modified = path(dir, assistant, file).and_then(|p| file_io::metadata(p).ok()).and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
    let noted = edits_path(dir, assistant, file).map(|p| edits(&p)).and_then(|all| all.get(name(file)?).cloned());
    // 小账比文件旧（别的版本、别的设备改过，没记账）：不认。
    let noted = noted.and_then(|v| Some((v.get("at")?.as_u64()?, match v.get("by")?.as_str()? { "user" => By::User, _ => By::Assistant })))
        .filter(|(at, _)| modified.is_none_or(|m| m <= at + 5));
    match (noted, modified) {
        (Some((at, by)), _) => Some((at, Some(by))),
        (None, Some(m)) => Some((m, None)),
        (None, None) => None,
    }
}

/// 新助手的几份初稿（只有小标题）：`SOUL.md` 最后一句叫助手改了它就告诉用户。别的没有初稿。
pub fn template(file: &str, english: bool) -> &'static str {
    match (name(file), english) {
        (Some(SOUL), false) => "# 性格\n\n# 说话的方式\n\n# 不做的事\n\n如果你改了这份文件，告诉用户。\n",
        (Some(SOUL), true) => "# Personality\n\n# How You Talk\n\n# What You Won't Do\n\nIf you change this file, tell the user.\n",
        (Some(MEMORY), false) => "# 关于用户\n\n# 约定和偏好\n\n# 进行中的事\n",
        (Some(MEMORY), true) => "# About the User\n\n# Agreements and Preferences\n\n# Ongoing\n",
        _ => "",
    }
}

/// 有没有写东西：只剩小标题、初稿那句话的算没写。
pub fn blank(text: &str) -> bool {
    let fixed = [template(SOUL, false), template(SOUL, true)].map(|t| t.lines().last().unwrap_or_default());
    text.lines().map(str::trim).all(|l| l.is_empty() || l.starts_with('#') || fixed.contains(&l))
}

/// 复制一个助手的几份给另一个（复制助手时）：那边已有的不盖。
pub fn copy(dir: &Path, from: &str, to: &str) -> io::Result<()> {
    for f in OWN {
        let text = read(dir, from, f);
        if !text.is_empty() && read(dir, to, f).is_empty() { write(dir, to, f, &text)?; }
    }
    Ok(())
}

/// 删掉一个助手的几份和它的文件夹（删助手时）；文件夹里还有别的就留着。
pub fn remove(dir: &Path, assistant: &str) -> io::Result<()> {
    let Some(d) = own_dir(dir, assistant) else { return Ok(()) };
    for f in OWN.into_iter().chain(["edits.json"]) {
        match file_io::remove_file(d.join(f)) { Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e), _ => {} }
    }
    let _ = std::fs::remove_dir(&d);
    Ok(())
}

/// 一次 run 用的那几份（快照）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files { pub user: String, pub soul: String, pub identity: String, pub memory: String }

impl Files {
    pub fn load(dir: &Path, assistant: &str) -> Files {
        Files { user: read(dir, assistant, USER), soul: read(dir, assistant, SOUL), identity: read(dir, assistant, IDENTITY), memory: read(dir, assistant, MEMORY) }
    }
    pub fn get(&self, file: &str) -> Option<&str> {
        Some(match name(file)? { USER => &self.user, SOUL => &self.soul, IDENTITY => &self.identity, _ => &self.memory })
    }
    pub fn set(&mut self, file: &str, text: String) {
        match name(file) { Some(USER) => self.user = text, Some(SOUL) => self.soul = text, Some(IDENTITY) => self.identity = text, Some(_) => self.memory = text, None => {} }
    }
}

/// `IDENTITY.md` 的几栏：名字、角色（名字下面那行）、气质、标志（一个 emoji），其余原样留着（`notes`）。
/// 写出来是 `- **Name:** …` 这样的列表（英文键，模型和旧版都读得懂）；读的时候中英文的键、`**加粗**`、全角冒号都认。
/// 名字以 `assistants.json` 为准：设置页打开时换成那边的，用户在这里改了再写回去。
/// 没有一栏、只有一行字的旧文件：那行算气质；多行的整段留在 `notes`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity { pub name: String, pub character: String, pub vibe: String, pub emoji: String, pub notes: String }

impl Identity {
    pub fn parse(text: &str) -> Identity {
        let mut id = Identity::default();
        let mut rest = Vec::new();
        let mut found = false;
        for line in text.lines() {
            let l = line.trim().trim_start_matches(['-', '*', '•']).trim().replace("**", "");
            let field = l.split_once([':', '：']).and_then(|(k, v)| {
                let k = k.trim().to_lowercase();
                let slot = match k.as_str() {
                    "name" | "名字" => &mut id.name,
                    "character" | "creature" | "角色" | "是什么" => &mut id.character,
                    "vibe" | "气质" => &mut id.vibe,
                    "emoji" | "signature emoji" | "标志" => &mut id.emoji,
                    _ => return None,
                };
                Some((slot, v.trim().to_owned()))
            });
            match field { Some((slot, v)) => { *slot = v; found = true; } None => rest.push(line) }
        }
        let notes = rest.join("\n").trim().to_owned();
        let lines: Vec<&str> = notes.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
        if !found && lines.len() == 1 { id.vibe = lines[0].trim_start_matches(['-', '*', '•', ' ']).to_owned(); } else { id.notes = notes; }
        id
    }
    /// 写回 `IDENTITY.md`：空的栏不写，`notes` 跟在后面。
    pub fn render(&self) -> String {
        let mut s = String::new();
        for (k, v) in [("Name", &self.name), ("Character", &self.character), ("Vibe", &self.vibe), ("Emoji", &self.emoji)] {
            let v = v.trim().replace('\n', " ");
            if !v.is_empty() { s += &format!("- **{k}:** {v}\n"); }
        }
        let notes = self.notes.trim();
        if !notes.is_empty() { if !s.is_empty() { s += "\n"; } s += notes; s += "\n"; }
        s
    }
}

/// 见模块说明。返回搬了几个助手的设定。全局库的文件还在从 iCloud 下载时这次不动。
pub fn migrate(dir: &Path) -> io::Result<usize> {
    let file = dir.join("assistants.json");
    if !matches!(file_io::download_state(&file), file_io::DownloadState::Ready | file_io::DownloadState::Missing) { return Ok(0); }
    let mut all = Assistants::load(dir);
    let mut moved = 0;
    for a in &mut all.list {
        let legacy = a.take_legacy();
        if legacy.trim().is_empty() { continue; }
        if read(dir, &a.id, SOUL).trim().is_empty() { write(dir, &a.id, SOUL, &legacy)?; }
        moved += 1;
    }
    if moved > 0 { all.save(dir)?; }
    let user = dir.join(USER);
    if file_io::metadata(&user).is_err() && file_io::metadata(dir.join("settings.json")).is_ok() {
        let p = Settings::load(dir).persona().clone();
        // 没改过的默认人设（「我」）不当初稿。
        let pristine = Settings::default().personas.contains(&p);
        let draft = match (p.name.trim(), p.description.trim()) {
            ("", "") => String::new(),
            (n, "") => format!("# {n}\n"),
            ("", d) => format!("{d}\n"),
            (n, d) => format!("# {n}\n\n{d}\n"),
        };
        if !draft.is_empty() && !pristine { library::write(&user, draft.as_bytes())?; }
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_live_in_the_global_library() {
        let dir = std::env::temp_dir().join(format!("fdl-ai-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        write(&dir, "a1", "soul.md", "温和").unwrap();
        write(&dir, "a1", USER, "我叫小周").unwrap();
        assert!(dir.join("assistants/a1/SOUL.md").is_file() && dir.join("USER.md").is_file());
        assert_eq!(Files::load(&dir, "a1"), Files { user: "我叫小周".into(), soul: "温和".into(), ..Default::default() });
        // USER.md 全局一份：别的助手也看得到；SOUL.md 各是各的。
        assert_eq!(Files::load(&dir, "a2").user, "我叫小周");
        assert!(read(&dir, "a2", SOUL).is_empty());
        copy(&dir, "a1", "a2").unwrap();
        assert_eq!(read(&dir, "a2", SOUL), "温和");
        assert!(path(&dir, "../x", SOUL).is_none() && path(&dir, "a1", "notes.md").is_none());
        write_by(&dir, "a2", MEMORY, "喜欢短句", By::Assistant).unwrap();
        assert!(edited(&dir, "a2", MEMORY).is_some_and(|(at, by)| at > 0 && by == Some(By::Assistant)));
        // 复制来的没记账：只有时间。
        assert!(edited(&dir, "a2", SOUL).is_some_and(|(_, by)| by.is_none()) && edited(&dir, "a2", IDENTITY).is_none());
        remove(&dir, "a2").unwrap();
        assert!(!dir.join("assistants/a2").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn identity_fields_round_trip() {
        let id = Identity::parse("- **Name:** 菲娜\n- **Character:** 红帽子的龙\n- 气质：高傲自信\n- Emoji: 🐉\n\n# 口头禅\n哼。\n");
        assert_eq!((id.name.as_str(), id.character.as_str(), id.vibe.as_str(), id.emoji.as_str(), id.notes.as_str()), ("菲娜", "红帽子的龙", "高傲自信", "🐉", "# 口头禅\n哼。"));
        assert!(id.render().starts_with("- **Name:** 菲娜\n- **Character:** 红帽子的龙\n"));
        assert_eq!(Identity::parse(&id.render()), id);
        // 旧的一行字：算气质；多行的留着。
        assert_eq!(Identity::parse("说话像老派的图书管理员。\n").vibe, "说话像老派的图书管理员。");
        let old = Identity::parse("第一行\n第二行");
        assert!(old.vibe.is_empty() && old.notes == "第一行\n第二行");
        assert_eq!(Identity::default().render(), "");
    }

    #[test]
    fn templates_count_as_blank() {
        for english in [false, true] {
            assert!(blank(template(SOUL, english)) && blank(template(MEMORY, english)) && template(SOUL, english).trim_end().ends_with(['。', '.']));
        }
        assert!(blank("") && !blank("# 性格\n\n温和，话少。"));
    }

    #[test]
    fn persona_moves_into_soul_md() {
        let dir = std::env::temp_dir().join(format!("fdl-ai-files-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("assistants.json"), r#"{"assistants":[{"id":"muse","name":"缪斯","description":"说话像诗人"},{"id":"kept","name":"留着","description":"旧的"}]}"#).unwrap();
        write(&dir, "kept", SOUL, "已经写过的").unwrap();
        assert_eq!(migrate(&dir).unwrap(), 2);
        assert_eq!(read(&dir, "muse", SOUL), "说话像诗人");
        assert_eq!(read(&dir, "kept", SOUL), "已经写过的");
        let raw = std::fs::read_to_string(dir.join("assistants.json")).unwrap();
        assert!(!raw.contains("description") && raw.contains("缪斯"), "{raw}");
        // 没改过的默认人设不当 USER.md 的初稿。
        assert!(!dir.join(USER).exists());
        // 再跑一次什么都不做。
        assert_eq!(migrate(&dir).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn user_md_drafted_from_persona() {
        let dir = std::env::temp_dir().join(format!("fdl-ai-files-user-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let s = Settings::default();
        s.save(&dir).unwrap();
        // 默认的「我」：不建。
        migrate(&dir).unwrap();
        assert!(!dir.join(USER).exists());
        let mut s = Settings::load(&dir);
        s.personas[0].name = "小周".into();
        s.personas[0].description = "写小说的程序员".into();
        s.save(&dir).unwrap();
        migrate(&dir).unwrap();
        assert_eq!(read(&dir, "", USER), "# 小周\n\n写小说的程序员\n");
        // 已经有了不盖。
        write(&dir, "", USER, "我改过的").unwrap();
        migrate(&dir).unwrap();
        assert_eq!(read(&dir, "", USER), "我改过的");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
