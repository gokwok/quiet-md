//! 设置 › MarginAI › 助手（`fdl_ai::assistants`，存在全局库的 `assistants.json`，各空间共用）。
//! 第一级是助手的列表（头像、名字、设定的第一行），最后一行「添加助手」；内置的助手（默认叫 Margin）排最前。
//! 点开一个：头部是大头像、名字和一行灰字（核心 · 模型 · 电脑已连接），头像左右滑换下一个 / 上一个助手，最后一格是「＋」添加；
//! 头像右下角那颗弹出系统菜单：更换头像（借语音的「选择头像」页）、从形象画一张（照绑定的人物和当前画风画一张方图，
//! 先摆在大头像的位置，选用了才换上，不满意重画）、恢复默认头像、改名称，换形象（图像的人物）、换声线（语音角色）。
//! 下面是只有图标的两段：资料（身份 `IDENTITY.md` 直接摆出来：名字、角色、气质、标志 emoji，「编辑」弹原生的表单；
//! `SOUL.md`、`MEMORY.md` 两张会动的卡片，不放内容，点开是整页的卡片，再点「编辑」改）、
//! 行为（核心：酒馆 / Agent，酒馆再选预设；模型：跟随全局，或借「选择模型」页选一个）。开场白不再设置，也不再显示（旧的留在 `assistants.json` 里）。
//! 顶栏右边「⋯」：复制一份、清空记忆、删除助手（内置的删不了），后两样先确认。每改一处整份写回去。
//! 设置 › 高级设置 里的「MarginAI 资料位置」也在这里：全局库放 iCloud 还是本机（`fdl_ai::global::set_place`）。
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc, sync::Arc, time::{Duration, Instant}};

use fdl_ai::assistants::{Assistant, Assistants, Core, Kind, Model};
use fdl_ai::files;
use fdl_ai::global::{self, Place};
use fdl_ai::tavern::library::{self, Settings};
use gpui::{prelude::FluentBuilder, *};

use crate::{app::Workspace, settings::{Page, row_chevron, row_ink, tr}, theme::{self, Theme, craft}, ui};
use super::{Field, general, menu, sheet, text::Slot, writing::{add_row, intern}};

const PLACE_LOCAL: &str = "marginai-place-local";
const PLACE_ICLOUD: &str = "marginai-place-icloud";
const CORE_TAVERN: &str = "marginai-core-tavern";
const CORE_AGENT: &str = "marginai-core-agent";
const MODEL_FOLLOW: &str = "marginai-model-follow";
const MODEL_PICK: &str = "marginai-model-pick";
const NO_CHARACTER: &str = "marginai-character-none";
const NO_VOICE: &str = "marginai-voice-none";
const DELETE: &str = "marginai-delete";
/// 清空这个助手的 `MEMORY.md`。
const FORGET: &str = "marginai-forget";
/// 菜单里一项一个助手、预设、人物或声线：`<前缀><标识>`。
const PRESET: &str = "marginai-preset:";
const CHARACTER: &str = "marginai-character:";
const VOICE: &str = "marginai-voice:";
/// 空间设置的「默认助手」：`<前缀><标识>`，空标识是内置的。
const SPACE: &str = "marginai-space:";

/// 空间设置里「默认助手」菜单的一项。
pub(crate) fn space_item(a: &Assistant, on: bool) -> menu::Item {
    menu::Item::new(key(SPACE, if a.is_builtin() { "" } else { &a.id }), a.name.clone(), "", 0).checked(on)
}

thread_local! {
    static ALL: RefCell<Option<Assistants>> = const { RefCell::new(None) };
    /// 正在看的助手。
    static EDITING: RefCell<String> = const { RefCell::new(String::new()) };
    /// 从形象画的头像：哪个助手的、画到哪了。
    static DRAFT: RefCell<Option<(String, Draft)>> = const { RefCell::new(None) };
    /// 第几次画（重画、放弃就加一，晚到的不要）。
    static DRAW_RUN: Cell<u64> = const { Cell::new(0) };
    /// 读过的运行时文件（助手标识、文件名 → 原文），进页面时清掉重读。
    static FILES: RefCell<HashMap<(String, &'static str), String>> = RefCell::new(HashMap::new());
}

enum Draft { Drawing, Ready(Arc<Image>, Vec<u8>) }

/// 画头像的场景：照人物的外貌画半身，脸在正中，背景简单（头像是圆的，裁掉四角）。
const PORTRAIT: &str = "portrait, upper body, looking at viewer, centered, simple background, soft lighting";

fn dir() -> std::path::PathBuf { super::super::assist::dir() }
fn haptic() { super::super::glass::haptic(); }
fn toast(w: &mut Workspace, text: &str, cx: &mut Context<Workspace>) { w.show_toast_kind(ui::ToastKind::Error, text, cx); }
pub(crate) fn all() -> Assistants { ALL.with(|a| a.borrow_mut().get_or_insert_with(|| Assistants::load(&dir())).clone()) }
fn change(f: impl FnOnce(&mut Assistants)) {
    ALL.with(|a| {
        let mut a = a.borrow_mut();
        let all = a.get_or_insert_with(|| Assistants::load(&dir()));
        f(all);
        if let Err(e) = all.save(&dir()) { log::warn!("Could not save assistants: {e}"); }
    });
}
fn editing() -> String { EDITING.with(|e| e.borrow().clone()) }
fn open_one() -> Option<Assistant> { all().get(&editing()).cloned() }
fn change_one(f: impl FnOnce(&mut Assistant)) { let id = editing(); change(|a| if let Some(x) = a.get_mut(&id) { f(x); }); }

/// 进助手的两页都重读一次（另一台设备可能改过）。
pub fn opened() { ALL.with(|a| *a.borrow_mut() = Some(Assistants::load(&dir()))); FILES.with(|f| f.borrow_mut().clear()); EDITED.with(|e| e.borrow_mut().clear()); COMPUTER.with(|c| c.set(None)); }

/// 助手的一份运行时文件（`USER.md` 不分助手），读过的不再读。
fn file(id: &str, name: &'static str) -> String {
    FILES.with(|f| f.borrow_mut().entry((id.to_owned(), name)).or_insert_with(|| files::read(&dir(), id, name)).clone())
}
fn save_file(id: &str, name: &'static str, text: String) -> Result<(), String> {
    files::write_by(&dir(), id, name, &text, files::By::User).map_err(|e| e.to_string())?;
    FILES.with(|f| f.borrow_mut().clear());
    EDITED.with(|e| e.borrow_mut().clear());
    Ok(())
}

pub fn title() -> &'static str { open_one().map_or(if editing() == PLUS { tr("添加助手", "Add Assistant") } else { "" }, |a| intern(&a.name)) }

/// 菜单项的标识要 `&'static str`：按前缀和标识记一份，不重复分配。
pub(crate) fn key(prefix: &str, id: &str) -> &'static str {
    thread_local! { static KEYS: RefCell<HashMap<String, &'static str>> = RefCell::new(HashMap::new()); }
    let k = format!("{prefix}{id}");
    KEYS.with(|keys| *keys.borrow_mut().entry(k.clone()).or_insert_with(|| Box::leak(k.into_boxed_str())))
}

/// 助手头像：换过的是自带头像或照片；没换（或照片不在这台设备上）是名字的第一个字。
pub(crate) fn face(a: &Assistant, size: f32) -> AnyElement {
    super::roles::avatar_image(a.avatar.as_deref(), size).unwrap_or_else(|| {
        let first: String = a.name.trim().chars().next().map_or_else(String::new, |ch| ch.to_uppercase().collect());
        div().size(px(size)).flex_none().rounded_full().bg(general::card_bg()).border_1().border_color(theme::ca(craft::N1000, 0.06))
            .flex().items_center().justify_center()
            .child(div().text_size(px(size * 0.4)).line_height(px(size * 0.5)).font_weight(FontWeight::MEDIUM).text_color(Theme::text_caption()).child(first))
            .into_any_element()
    })
}

fn core_name(k: Kind) -> &'static str { match k { Kind::Tavern => tr("酒馆", "Tavern"), Kind::Agent => "Agent" } }

// ---- 存放位置（设置第一级）

/// 设置 › 高级设置 里的「MarginAI 资料位置」：全局库放 iCloud 还是本机，就地弹出系统菜单；这台设备没有 iCloud 时 iCloud 那项置灰。
/// 值下面一行灰字说清楚里面是什么、所有空间共用（和空间自己的存放位置不是一回事）。
pub fn place_row() -> AnyElement {
    let here = global::place();
    let label = |p: Place| match p { Place::ICloud => "iCloud", Place::Local => tr("本机", "On this device") };
    let icloud = menu::Item::new(PLACE_ICLOUD, "iCloud", "icloud", 0).checked(here == Place::ICloud);
    let items = vec![menu::Item::new(PLACE_LOCAL, label(Place::Local), "iphone", 0).checked(here == Place::Local), if global::icloud_available() { icloud } else { icloud.disabled() }];
    div().relative().w_full().px(px(18.)).py(px(12.)).flex().items_center().gap(px(12.))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().text_size(px(14.)).line_height(px(19.)).text_color(Theme::text_caption()).child(tr("MarginAI 资料位置", "MarginAI Library Location")))
            .child(div().text_size(px(17.)).line_height(px(22.)).text_color(row_ink()).child(label(here)))
            .child(div().pt(px(2.)).text_size(px(14.)).line_height(px(19.)).text_color(Theme::text_caption())
                .child(tr("助手、预设、图像库和语音角色，所有空间共用。", "Assistants, presets, the image library and voice roles, shared by all spaces."))))
        .child(ui::icon("chevron-up-down", 16., row_chevron()))
        .child(menu::button("marginai-place-menu", items))
        .into_any_element()
}

