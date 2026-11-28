//! 设置 › MarginAI › 模型 最下面的「电脑」：助手自己的远程沙箱（envd，`fdl_ai::computer`）的地址和 Key。
//! 两样都存在这台设备的钥匙串里（只在本机、不进 iCloud 也不进偏好）；都填了助手才有电脑（`config`）。
//! 「测试连接」向 `/health` 要一次，带 Key 回 204 就是通了。对话里的电脑工具也从这里发请求（`run`），网络是 reqwest，跑在助手的 tokio 运行时上。
use std::{cell::RefCell, time::{Duration, Instant}};

use gpui::*;

use crate::{app::Workspace, settings::{row_chevron, row_ink, tr}, theme::Theme, ui};
use super::{Field, Secret, general, menu};

const SERVICE: &str = "com.s1dashu.quietmd.computer";
const URL: Secret = Secret { service: SERVICE, account: "url" };
const KEY: Secret = Secret { service: SERVICE, account: "key" };

enum Health { Idle, Checking, Ok(f32), Failed(String) }

thread_local! {
    /// 钥匙串里的地址、Key 存没存（`None` 是还没查，进页面时清掉重查）。
    static SAVED: RefCell<Option<(String, Option<bool>)>> = const { RefCell::new(None) };
    static HEALTH: RefCell<Health> = const { RefCell::new(Health::Idle) };
}

/// 配好的电脑：地址和 Key 都在才有。
pub(crate) fn config() -> Option<fdl_ai::computer::Config> {
    let url = super::read_secret(URL).filter(|u| !u.trim().is_empty())?;
    let key = super::read_secret(KEY).filter(|k| !k.is_empty())?;
    Some(fdl_ai::computer::Config { url, key })
}

fn saved() -> (String, Option<bool>) {
    SAVED.with(|s| s.borrow_mut().get_or_insert_with(|| (super::read_secret(URL).unwrap_or_default(), super::key_saved(KEY))).clone())
}

/// 进模型页时重查。
pub fn opened() { SAVED.with(|s| *s.borrow_mut() = None); HEALTH.with(|h| *h.borrow_mut() = Health::Idle); }

fn http() -> Result<reqwest::Client, String> {
    // 不跟随重定向：Key 只发往填的这个地址。
    reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(150)).build().map_err(|e| e.to_string())
}

/// 回包最多收多少（再多的不要：`finish` 本来也只给模型头尾几千字）。
const BODY: usize = 4 << 20;

/// 跑一次电脑工具（在助手的 tokio 运行时上），交回给模型看的文字。
pub(crate) async fn run(cfg: &fdl_ai::computer::Config, dir: &str, call: &fdl_ai::run::Call) -> String {
    let r = match fdl_ai::computer::request(cfg, dir, call) { Ok(r) => r, Err(e) => return format!("错误：{e}") };
    let sent = async {
        let mut b = http().map_err(|e| (false, e))?.request(if r.method == "GET" { reqwest::Method::GET } else { reqwest::Method::POST }, &r.url);
        for (k, v) in &r.headers { b = b.header(k, v); }
        if !r.body.is_empty() { b = b.body(r.body.clone()); }
        let gone = |e: reqwest::Error| (e.is_timeout() && !e.is_connect(), e.to_string());
        let mut resp = b.send().await.map_err(gone)?;
        let status = resp.status().as_u16();
        let mut body = vec![];
        while let Some(chunk) = resp.chunk().await.map_err(gone)? {
            body.extend_from_slice(&chunk[..chunk.len().min(BODY.saturating_sub(body.len()))]);
            if body.len() >= BODY { break; }
        }
        Ok::<_, (bool, String)>((status, body))
    }.await;
    match sent {
        Ok((status, body)) => fdl_ai::computer::finish(call, status, &body),
        Err((true, _)) => "错误：等了 150 秒还没有结果（命令可能还在电脑上跑）。不要原样再跑一次；要跑很久的改成在后台运行、把输出写进文件，过后再读。".into(),
        Err((false, e)) => fdl_ai::computer::finish(call, 0, e.as_bytes()),
    }
}

/// 向 `/health` 要一次（在助手的 tokio 运行时上），交回状态码。
async fn health(cfg: fdl_ai::computer::Config) -> Result<u16, String> {
    let (tx, rx) = futures::channel::oneshot::channel();
    super::llm::runtime().spawn(async move {
        let url = format!("{}/health", cfg.url.trim().trim_end_matches('/'));
        let got = match http() { Ok(c) => c.get(url).header("X-Access-Token", cfg.key).send().await.map(|r| r.status().as_u16()).map_err(|e| e.to_string()), Err(e) => Err(e) };
        let _ = tx.send(got);
    });
    rx.await.unwrap_or_else(|_| Err(tr("请求中断了", "The request was interrupted").into()))
}

fn check(cx: &mut Context<Workspace>) {
    let Some(cfg) = config() else { return };
    HEALTH.with(|h| *h.borrow_mut() = Health::Checking);
    cx.notify();
    let start = Instant::now();
    cx.spawn(async move |this, cx| {
        let h = match health(cfg).await {
            Ok(200..=299) => Health::Ok(start.elapsed().as_secs_f32()),
            Ok(401 | 403) => Health::Failed(tr("Key 不对", "The key was rejected").into()),
            Ok(s) => Health::Failed(crate::localized_format!("服务回了 {}", "The service returned {}", s)),
            Err(e) => Health::Failed(e),
        };
        HEALTH.with(|x| *x.borrow_mut() = h);
        let _ = this.update(cx, |_, cx| cx.notify());
    }).detach();
}

