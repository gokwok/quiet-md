//! 空间在 iCloud 里时上传到哪了，接在「存放位置」的值后面：移进 iCloud 只是交给系统，几百 MB 还要在后台慢慢传。
//! 只在空间设置这一页开着时看，离开就停。在后台线程读每个文件的资源值，不下载也不改文件；读一个约 1 毫秒，
//! 所以传的时候只复查还没传完的那些，它们都传完了再整个看一遍。
use crate::app::{View, Workspace};
use crate::apple_files::{resource, truth, url};
use crate::settings::{Page, tr};
use fdl_core::file_io::{UploadProgress, UploadState};
use fdl_core::spaces::Location;
use gpui::{Context, SharedString};
use objc2::msg_send;
use objc2::runtime::AnyObject;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 还在传时隔几秒看一次；都传完了隔久一点。
const BUSY: u32 = 2;
const IDLE: u32 = 10;
/// 刚放进去的文件系统会先报几秒错，随后自己好：连着这么多次都是出错才照实说，之前算等待上传。
const PATIENCE: u32 = 5;
/// `NSUbiquitousFileNotUploadedDueToQuotaError`、`NSUbiquitousFileUbiquityServerNotAvailable`（`FoundationErrors.h`）。
const QUOTA: isize = 4354;
const OFFLINE: isize = 4355;

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    static NSURLIsUbiquitousItemKey: *mut AnyObject;
    static NSURLUbiquitousItemIsUploadedKey: *mut AnyObject;
    static NSURLUbiquitousItemIsUploadingKey: *mut AnyObject;
    static NSURLUbiquitousItemUploadingErrorKey: *mut AnyObject;
    static NSURLUbiquitousItemIsExcludedFromSyncKey: *mut AnyObject;
}

/// 看到的结果。`Off`：没登录 iCloud 或关了 iCloud 云盘。
#[derive(Clone, Copy, PartialEq)]
enum Seen { Off, Up(UploadProgress) }

thread_local! {
    /// 上次看到的，和它是哪个空间的。
    static SEEN: RefCell<Option<(PathBuf, Seen)>> = const { RefCell::new(None) };
    static LIVE: Cell<bool> = const { Cell::new(false) };
}

/// 「存放位置」的值。还没看出来时只写 iCloud。
pub(super) fn label(root: &Path) -> SharedString {
    let seen = SEEN.with(|s| s.borrow().as_ref().filter(|(r, _)| r == root).map(|(_, s)| *s));
    match seen {
        None => "iCloud".into(),
        Some(Seen::Off) => tr("iCloud 不可用", "iCloud is unavailable").into(),
        Some(Seen::Up(p)) => match p {
            UploadProgress::Synced => tr("iCloud · 已同步", "iCloud · Synced").into(),
            UploadProgress::Uploading(n) => crate::localized_format!("iCloud · 正在上传，还剩 {} 个文件", "iCloud · Uploading, {} left", n).into(),
            UploadProgress::Waiting(n) => crate::localized_format!("iCloud · 等待上传，还剩 {} 个文件", "iCloud · Waiting, {} left", n).into(),
            UploadProgress::Full(n) => crate::localized_format!("iCloud 已满，{} 个文件未上传", "iCloud is full, {} not uploaded", n).into(),
            UploadProgress::Failed(n) => crate::localized_format!("iCloud 上传出错，{} 个文件未上传", "Upload failed, {} not uploaded", n).into(),
        },
    }
}