fn set_place(w: &mut Workspace, place: Place, cx: &mut Context<Workspace>) {
    if global::place() == place { return; }
    haptic();
    match global::set_place(place) {
        // 换了目录：各页记着的都重读。
        Ok(_) => { opened(); super::roles::reload(); super::image::opened(); super::prompts::opened(); }
        Err(e) => toast(w, &crate::localized_format!("无法更换存放位置：{}", "Could not change the location: {}", e), cx),
    }
}

// ---- 列表

/// 助手：一张卡片，一行一个（头像、名字、设定 `SOUL.md` 的第一行），最后「添加助手」；下面是所有助手共用的「关于我」（`USER.md`）。
pub fn page(cx: &mut Context<Workspace>) -> AnyElement {
    let mut rows: Vec<AnyElement> = all().list.iter().map(|a| {
        let id = a.id.clone();
        let sub = summary(&file(&a.id, files::SOUL));
        div().id(SharedString::from(format!("marginai-assistant-{}", a.id))).w_full().min_h(px(64.)).px(px(18.)).py(px(10.)).flex().items_center().gap(px(12.))
            .active(|d| d.bg(Theme::fill_pressed()))
            .child(face(a, 40.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
                .child(div().truncate().text_size(px(17.)).line_height(px(22.)).text_color(row_ink()).child(a.name.clone()))
                .children(sub.map(|s| div().truncate().text_size(px(13.)).line_height(px(18.)).text_color(Theme::text_caption()).child(s))))
            .child(ui::icon("chevron-right", 14., row_chevron()))
            .on_click(cx.listener(move |w, _, _, cx| { haptic(); SEGMENT.with(|s| s.set(0)); show(w, id.clone(), cx); }))
            .into_any_element()
    }).collect();
    rows.push(add_row("marginai-add", tr("添加助手", "Add Assistant"), add, cx));
    div().w_full().pt(px(18.)).pb(px(24.)).flex().flex_col().gap(px(32.)).child(general::card(rows))
        .child(file_text("marginai-user-md", tr("关于我", "About Me"), "", files::USER, tr("还没写你是谁。所有助手都会读到这里。", "Nothing about you yet. Every assistant reads this."), cx))
        .into_any_element()
}

fn show(w: &mut Workspace, id: String, cx: &mut Context<Workspace>) {
    if id != editing() { drop_draft(); }
    EDITING.with(|e| *e.borrow_mut() = id);
    w.open_settings(Page::AssistantDetail, cx);
}

fn new_id() -> String { uuid::Uuid::new_v4().simple().to_string()[..12].to_owned() }

/// 起名字：系统的对话框，确定后交给 `done`（空的不算）。
fn name_prompt(w: &mut Workspace, title: &str, value: &str, done: impl Fn(String, &mut Workspace, &mut Context<Workspace>) + 'static, cx: &mut Context<Workspace>) {
    let done = Rc::new(done);
    if !super::prompt(title, None, tr("名称", "Name"), value, Field::Text, None, move |v| {
        let Some(name) = v.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()) else { return };
        let done = done.clone();
        menu::dispatch(move |w, _, cx| { done(name, w, cx); cx.notify(); });
    }) { toast(w, tr("无法打开名称设置", "Could not open name settings"), cx); }
}

/// 新助手：Agent 核心，其余按默认；`SOUL.md`、`MEMORY.md` 先放只有小标题的初稿（`files::template`）。
fn add(w: &mut Workspace, cx: &mut Context<Workspace>) {
    name_prompt(w, tr("添加助手", "Add Assistant"), "", |name, w, cx| {
        let id = new_id();
        change(|a| a.list.push(Assistant::new(&id, &name, Core::agent())));
        let english = crate::settings::prefs().english;
        for f in [files::SOUL, files::MEMORY] { if let Err(e) = files::write(&dir(), &id, f, files::template(f, english)) { log::warn!("Could not write {f}: {e}"); } }
        FILES.with(|f| f.borrow_mut().clear());
        show(w, id, cx);
    }, cx);
}

/// 复制一份：名字后面加「副本」，复制完就看着这一份。照片头像两份共用一个文件（删的时候还有人用就不删）。
fn duplicate(w: &mut Workspace, cx: &mut Context<Workspace>) {
    let Some(a) = open_one() else { return };
    let id = new_id();
    change(|all| { all.duplicate(&a.id, &id, &crate::localized_format!("{} 副本", "{} Copy", a.name)); });
    if let Err(e) = files::copy(&dir(), &a.id, &id) { log::warn!("Could not copy the assistant's files: {e}"); }
    FILES.with(|f| f.borrow_mut().clear());
    super::super::shot::capture_page();
    show(w, id, cx);
}

/// 不再用的照片头像删掉：还有别的助手用着就留着。
fn discard(avatar: Option<String>) {
    if let Some(av) = avatar && !all().list.iter().any(|a| a.avatar.as_deref() == Some(&av)) { super::roles::discard_avatar(Some(&av)); }
}

fn change_avatar(w: &mut Workspace, cx: &mut Context<Workspace>) {
    let Some(a) = open_one() else { return };
    super::roles::choose_avatar(a.avatar, Page::AssistantDetail, Rc::new(|_, next, cx| set_avatar(next, cx)), w, cx);
}
fn set_avatar(next: Option<String>, cx: &mut Context<Workspace>) {
    let mut old = None;
    change_one(|a| old = std::mem::replace(&mut a.avatar, next));
    discard(old);
    cx.notify();
}