/// 「电脑」一组：地址、Key、测试连接（两样都填了才有）。
pub fn section(cx: &mut Context<Workspace>) -> AnyElement {
    let (url, key) = saved();
    let line = |id: &'static str, title: &'static str, value: SharedString| div().id(id).w_full().h(px(54.)).px(px(18.)).flex().items_center().gap(px(12.))
        .active(|d| d.bg(Theme::fill_pressed()))
        .child(div().flex_none().text_size(px(17.)).text_color(row_ink()).child(title))
        .child(div().flex_1().min_w_0().flex().justify_end().child(div().truncate().text_size(px(17.)).text_color(Theme::text_caption()).child(value)))
        .child(ui::icon("chevron-right", 14., row_chevron()));
    let shown = if url.is_empty() { tr("未设置", "Not Set").to_owned() } else { url.split_once("://").map_or(url.as_str(), |(_, r)| r).to_owned() };
    let key_label = match key { Some(true) => tr("已保存", "Saved"), Some(false) => tr("添加", "Add"), None => tr("钥匙串暂不可用", "Keychain unavailable") };
    let mut rows = vec![
        line("computer-url", tr("地址", "Address"), shown.into()).on_click(cx.listener(|w, _, _, cx| edit_url(w, cx))).into_any_element(),
        line("computer-key", "Key", key_label.into()).on_click(cx.listener(|w, _, _, cx| edit_key(w, cx))).into_any_element(),
    ];
    if !url.is_empty() && key == Some(true) {
        let (meta, color) = HEALTH.with(|h| match &*h.borrow() {
            Health::Idle => (String::new(), Theme::text_caption()),
            Health::Checking => (tr("连接中…", "Connecting…").into(), Theme::text_caption()),
            Health::Ok(s) => (if crate::settings::prefs().english { format!("OK · {s:.1} s") } else { format!("可用 · {s:.1} 秒") }, Theme::text_caption()),
            Health::Failed(e) => (e.clone(), Theme::danger()),
        });
        rows.push(div().id("computer-test").w_full().min_h(px(52.)).px(px(18.)).py(px(12.)).flex().items_center().gap(px(12.)).active(|d| d.bg(Theme::fill_pressed()))
            .child(div().flex_none().text_size(px(17.)).text_color(Theme::primary()).child(tr("测试连接", "Test Connection")))
            .child(div().flex_1().min_w_0().flex().justify_end().child(div().line_clamp(2).text_size(px(15.)).text_color(color).child(meta)))
            .on_click(cx.listener(|_, _, _, cx| { super::super::glass::haptic(); check(cx); })).into_any_element());
    }
    general::titled(Some(tr("电脑", "Computer")), rows).into_any_element()
}

fn changed(status: i32, saved: bool, w: &mut Workspace, cx: &mut Context<Workspace>) {
    if status == 0 || !saved && status == super::ITEM_NOT_FOUND { opened(); cx.notify(); return; }
    log::warn!("Computer Keychain update returned {status}");
    w.show_toast_kind(ui::ToastKind::Error, tr("无法保存到钥匙串", "Could not save to the Keychain"), cx);
}

fn edit_url(w: &mut Workspace, cx: &mut Context<Workspace>) {
    super::super::glass::haptic();
    let (current, _) = saved();
    let body = tr("助手的远程沙箱（envd）的地址。地址和 Key 只存在这台设备的钥匙串里。", "The address of the assistant’s remote sandbox (envd). The address and key stay in this device’s Keychain.");
    let remove = (!current.is_empty()).then(|| tr("移除地址", "Remove Address"));
    if !super::prompt(tr("电脑地址", "Computer Address"), Some(body), "https://sandbox.example.com", &current, Field::Url, remove, move |value| {
        let url = value.map(|v| v.trim().trim_end_matches('/').to_owned());
        if url.as_deref().is_some_and(|u| !(u.starts_with("https://") || u.starts_with("http://")) || u.contains(char::is_whitespace)) {
            return menu::dispatch(|w, _, cx| w.show_toast_kind(ui::ToastKind::Error, tr("请输入以 http:// 或 https:// 开头的地址", "Enter an address starting with http:// or https://"), cx));
        }
        let status = match &url { Some(u) => super::save_secret(URL, u), None => super::delete_secret(URL) };
        let saved = url.is_some();
        menu::dispatch(move |w, _, cx| changed(status, saved, w, cx));
    }) { w.show_toast_kind(ui::ToastKind::Error, tr("无法打开地址设置", "Could not open address settings"), cx); }
}

fn edit_key(w: &mut Workspace, cx: &mut Context<Workspace>) {
    super::super::glass::haptic();
    let body = tr("沙箱的访问 Key，只存在这台设备的钥匙串里。", "The sandbox access key, stored only in this device’s Keychain.");
    let remove = (saved().1 == Some(true)).then(|| tr("移除 Key", "Remove Key"));
    if !super::prompt("Key", Some(body), "Key", "", Field::Secret, remove, move |value| {
        let status = match &value {
            Some(key) if !super::valid_key(key) => return menu::dispatch(|w, _, cx| w.show_toast_kind(ui::ToastKind::Error, tr("请输入有效的 Key", "Enter a valid key"), cx)),
            Some(key) => super::save_secret(KEY, key),
            None => super::delete_secret(KEY),
        };
        let saved = value.is_some();
        menu::dispatch(move |w, _, cx| changed(status, saved, w, cx));
    }) { w.show_toast_kind(ui::ToastKind::Error, tr("无法打开 Key 设置", "Could not open key settings"), cx); }
}