/// 空间设置这一页开着：开始看（已经在看就不用）。每次画这一页都会调。
pub(super) fn follow(cx: &mut Context<Workspace>) {
    if LIVE.with(|l| l.replace(true)) { return; }
    struct Live;
    impl Drop for Live { fn drop(&mut self) { LIVE.with(|l| l.set(false)); } }
    let live = Live;
    cx.spawn(async move |this, cx| {
        let _live = live;
        let (mut left, mut failures): (Vec<PathBuf>, u32) = (vec![], 0);
        let mut last: Option<PathBuf> = None;
        loop {
            // 这一页不在了就停；空间在本机或正在移动时先不看。
            let Ok(Some(root)) = this.read_with(cx, |w, _| open(w).then(|| root(w))) else { return };
            if root != last { (left, failures, last) = (vec![], 0, root.clone()); }
            let mut wait = BUSY;
            if let Some(root) = root {
                let (at, rest) = (root.clone(), std::mem::take(&mut left));
                let (mut seen, rest) = cx.background_executor().spawn(async move { look(&at, rest) }).await;
                left = rest;
                failures = if matches!(seen, Some(Seen::Up(UploadProgress::Failed(_)))) { failures + 1 } else { 0 };
                if let Some(Seen::Up(UploadProgress::Failed(n))) = seen && failures < PATIENCE { seen = Some(Seen::Up(UploadProgress::Waiting(n))); }
                if matches!(seen, Some(Seen::Up(UploadProgress::Synced))) { wait = IDLE; }
                let next = seen.map(|s| (root, s));
                if SEEN.with(|s| *s.borrow() != next) {
                    SEEN.with(|s| *s.borrow_mut() = next);
                    if this.update(cx, |_, cx| cx.notify()).is_err() { return; }
                }
            }
            // 一秒一秒地等：离开这一页马上停，再进来就重新看。
            for _ in 0..wait {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if !this.read_with(cx, |w, _| open(w)).unwrap_or(false) { return; }
            }
        }
    }).detach();
}

fn open(w: &Workspace) -> bool { w.view == View::Settings && super::settings_detail() && w.settings_page == Page::Library }

fn root(w: &Workspace) -> Option<PathBuf> {
    if super::spaces::moving() { return None; }
    crate::space::current(w).filter(|s| s.location == Location::ICloud).map(|s| s.root.clone())
}

/// 看一遍（后台线程）：先只看上次没传完的 `left`，它们都好了再看整个空间。返回结果和还没传完的文件。
fn look(root: &Path, left: Vec<PathBuf>) -> (Option<Seen>, Vec<PathBuf>) {
    if !super::spaces::signed_in() { return (Some(Seen::Off), vec![]); }
    let check = |files: Vec<PathBuf>| {
        let all: Vec<_> = files.into_iter().filter_map(|p| state(&p).map(|s| (p, s))).collect();
        let progress = UploadProgress::of(all.iter().map(|(_, s)| *s));
        (progress, all.into_iter().filter(|(_, s)| *s != UploadState::Uploaded).map(|(p, _)| p).collect::<Vec<_>>())
    };
    let (mut progress, mut rest) = check(left);
    if rest.is_empty() { (progress, rest) = check(files(root)); }
    (progress.map(Seen::Up), rest)
}

/// 文件夹里的所有文件。以「.」开头的不算（`.DS_Store`、还没下载的占位）。
fn files(root: &Path) -> Vec<PathBuf> {
    let (mut out, mut dirs) = (vec![], vec![root.to_path_buf()]);
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if e.file_name().as_encoded_bytes().starts_with(b".") { continue; }
            match e.file_type() { Ok(t) if t.is_dir() => dirs.push(e.path()), Ok(t) if t.is_file() => out.push(e.path()), _ => {} }
        }
    }
    out
}

/// 一个文件传得怎样；不归 iCloud 管的（刚删掉、系统不同步的）是 `None`。
fn state(file: &Path) -> Option<UploadState> {
    objc2::rc::autoreleasepool(|_| unsafe {
        let u = url(file).ok()?;
        let is = |key| resource(u, key).is_ok_and(truth);
        if !is(NSURLIsUbiquitousItemKey) || is(NSURLUbiquitousItemIsExcludedFromSyncKey) { return None; }
        if is(NSURLUbiquitousItemIsUploadedKey) { return Some(UploadState::Uploaded); }
        if is(NSURLUbiquitousItemIsUploadingKey) { return Some(UploadState::Uploading); }
        let error = resource(u, NSURLUbiquitousItemUploadingErrorKey).unwrap_or(std::ptr::null_mut());
        if error.is_null() { return Some(UploadState::Waiting); }
        let code: isize = msg_send![error, code];
        Some(match code { QUOTA => UploadState::Full, OFFLINE => UploadState::Waiting, _ => UploadState::Failed })
    })
}