/// 「从形象画一张」画不了的原因：没绑形象、人物不见了、没有图像的 Key。
fn cannot_draw(a: &Assistant) -> Option<&'static str> {
    let Some(id) = a.character.as_deref() else { return Some(tr("先在下面「形象」里选一个人物", "Choose a person under Look first")) };
    let Some(person) = super::prompts::lib().characters.into_iter().find(|c| c.id == id) else { return Some(tr("绑定的人物找不到了，重新选一个形象", "The bound person is missing; choose a Look again")) };
    if person.look.trim().is_empty() { return Some(tr("这个人物还没写外貌，先在 设置 › MarginAI › 图像 里补上", "This person has no look tags yet; add them in Settings › MarginAI › Image")) }
    if super::image::key().is_none() { return Some(tr("先在 设置 › MarginAI › 图像 里添加 NovelAI Key", "Add a NovelAI key in Settings › MarginAI › Image first")) }
    None
}

/// 照形象画一张方图，画好了摆在大头像的位置等选用。
fn draw_avatar(w: &mut Workspace, cx: &mut Context<Workspace>) {
    let Some(a) = open_one() else { return };
    if let Some(why) = cannot_draw(&a) { return toast(w, why, cx); }
    let Some(key) = super::image::key() else { return };
    let lib = super::prompts::lib();
    let Some(person) = a.character.as_deref().and_then(|id| lib.characters.iter().find(|c| c.id == id)).cloned() else { return };
    let style = lib.current_style(crate::settings::prefs().english);
    let p = fdl_ai::imagine::assemble(style.as_ref(), &[&person], PORTRAIT, None, (lib.quality(), lib.quality_negative()));
    let request = super::image::Request { prompt: p.base, negative: p.negative, characters: p.characters.into_iter().map(|c| (c.tags, c.negative)).collect(), seed: None };
    let (model, size, url) = (super::image::current().0, super::image::size("square"), super::image::endpoint());
    let run = DRAW_RUN.with(|r| { r.set(r.get() + 1); r.get() });
    DRAFT.with(|d| *d.borrow_mut() = Some((a.id.clone(), Draft::Drawing)));
    cx.notify();
    let (tx, rx) = futures::channel::oneshot::channel();
    super::llm::runtime().spawn(async move { let _ = tx.send(super::image::generate(&url, &key, model, size, &request).await); });
    cx.spawn(async move |this, cx| {
        let result = rx.await.unwrap_or_else(|_| Err(tr("请求中断了", "The request was interrupted").into()));
        if DRAW_RUN.with(Cell::get) != run { return; }
        let _ = this.update(cx, |w, cx| {
            match result {
                Ok(png) => DRAFT.with(|d| if let Some((_, draft)) = d.borrow_mut().as_mut() { *draft = Draft::Ready(Arc::new(Image::from_bytes(ImageFormat::Png, png.clone())), png); }),
                Err(e) => { DRAFT.with(|d| *d.borrow_mut() = None); toast(w, &e, cx); }
            }
            cx.notify();
        });
    }).detach();
}

/// 不要这张（或换了页）：在画的也不要了。
fn drop_draft() { DRAW_RUN.with(|r| r.set(r.get() + 1)); DRAFT.with(|d| *d.borrow_mut() = None); }

/// 选用画好的：和从照片选一样缩成头像存进全局库，换上。
fn use_draft(w: &mut Workspace, cx: &mut Context<Workspace>) {
    let Some(png) = DRAFT.with(|d| match d.borrow().as_ref() { Some((id, Draft::Ready(_, png))) if *id == editing() => Some(png.clone()), _ => None }) else { return };
    let tmp = std::env::temp_dir().join(format!("margin-avatar-{}.png", uuid::Uuid::new_v4().simple()));
    let saved = std::fs::write(&tmp, &png).map_err(anyhow::Error::from).and_then(|()| super::roles::write_avatar(&tmp));
    let _ = std::fs::remove_file(&tmp);
    match saved {
        Ok(id) => { drop_draft(); set_avatar(Some(id), cx); }
        Err(e) => toast(w, &crate::settings::diagnostic(&e.to_string()), cx),
    }
}

// ---- 一个助手

/// 详情页的两段（`SEGMENT`），只有图标：资料（身份和 SOUL、MEMORY 两张卡片）、行为（核心、预设、模型）。形象、声线在头像那颗按钮里选。
const SEGMENTS: [(&str, &str, &str); 2] = [("margin-fingerprint", "资料", "Profile"), ("margin-sliders", "行为", "Behavior")];
/// 头部左右滑到最后一格：「＋」，点它添加助手（`EDITING` 是这个时没有在看的助手）。
const PLUS: &str = "+";
/// 头像菜单和「⋯」里的几项。
const AVATAR_CHANGE: &str = "marginai-avatar-change";
const AVATAR_DRAW: &str = "marginai-avatar-draw";
const AVATAR_RENAME: &str = "marginai-avatar-rename";
const AVATAR_RESET: &str = "marginai-avatar-reset";
const COPY: &str = "marginai-copy";
/// 横滑头像：最多挪开多远（越拉越沉）、滑过多少算数、松手后回位要多久（同浏览页的卡片，`pick.rs`）。
const SWIPE_MAX: f32 = 80.;
const SWIPE_COMMIT: f32 = 44.;
const SWIPE_BACK: f32 = 0.32;

