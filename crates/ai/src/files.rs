//! 助手的运行时文件：塑造助手是谁、知道什么的几份纯文本，用户和助手都能改，每次 run 注进系统提示词（`run::prompt`）。
//! 都在全局库（`global`）里，跟着它走 iCloud：
//! - `USER.md`：用户是谁（名字、怎么称呼、在意什么），全局一份，放在全局库根目录；
//! - `SOUL.md`：这个助手的性格和语气（原来助手的「设定」）；
//! - `IDENTITY.md`：这个助手是谁（性格、气质、口头禅这类文字；名字、头像这些结构化的仍以 `assistants.json` 为准）；
//! - `MEMORY.md`：这个助手记下的长期记忆。
//!
//! 后三份每个助手一份，放在 `assistants/<标识>/`。空间的 `SPACE.md` 不在这里（`space_md`），但对助手来说是同一类文件。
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
    for f in OWN {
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
        remove(&dir, "a2").unwrap();
        assert!(!dir.join("assistants/a2").exists());
        let _ = std::fs::remove_dir_all(&dir);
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