struct Swipe { dx: f32, released: Option<(Instant, f32)> }
thread_local! {
    static SEGMENT: Cell<usize> = const { Cell::new(0) };
    static SWIPE: RefCell<Option<Swipe>> = const { RefCell::new(None) };
    static UNDECIDED: Cell<bool> = const { Cell::new(false) };
    /// 电脑配没配（钥匙串里读，进页面时清掉重读：光泽动着时这一页每帧都画）。
    static COMPUTER: Cell<Option<bool>> = const { Cell::new(None) };
    /// 几份文件最后谁改的、什么时候（同 `FILES`，改过就清）。
    static EDITED: RefCell<HashMap<(String, &'static str), Option<(u64, Option<files::By>)>>> = RefCell::new(HashMap::new());
    static PAPER: RefCell<Option<Option<String>>> = const { RefCell::new(None) };
}

fn edited(id: &str, name: &'static str) -> Option<(u64, Option<files::By>)> {
    EDITED.with(|e| *e.borrow_mut().entry((id.to_owned(), name)).or_insert_with(|| files::edited(&dir(), id, name)))
}
fn computer() -> bool { COMPUTER.with(|c| *c.get().get_or_insert_with(|| super::computer::config().is_some())) }
/// 卡片的纸纹：和纸胶带的「米色纸」，去色后很淡地垫一层。
fn paper() -> Option<String> { PAPER.with(|p| p.borrow_mut().get_or_insert_with(|| super::super::washi::get("beige-paper").and_then(|t| t.path())).clone()) }

/// 系统的「减弱动态效果」。
fn still() -> bool { unsafe extern "C" { fn UIAccessibilityIsReduceMotionEnabled() -> bool; } unsafe { UIAccessibilityIsReduceMotionEnabled() } }

/// 一份文件的预览：去掉小标题和初稿那句话，剩下的前几行。
fn summary(text: &str) -> Option<String> {
    if files::blank(text) { return None; }
    let fixed = [files::template(files::SOUL, false), files::template(files::SOUL, true)].map(|t| t.lines().last().unwrap_or_default().to_owned());
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#') && !fixed.iter().any(|f| f == l)).take(4).collect();
    (!lines.is_empty()).then(|| lines.iter().map(|l| l.trim_start_matches(['-', '*', '>', ' ']).replace("**", "")).collect::<Vec<_>>().join(" "))
}

/// 一段长字的预览：圆角卡片，点开改。空的写一句话（`empty`）。
fn preview(id: &'static str, value: &str, empty: &'static str) -> Stateful<Div> {
    let blank = files::blank(value);
    let shown: String = value.chars().take(600).collect();
    div().id(id).mx(px(10.)).px(px(18.)).py(px(14.)).rounded(px(20.)).bg(general::card_bg()).active(|d| d.bg(Theme::fill_pressed()))
        .child(div().text_size(px(15.)).line_height(px(22.)).max_h(px(132.)).overflow_hidden().text_color(if blank { Theme::text_placeholder() } else { row_ink() })
            .child(if blank { empty.to_owned() } else { shown }))
}

/// 一份运行时文件（列表页的「关于我」`USER.md`）：点开在系统的编辑页里改，存进全局库。`owner` 是助手标识（`USER.md` 不用）。
fn file_text(id: &'static str, title: &'static str, owner: &str, name: &'static str, empty: &'static str, cx: &mut Context<Workspace>) -> Div {
    let (owner, value) = (owner.to_owned(), file(owner, name));
    div().w_full().flex().flex_col().child(super::roles::header(title))
        .child(preview(id, &value, empty).on_click(cx.listener(move |w, _, window, cx| {
            window.blur(cx);
            haptic();
            let owner = owner.clone();
            if !sheet::edit(title, &value, false, move |text| { let owner = owner.clone(); menu::dispatch(move |w, _, cx| {
                if let Err(e) = save_file(&owner, name, text) { toast(w, &crate::localized_format!("无法保存：{}", "Could not save: {}", e), cx); }
                cx.notify();
            }) }) {
                toast(w, tr("无法打开编辑", "Could not open the editor"), cx);
            }
        })))
}

/// 酒馆核心的预设：「默认」和导入过的（在写作里导入）。
fn presets() -> Vec<(String, String)> {
    let d = dir();
    let mut out = vec![(String::new(), tr("默认", "Default").to_owned())];
    out.extend(library::presets(&d, &Settings::load(&d).names).into_iter().map(|l| (l.id, l.name)));
    out
}

/// 头部能滑到的几格：每个助手一格，最后是「＋」。
fn stops() -> Vec<String> { let mut v: Vec<String> = all().list.iter().map(|a| a.id.clone()).collect(); v.push(PLUS.to_owned()); v }

/// 头像现在横着挪开多远：跟手时越拉越沉（到头的那一边更沉），松手后回到原处。
fn swipe_offset() -> f32 {
    SWIPE.with(|s| {
        let s = s.borrow();
        let Some(w) = s.as_ref() else { return 0. };
        match w.released {
            None => {
                let at = stops().iter().position(|id| *id == editing()).unwrap_or(0);
                let stuck = w.dx > 0. && at == 0 || w.dx < 0. && at + 1 >= stops().len();
                w.dx.signum() * SWIPE_MAX * (1. - (-w.dx.abs() / SWIPE_MAX).exp()) * if stuck { 0.35 } else { 1. }
            }
            Some((at, from)) => { let t = at.elapsed().as_secs_f32() / SWIPE_BACK; if t < 1. { from * (1. - t).powi(3) } else { 0. } }
        }
    })
}

/// 头部收到的滚动事件（只管触摸来的、横着的）：左滑看下一个，右滑看上一个；竖着的照常滚页面。
fn swipe(ev: &ScrollEvent, cx: &mut Context<Workspace>) {
    if ev.source != ScrollSource::Touch { return; }
    let ScrollDelta::Pixels(delta) = ev.delta else { return };
    let dx = f32::from(delta.x);
    let live = SWIPE.with(|s| s.borrow().as_ref().is_some_and(|w| w.released.is_none()));
    let start = |dx: f32| SWIPE.with(|s| *s.borrow_mut() = Some(Swipe { dx, released: None }));
    match ev.touch_phase {
        TouchPhase::Started => {
            UNDECIDED.with(|u| u.set(delta == Point::default()));
            if dx != 0. && delta.y == px(0.) { start(dx); cx.notify(); } else { SWIPE.with(|s| { let mut s = s.borrow_mut(); if s.as_ref().is_some_and(|w| w.released.is_none()) { *s = None; } }); }
        }
        TouchPhase::Moved if UNDECIDED.with(Cell::get) && !live => {
            if delta == Point::default() { return; }
            UNDECIDED.with(|u| u.set(false));
            if dx != 0. && delta.y == px(0.) { start(dx); cx.notify(); }
        }
        TouchPhase::Moved => if live { SWIPE.with(|s| if let Some(w) = s.borrow_mut().as_mut() { w.dx += dx; }); cx.notify(); },
        TouchPhase::Ended | TouchPhase::Cancelled => {
            UNDECIDED.with(|u| u.set(false));
            if !live { return; }
            let total = SWIPE.with(|s| s.borrow().as_ref().map_or(0., |w| w.dx + dx));
            let from = swipe_offset();
            let list = stops();
            let at = list.iter().position(|id| *id == editing()).unwrap_or(0);
            let next = if total <= -SWIPE_COMMIT { at.checked_add(1).filter(|n| *n < list.len()) } else if total >= SWIPE_COMMIT { at.checked_sub(1) } else { None };
            let next = next.filter(|_| ev.touch_phase == TouchPhase::Ended);
            // 换了一格：新的那个从手指来的那一边接着滑回原处。
            let from = match next { Some(_) => -total.signum() * SWIPE_MAX * 0.6, None => from };
            SWIPE.with(|s| *s.borrow_mut() = Some(Swipe { dx: total, released: Some((Instant::now(), from)) }));
            if let Some(n) = next {
                super::super::glass::selection_haptic();
                drop_draft();
                EDITING.with(|e| *e.borrow_mut() = list[n].clone());
            }
            cx.notify();
        }
    }
}

/// 松手后回位的那一小会儿一直出帧。
fn swipe_tick() -> Option<AnyElement> {
    let moving = SWIPE.with(|s| s.borrow().as_ref().is_some_and(|w| w.released.is_none_or(|(at, _)| at.elapsed().as_secs_f32() < SWIPE_BACK)));
    moving.then(|| canvas(|_, window, _| window.request_animation_frame(), |_, _, _, _| {}).absolute().size_0().into_any_element())
}

/// 头像下面的几个点：在第几个助手，最后一格是个小「＋」。
fn dots(at: usize, n: usize) -> Div {
    let dim = theme::ca(craft::N1000, 0.16);
    div().mt(px(14.)).h(px(10.)).flex().items_center().gap(px(7.))
        .children((0..n).map(move |i| div().size(px(6.)).rounded_full().bg(if i == at { Theme::text_caption() } else { dim })))
        .child(ui::icon("plus", 9., if at == n { Theme::text_caption() } else { dim }))
}

/// 灰色的一行：核心 · 模型 · 电脑已连接（Agent 配了电脑时）。
fn status(a: &Assistant) -> String {
    let kind = a.core.kind();
    let main = crate::settings::prefs().text_main;
    let model = match &a.model {
        Some(m) => Some(super::text::slot_name(&Slot { provider: m.provider.clone(), model: m.model.clone(), name: m.name.clone(), effort: String::new() })),
        None => (!main.model.is_empty()).then(|| super::text::slot_name(&main)),
    };
    let mut parts = vec![core_name(kind).to_owned()];
    parts.extend(model);
    if kind == Kind::Agent && computer() { parts.push(tr("电脑已连接", "Computer connected").to_owned()); }
    parts.join(" · ")
}

/// 「⋯」：复制一份、清空记忆、删除助手（内置的删不了，灰着）。在设置页顶栏右边（`ios::settings_trailing`）。
pub fn more() -> Option<AnyElement> {
    let a = open_one()?;
    let mut items = vec![menu::Item::new(COPY, tr("复制一份", "Duplicate"), "plus.square.on.square", 0)];
    let forget = menu::Item::new(FORGET, tr("清空记忆", "Clear Memory"), "eraser", 1).danger();
    items.push(if files::blank(&file(&a.id, files::MEMORY)) { forget.disabled() } else { forget });
    let delete = menu::Item::new(DELETE, tr("删除助手", "Delete Assistant"), "trash", 1).danger();
    items.push(if a.is_builtin() { delete.disabled() } else { delete });
    Some(div().absolute().inset_0().child(menu::glass_button("assistant-more", "ellipsis", Theme::text(), items)).into_any_element())
}

/// 头像右下角的那颗：更换头像、从形象画一张、恢复默认头像、改名称，换形象、换声线（就地展开）。
fn avatar_menu(a: &Assistant) -> Vec<menu::Item> {
    let mut items = vec![
        menu::Item::new(AVATAR_CHANGE, tr("更换头像", "Change Avatar"), "photo.on.rectangle", 0),
        menu::Item::new(AVATAR_DRAW, tr("从形象画一张", "Draw from Look"), "paintbrush", 0),
    ];
    if a.avatar.is_some() { items.push(menu::Item::new(AVATAR_RESET, tr("恢复默认头像", "Use Default Avatar"), "arrow.counterclockwise", 0)); }
    items.push(menu::Item::new(AVATAR_RENAME, tr("改名称", "Rename"), "character.cursor.ibeam", 1));
    let people = super::prompts::lib().characters;
    let mut looks = vec![menu::Item::new(NO_CHARACTER, tr("无", "None"), "", 0).checked(a.character.is_none())];
    looks.extend(people.iter().map(|c| menu::Item::new(key(CHARACTER, &c.id), c.name.clone(), "", 1).checked(a.character.as_deref() == Some(&c.id))));
    items.push(menu::Item::new("", tr("换形象", "Change Look"), "person.crop.square", 2).kids(looks));
    let roles = super::roles::all();
    let mut voices = vec![menu::Item::new(NO_VOICE, tr("无", "None"), "", 0).checked(a.voice.is_none())];
    voices.extend(roles.iter().map(|r| menu::Item::new(key(VOICE, r.voice_id()), r.name().to_owned(), "", 1).picture(super::roles::picture(r)).checked(a.voice.as_deref() == Some(r.voice_id()))));
    items.push(menu::Item::new("", tr("换声线", "Change Voice"), "waveform", 2).kids(voices));
    items
}

/// 分段栏（照系统的胶囊样式）：灰的槽，选中的一段是白的。
fn segments(cx: &mut Context<Workspace>) -> AnyElement {
    let on = SEGMENT.with(Cell::get);
    // 深色下选中的一段比槽亮（同桌面的 `segmented`，macOS 实测 #636366）。
    let picked = if theme::dark() { theme::rgbaf(0x63, 0x63, 0x66, 1.) } else { Theme::bg_body() };
    div().mx(px(10.)).h(px(48.)).p(px(4.)).flex().gap(px(2.)).rounded_full().bg(Theme::fill_hover_strong())
        .children(SEGMENTS.iter().enumerate().map(|(i, (icon, _zh, _en))| {
            let ink = if i == on { Theme::text() } else { Theme::text_caption() };
            div().id(("marginai-segment", i)).flex_1().min_w_0().h_full().rounded_full().flex().items_center().justify_center()
                .when(i == on, |d| d.bg(picked).shadow(theme::shadow_button()))
                .child(svg().path(SharedString::from(format!("editor-icons/{icon}.svg"))).size(px(22.)).flex_none().text_color(ink))
                .on_click(cx.listener(move |_, _, _, cx| if SEGMENT.with(Cell::get) != i { super::super::glass::selection_haptic(); SEGMENT.with(|s| s.set(i)); cx.notify(); }))
        }))
        .into_any_element()
}

/// 一份文件的说明（卡片点开后顶上那段斜体）和空的时候的一句话。
fn about(name: &str) -> (&'static str, &'static str) {
    match name {
        files::SOUL => (tr("设定写这个助手的性格、说话的方式和不做的事。每次对话都会整份交给它；它自己也能改。", "The persona is this assistant's personality, how it talks and what it won't do. It reads all of it in every conversation, and can change it too."),
            tr("还没写它是什么性格、怎么说话。", "Nothing yet about how it thinks and talks.")),
        files::IDENTITY => (tr("身份写它是谁：来历、气质、口头禅。名字和头像在这一页上面改，不写在这里。", "Identity is who it is: background, manner, catchphrases. Its name and avatar are set at the top of this page, not here."),
            tr("还没写它是谁。", "Nothing yet about who it is.")),
        _ => (tr("记忆是它记下的关于你、你们之间约定的事。聊天时它会自己补上一行；不想让它记得的，在这里删掉。", "Memory is what it has noted about you and what you agreed on. It adds lines as you talk; delete anything you'd rather it forgot."),
            tr("还没有记下什么。", "Nothing remembered yet.")),
    }
}

/// 一段字母拉开字距（GPUI 没有字距）：一个字一个块。
fn spaced(text: &'static str, size: f32, gap: f32, color: Hsla) -> Div {
    div().flex().gap(px(gap)).font_family(theme::MONO_FONT).text_size(px(size)).line_height(px(size * 1.3)).text_color(color)
        .children(text.chars().map(|c| div().child(c.to_string())))
}

/// 两张卡片的样子：底色（左上、右下两头的渐变，取自参考截图）、纸纹多浓、右下角的图标。
struct Look { from: Hsla, to: Hsla, glow: Option<Hsla>, paper: f32, icon: &'static str }
fn look(name: &str) -> Look {
    let c = |r, g, b| theme::rgbaf(r, g, b, 1.);
    if name == files::MEMORY {
        Look { from: c(0x86, 0x2b, 0xd9), to: c(0x3c, 0x25, 0xa6), glow: Some(theme::rgbaf(0xd0, 0x4c, 0xe0, 0.55)), paper: 0.06, icon: "margin-bubble-fill" }
    } else {
        Look { from: c(0xab, 0x93, 0x95), to: c(0x8a, 0x73, 0x76), glow: None, paper: 0.2, icon: "margin-heart-fill" }
    }
}

/// 卡片上会动的两样，按行切成细条画（GPUI 的渐变只有两头）：
/// - 一道从左上弯到下面的折痕，左下那一片亮一点，折痕亮边、右边一道影子越往下越深；折痕慢慢来回漂（每张错开 `phase`）；
/// - 隔一阵斜着扫过一道柔光。
///
/// 不在屏幕上、被系统的卡片盖着时不出帧；开了「减弱动态效果」画静止的折痕、不扫光。
fn motion(phase: f32, radius: f32) -> impl IntoElement {
    const CYCLE: f32 = 9.;
    const SWEEP: f32 = 3.6;
    const DRIFT: f32 = 14.;
    canvas(move |bounds, window, cx| {
        let view = window.viewport_size();
        let covered = sheet::covered();
        let shown = bounds.bottom() > px(0.) && bounds.top() < view.height;
        if shown && !covered && !still() { window.request_animation_frame(); }
        // 盖着时半秒看一眼，卡片收起后接着动（收起时 GPUI 不一定有事要画）。同时只排一个。
        thread_local! { static WAITING: Cell<bool> = const { Cell::new(false) }; }
        if covered && !still() && !WAITING.with(|w| w.replace(true)) {
            window.spawn(cx, async move |cx| { cx.background_executor().timer(Duration::from_millis(500)).await; WAITING.with(|w| w.set(false)); let _ = cx.update(|window, _| window.refresh()); }).detach();
        }
        shown
    }, move |bounds, shown, window, _| {
        if !shown { return; }
        use std::f32::consts::PI;
        thread_local! { static START: Instant = Instant::now(); }
        let now = if still() { 0. } else { START.with(|s| s.elapsed().as_secs_f32()) };
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let rows = (h * 2.).ceil().max(1.) as usize;
        let rh = h / rows as f32;
        let white = |alpha: f32| gpui::hsla(0., 0., 1., alpha);
        let black = |alpha: f32| gpui::hsla(0., 0., 0., alpha);
        // GPUI 只按矩形裁：圆角里那一截自己让开（这一行离上下边多近，两头就缩进多少）。
        let inset = |y: f32| { let d = (radius - y.min(h - y)).max(0.); radius - (radius * radius - d * d).max(0.).sqrt() };
        let mut across = |x0: f32, x1: f32, y0: f32, a: Hsla, b: Hsla| {
            let cut = inset(y0 + rh / 2.);
            let (l, r) = (x0.max(cut), x1.min(w - cut));
            if r - l < 0.25 || x1 <= x0 { return; }
            // 渐变照原来的两头算，裁掉的部分照比例换算颜色。
            let mix = |t: f32| { let t = ((t - x0) / (x1 - x0)).clamp(0., 1.); gpui::hsla(a.h, a.s, a.l, a.a + (b.a - a.a) * t) };
            let bounds = Bounds::from_corners(point(bounds.left() + px(l), bounds.top() + px(y0)), point(bounds.left() + px(r), bounds.top() + px(y0 + rh)));
            window.paint_quad(fill(bounds, linear_gradient(90., linear_color_stop(mix(l), 0.), linear_color_stop(mix(r), 1.))));
        };
        // 折痕：漂移是两道不同周期的正弦叠起来，不那么机械。
        let swing = (2. * PI * (now / DRIFT + phase)).sin() * 0.06 + (2. * PI * (now / (DRIFT * 0.62) + phase * 1.7)).sin() * 0.025;
        let bend = 1.5 + (2. * PI * (now / (DRIFT * 1.3) + phase)).sin() * 0.15;
        let sweep = (now + phase * CYCLE) % CYCLE / SWEEP;
        for r in 0..rows {
            let y0 = r as f32 * rh;
            let v = (y0 + rh / 2.) / h;
            let x = w * (0.03 + swing * 0.5 + (0.68 + swing) * v.powf(bend));
            across(0., x - 6., y0, white(0.03), white(0.1));
            across(x - 6., x, y0, white(0.1), white(0.17));
            let shade = 0.18 * v.powi(2);
            across(x, x + 3., y0, black(0.), black(shade));
            across(x + 3., x + 14. + 26. * v, y0, black(shade), black(0.));
            // 扫过的柔光：斜着、带一点弧，越往下越靠右。
            if sweep < 1. {
                let band = w * 0.42;
                let peak = (PI * sweep).sin().powi(2) * 0.2;
                let c = -band + (w + 2. * band) * sweep + (v - 0.5) * w * 0.35 - (v - 0.5).powi(2) * w * 0.5;
                let a = peak * (PI * v).sin().sqrt();
                across(c - band / 2., c, y0, white(0.), white(a));
                across(c, c + band / 2., y0, white(a), white(0.));
            }
        }
    }).absolute().inset_0()
}

/// 改动的日子，照参考写成 `月.日.年`（两位）。
fn stamp(at: u64) -> String { let (y, m, d, _, _) = fdl_core::time::civil(at); format!("{m:02}.{d:02}.{:02}", y.rem_euclid(100)) }

/// SOUL、MEMORY 的卡片：大写的名字、一行小字、最后改的日子、右下角的图标，不放内容。点开是整页的卡片（`sheet::file`），在那里看、改。
fn file_card(index: usize, owner: &str, name: &'static str, cx: &mut Context<Workspace>) -> AnyElement {
    let text = file(owner, name);
    let (about, empty) = about(name);
    let lk = look(name);
    let when = edited(owner, name).filter(|_| !files::blank(&text)).map(|(at, _)| stamp(at));
    let title = name.trim_end_matches(".md");
    let owner = owner.to_owned();
    let label = if name == files::MEMORY { tr("记忆", "Memory") } else { tr("设定", "Persona") };
    div().id(SharedString::from(format!("marginai-file-{index}"))).relative().flex_1().min_w_0().h(px(142.)).rounded(px(26.)).overflow_hidden()
        .bg(linear_gradient(135., linear_color_stop(lk.from, 0.), linear_color_stop(lk.to, 1.)))
        .children(paper().map(|p| img(std::path::PathBuf::from(p)).absolute().inset_0().size_full().rounded(px(26.)).object_fit(ObjectFit::Cover).grayscale(true).opacity(lk.paper)))
        .children(lk.glow.map(|g| div().absolute().inset_0().rounded(px(26.)).bg(linear_gradient(300., linear_color_stop(g, 0.), linear_color_stop(gpui::hsla(0., 0., 1., 0.), 0.45)))))
        .child(motion(index as f32 * 0.37, 26.))
        .child(div().absolute().inset_0().px(px(18.)).pt(px(16.)).pb(px(16.)).flex().flex_col()
            .child(div().text_size(px(24.)).line_height(px(28.)).font_weight(FontWeight::BOLD).text_color(gpui::white()).child(title))
            .child(div().mt(px(4.)).child(spaced("ACCESS WITH CARE", 10., 1.6, gpui::hsla(0., 0., 1., 0.55))))
            .child(div().flex_1())
            .child(div().flex().items_end().justify_between()
                .child(div().font_family(theme::MONO_FONT).text_size(px(15.)).line_height(px(18.)).text_color(gpui::hsla(0., 0., 1., 0.6)).children(when))
                .child(svg().path(SharedString::from(format!("editor-icons/{}.svg", lk.icon))).size(px(28.)).flex_none().text_color(gpui::hsla(0., 0., 1., 0.72)))))
        .active(|d| d.opacity(0.88))
        .on_click(cx.listener(move |w, _, window, cx| {
            window.blur(cx);
            haptic();
            let (owner, saved) = (owner.clone(), owner.clone());
            let save: Rc<dyn Fn(String)> = Rc::new(move |text| { let owner = saved.clone(); menu::dispatch(move |w, _, cx| {
                if let Err(e) = save_file(&owner, name, text) { toast(w, &crate::localized_format!("无法保存：{}", "Could not save: {}", e), cx); }
                cx.notify();
            }) });
            let clear = (name == files::MEMORY).then(|| {
                let owner = owner.clone();
                (tr("清空记忆", "Clear Memory").to_owned(), Rc::new(move || {
                    let blank = files::template(files::MEMORY, crate::settings::prefs().english).to_owned();
                    let (owner, t) = (owner.clone(), blank.clone());
                    menu::dispatch(move |w, _, cx| { if let Err(e) = save_file(&owner, files::MEMORY, t) { toast(w, &crate::localized_format!("无法清空记忆：{}", "Could not clear the memory: {}", e), cx); } cx.notify(); });
                    blank
                }) as Rc<dyn Fn() -> String>)
            });
            let f = sheet::File { title: format!("{label} · {name}"), about: about.to_owned(), text: file(&owner, name), empty: empty.to_owned(), save, clear };
            if !sheet::file(f) { toast(w, tr("无法打开", "Could not open"), cx); }
        }))
        .into_any_element()
}

/// 打开身份的编辑页：名字写进 `assistants.json`，角色、气质、标志和其他写回 `IDENTITY.md`。
fn edit_identity(w: &mut Workspace, cx: &mut Context<Workspace>) {
    let Some(a) = open_one() else { return };
    let id = files::Identity::parse(&file(&a.id, files::IDENTITY));
    let owner = a.id.clone();
    let shown = sheet::identity(&a.name, &id, move |name, next| {
        let owner = owner.clone();
        menu::dispatch(move |w, _, cx| {
            if !name.is_empty() { change_one(|a| a.name = name); }
            if next != files::Identity::parse(&file(&owner, files::IDENTITY)) {
                if let Err(e) = save_file(&owner, files::IDENTITY, next.render()) { toast(w, &crate::localized_format!("无法保存：{}", "Could not save: {}", e), cx); }
            }
            cx.notify();
        });
    });
    if !shown { toast(w, tr("无法打开编辑", "Could not open the editor"), cx); }
}

/// 身份（`IDENTITY.md`）直接摆出来：名字、角色那一行、VIBE 和气质，右边一圈是标志 emoji；底下一颗整宽的「编辑」。
fn identity_block(a: &Assistant, cx: &mut Context<Workspace>) -> Div {
    let id = files::Identity::parse(&file(&a.id, files::IDENTITY));
    let (_, empty) = about(files::IDENTITY);
    let line = (!id.character.is_empty()).then(|| id.character.clone()).or_else(|| summary(&id.notes));
    let open = |d: Stateful<Div>| d.on_click(cx.listener(|w, _, window, cx| { window.blur(cx); haptic(); edit_identity(w, cx); }));
    div().w_full().flex().flex_col()
        .child(div().w_full().px(px(20.)).flex().items_start().gap(px(14.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().truncate().text_size(px(28.)).line_height(px(34.)).font_weight(FontWeight::BOLD).text_color(Theme::text()).child(a.name.clone()))
                .child(div().mt(px(2.)).text_size(px(15.)).line_height(px(21.)).text_color(if line.is_some() { Theme::text_caption() } else { Theme::text_placeholder() })
                    .child(line.unwrap_or_else(|| empty.to_owned())))
                .when(!id.vibe.is_empty(), |d| d
                    .child(div().mt(px(14.)).child(spaced("VIBE", 12., 2., Theme::text_placeholder())))
                    .child(div().mt(px(4.)).text_size(px(17.)).line_height(px(24.)).text_color(Theme::text()).child(id.vibe.clone()))))
            .when(!id.emoji.is_empty(), |d| d.child(open(div().id("marginai-emoji").mt(px(2.)).size(px(52.)).flex_none().rounded_full().bg(Theme::fill_hover_strong())
                .flex().items_center().justify_center().text_size(px(26.)).active(|d| d.bg(Theme::fill_pressed())).child(id.emoji.clone())))))
        .child(open(div().id("marginai-identity-edit").mx(px(10.)).mt(px(20.)).h(px(44.)).rounded_full().bg(Theme::fill_hover_strong())
            .flex().items_center().justify_center().gap(px(8.)).active(|d| d.bg(Theme::fill_pressed()))
            .child(ui::icon("pen-line", 18., Theme::text()))
            .child(div().text_size(px(17.)).font_weight(FontWeight::MEDIUM).text_color(Theme::text()).child(tr("编辑", "Edit")))))
}

pub fn detail(cx: &mut Context<Workspace>) -> AnyElement {
    let list = stops();
    let at = list.iter().position(|id| *id == editing()).unwrap_or(0);
    let shift = swipe_offset();
    let Some(a) = open_one() else {
        // 最后一格「＋」：一个虚的圆，点它添加助手。
        let plus = div().id("marginai-plus").size(px(120.)).rounded_full().bg(general::card_bg()).border_1().border_color(theme::ca(craft::N1000, 0.08))
            .flex().items_center().justify_center().active(|d| d.bg(Theme::fill_pressed())).child(ui::icon("plus", 34., Theme::text_caption()))
            .on_click(cx.listener(|w, _, _, cx| { haptic(); add(w, cx); }));
        return div().w_full().pt(px(12.)).pb(px(24.)).flex().flex_col()
            .child(div().id("marginai-hero").w_full().px(px(24.)).flex().flex_col().items_center()
                .on_scroll(cx.listener(|_, ev: &ScrollEvent, _, cx| swipe(ev, cx)))
                .child(div().relative().left(px(shift)).child(plus))
                .child(div().mt(px(18.)).text_size(px(28.)).line_height(px(34.)).font_weight(FontWeight::BOLD).text_color(Theme::text_caption()).child(tr("添加助手", "Add Assistant")))
                .child(dots(at, list.len() - 1))
                .children(swipe_tick()))
            .into_any_element();
    };
    const SIZE: f32 = 120.;
    let glass = super::super::glass::supported();
    let badge = div().absolute().right(px(-4.)).bottom(px(-4.)).size(px(42.)).rounded_full()
        .map(|d| if glass { d.child(super::super::glass::page_pane("marginai-avatar-glass", None, Some(("sf:pencil", 22., Theme::text())), None)) }
            else { d.bg(Theme::bg_body()).shadow(theme::shadow_button()).flex().items_center().justify_center().child(ui::icon("pen-line", 20., Theme::text())) })
        .child(menu::page_button("marginai-avatar-menu", avatar_menu(&a)));
    // 从形象画的那张：在画是转圈，画好了先摆在头像的位置，底下选用 / 重画 / 放弃。
    let draft = DRAFT.with(|d| d.borrow().as_ref().filter(|(id, _)| *id == a.id).map(|(_, d)| match d { Draft::Drawing => None, Draft::Ready(img, _) => Some(img.clone()) }));
    let avatar = match &draft {
        Some(Some(image)) => img(image.clone()).size(px(SIZE)).flex_none().rounded_full().into_any_element(),
        Some(None) => div().size(px(SIZE)).flex_none().rounded_full().bg(general::card_bg()).flex().items_center().justify_center()
            .child(svg().path("editor-icons/spinner.svg").size(px(28.)).flex_none().text_color(Theme::text_caption())
                .with_animation("marginai-draw-spin", Animation::new(Duration::from_millis(900)).repeat(), |s, t| s.with_transformation(Transformation::rotate(percentage(t)))))
            .into_any_element(),
        None => face(&a, SIZE),
    };
    let shadow = matches!(draft, Some(Some(_))) || draft.is_none() && super::roles::avatar_image(a.avatar.as_deref(), 1.).is_some();
    let pick = |id: &'static str, label: &'static str, color: Hsla, on: fn(&mut Workspace, &mut Context<Workspace>)| div().id(id).px(px(14.)).h(px(36.)).flex().items_center().rounded_full()
        .active(|d| d.bg(Theme::fill_pressed())).text_size(px(16.)).text_color(color).child(label)
        .on_click(cx.listener(move |w, _, _, cx| { haptic(); on(w, cx); }));
    let choices = matches!(draft, Some(Some(_))).then(|| div().mt(px(12.)).flex().items_center().gap(px(4.))
        .child(pick("marginai-draft-use", tr("选用", "Use"), Theme::primary(), use_draft))
        .child(pick("marginai-draft-again", tr("重画", "Redraw"), Theme::primary(), draw_avatar))
        .child(pick("marginai-draft-drop", tr("放弃", "Discard"), Theme::text_caption(), |_, cx| { drop_draft(); cx.notify(); })));
    // 头像、名字、状态一起跟着手指挪；在动的时候头像菜单那颗先不出来（原生的按钮跟不上）。
    let moving = shift != 0.;
    let hero = div().id("marginai-hero").w_full().px(px(24.)).flex().flex_col().items_center()
        .on_scroll(cx.listener(|_, ev: &ScrollEvent, _, cx| swipe(ev, cx)))
        .child(div().relative().left(px(shift)).flex().flex_col().items_center()
            // 首字的圆底是半透明的，垫阴影会透出一团灰：只给图片垫。
            .child(div().relative().size(px(SIZE)).child(div().rounded_full().when(shadow, |d| d.shadow(theme::shadow_card())).child(avatar)).when(draft.is_none() && !moving, |d| d.child(badge)))
            .child(div().mt(px(18.)).max_w(px(300.)).truncate().text_size(px(28.)).line_height(px(34.)).font_weight(FontWeight::BOLD).text_color(Theme::text()).child(a.name.clone()))
            .child(div().mt(px(4.)).max_w(px(320.)).truncate().text_size(px(14.)).line_height(px(19.)).text_color(Theme::text_caption()).child(status(&a))))
        .children(choices)
        .child(dots(at, list.len() - 1))
        .children(swipe_tick());

    let body: Vec<AnyElement> = match SEGMENT.with(Cell::get) {
        0 => vec![
            identity_block(&a, cx).into_any_element(),
            div().w_full().px(px(10.)).flex().gap(px(12.))
                .child(file_card(0, &a.id, files::SOUL, cx)).child(file_card(1, &a.id, files::MEMORY, cx))
                .into_any_element(),
        ],
        _ => {
            // 核心：酒馆再选预设。
            let kind = a.core.kind();
            let mut core = vec![general::choice("marginai-core-menu", tr("核心", "Core"), core_name(kind), vec![
                menu::Item::new(CORE_TAVERN, core_name(Kind::Tavern), "theatermasks", 0).checked(kind == Kind::Tavern),
                menu::Item::new(CORE_AGENT, core_name(Kind::Agent), "sparkles", 0).checked(kind == Kind::Agent),
            ])];
            if kind == Kind::Tavern {
                let list = presets();
                let now = a.core.preset();
                let name = list.iter().find(|(id, _)| id == now).map_or_else(|| tr("找不到预设", "Preset missing").to_owned(), |(_, n)| n.clone());
                core.push(general::choice("marginai-preset-menu", tr("预设", "Preset"), name, list.iter().map(|(id, n)| menu::Item::new(key(PRESET, id), n.clone(), "", 0).checked(id == now)).collect()));
            }
            let follow = tr("跟随全局", "Follow Global");
            let model = a.model.as_ref().map_or_else(|| follow.to_owned(), |m| super::text::slot_name(&Slot { provider: m.provider.clone(), model: m.model.clone(), name: m.name.clone(), effort: String::new() }));
            core.push(general::choice("marginai-model-menu", tr("模型", "Model"), model, vec![
                menu::Item::new(MODEL_FOLLOW, follow, "", 0).checked(a.model.is_none()), menu::Item::new(MODEL_PICK, tr("选择模型…", "Choose Model…"), "", 1).checked(a.model.is_some()),
            ]));
            vec![general::card(core).into_any_element()]
        }
    };
    div().w_full().pt(px(12.)).pb(px(24.)).flex().flex_col()
        .child(hero)
        .child(div().mt(px(24.)).child(segments(cx)))
        .child(div().mt(px(24.)).flex().flex_col().gap(px(24.)).children(body))
        .into_any_element()
}

/// 详情页上的几个菜单、MarginAI 资料的位置，空间设置的「默认助手」（交给 `spaces.rs`）。
pub fn menu_action(action: &str, w: &mut Workspace, cx: &mut Context<Workspace>) -> bool {
    if let Some(id) = action.strip_prefix(SPACE) { super::super::spaces::pick_assistant(w, id, cx); return true; }
    if let Some(id) = action.strip_prefix(PRESET) { change_one(|a| a.core.set_preset(id)); }
    else if let Some(id) = action.strip_prefix(CHARACTER) { change_one(|a| a.character = Some(id.to_owned())); }
    else if let Some(id) = action.strip_prefix(VOICE) { change_one(|a| a.voice = Some(id.to_owned())); }
    else {
        match action {
            PLACE_LOCAL | PLACE_ICLOUD => set_place(w, if action == PLACE_ICLOUD { Place::ICloud } else { Place::Local }, cx),
            CORE_TAVERN | CORE_AGENT => change_one(|a| a.core.set_kind(if action == CORE_TAVERN { Kind::Tavern } else { Kind::Agent })),
            MODEL_FOLLOW => change_one(|a| a.model = None),
            MODEL_PICK => {
                let current = open_one().and_then(|a| a.model).map_or_else(Slot::default, |m| Slot { provider: m.provider, model: m.model, name: m.name, effort: String::new() });
                super::text::choose_model(current, Page::AssistantDetail, Rc::new(|_, s, cx| { change_one(|a| a.model = Some(Model { provider: s.provider, model: s.model, name: s.name })); cx.notify(); }), w, cx);
            }
            NO_CHARACTER => change_one(|a| a.character = None),
            NO_VOICE => change_one(|a| a.voice = None),
            AVATAR_CHANGE => change_avatar(w, cx),
            AVATAR_DRAW => draw_avatar(w, cx),
            AVATAR_RESET => set_avatar(None, cx),
            AVATAR_RENAME => if let Some(a) = open_one() { name_prompt(w, tr("助手名称", "Assistant Name"), &a.name, |name, _, _| change_one(|a| a.name = name), cx); },
            COPY => duplicate(w, cx),
            // 清空、删除：先用系统的确认框问一句。
            FORGET => {
                let id = editing();
                sheet::confirm(tr("清空记忆？", "Clear memory?"), tr("它记下的都会删掉，只留几个小标题。", "Everything it noted is removed; only the headings stay."), tr("清空", "Clear"), move || {
                    let id = id.clone();
                    menu::dispatch(move |w, _, cx| {
                        if let Err(e) = save_file(&id, files::MEMORY, files::template(files::MEMORY, crate::settings::prefs().english).to_owned()) { toast(w, &crate::localized_format!("无法清空记忆：{}", "Could not clear the memory: {}", e), cx); }
                        cx.notify();
                    });
                });
            }
            DELETE => {
                let Some(a) = open_one().filter(|a| !a.is_builtin()) else { return true };
                let id = a.id.clone();
                sheet::confirm(&crate::localized_format!("删除「{}」？", "Delete \u{201c}{}\u{201d}?", a.name), tr("它的设定、身份和记忆一起删掉，不能恢复。", "Its persona, identity and memory are deleted too. This can't be undone."), tr("删除", "Delete"), move || {
                    let id = id.clone();
                    menu::dispatch(move |w, _, cx| {
                        let photo = all().get(&id).and_then(|a| a.avatar.clone());
                        change(|a| { a.remove(&id); });
                        if let Err(e) = files::remove(&dir(), &id) { log::warn!("Could not remove the assistant's files: {e}"); }
                        discard(photo);
                        super::super::settings_back(w, cx);
                    });
                });
            }
            _ => return false,
        }
    }
    cx.notify();
    true
}
