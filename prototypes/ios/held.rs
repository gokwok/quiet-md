//! 各页手上留着的一份文件内容（MarginAI 的助手、图像库、写作设置……），主线程各留一份。
//! 进页面都要重读（另一台设备可能改过），可全局库多半在 iCloud 里，读一份要过一次文件协调，几毫秒到几十毫秒，一页有好几份：
//! 所以先照手上的画，在后台读，读到不一样的再换上、重画一次（`refresh`）。
//! 后台正读着时本机要改：先当场读到最新的再改（`change`），免得拿旧的盖掉别的设备刚写的；晚到的那份就不要了。
use std::{cell::RefCell, thread::LocalKey};

use gpui::{AppContext, Context};

use crate::app::Workspace;

pub struct Held<T> { value: Option<T>, load: fn() -> T, run: u64, reading: Option<u64> }
pub type Slot<T> = LocalKey<RefCell<Held<T>>>;

impl<T> Held<T> { pub const fn new(load: fn() -> T) -> Held<T> { Held { value: None, load, run: 0, reading: None } } }

/// 手上的那份，顺手往里添（读过的记下）；还没读过就当场读。
pub fn with<T: 'static, R>(slot: &'static Slot<T>, f: impl FnOnce(&mut T) -> R) -> R {
    slot.with(|h| { let h = &mut *h.borrow_mut(); f(h.value.get_or_insert_with(h.load)) })
}
pub fn get<T: Clone + 'static>(slot: &'static Slot<T>) -> T { with(slot, |v| v.clone()) }

/// 本机要改（`f` 里写回文件）：后台正在读就先当场读到最新的。
pub fn change<T: 'static, R>(slot: &'static Slot<T>, f: impl FnOnce(&mut T) -> R) -> R {
    slot.with(|h| { let h = &mut *h.borrow_mut(); if h.reading.take().is_some() { h.value = None; } });
    with(slot, f)
}

pub fn set<T: 'static>(slot: &'static Slot<T>, value: T) { slot.with(|h| { let h = &mut *h.borrow_mut(); (h.value, h.reading) = (Some(value), None); }) }
/// 手上的不算数了（换了存放位置）：下次用时当场读。
pub fn forget<T: 'static>(slot: &'static Slot<T>) { slot.with(|h| { let h = &mut *h.borrow_mut(); (h.value, h.reading) = (None, None); }) }
pub fn loaded<T: 'static>(slot: &'static Slot<T>) -> bool { slot.with(|h| h.borrow().value.is_some()) }
pub fn reading<T: 'static>(slot: &'static Slot<T>) -> bool { slot.with(|h| h.borrow().reading.is_some()) }

/// 后台重读。手上还没有时不用：画到它时会当场读，读到的就是新的。
pub fn refresh<T: PartialEq + Send + 'static>(slot: &'static Slot<T>, cx: &mut Context<Workspace>) {
    if loaded(slot) { read(slot, slot.with(|h| h.borrow().load), |_, _| {}, cx); }
}

/// 在后台用 `load` 读，读完换上，再叫 `then`（换没换）。手上本来没有的，换上也不用重画。
pub fn read<T: PartialEq + Send + 'static>(slot: &'static Slot<T>, load: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(bool, &mut Context<Workspace>) + 'static, cx: &mut Context<Workspace>) {
    let run = slot.with(|h| { let h = &mut *h.borrow_mut(); h.run += 1; h.reading = Some(h.run); h.run });
    let task = cx.background_spawn(async move { load() });
    cx.spawn(async move |this, cx| {
        let new = task.await;
        let Some(changed) = slot.with(|h| {
            let h = &mut *h.borrow_mut();
            if h.reading != Some(run) { return None; }
            h.reading = None;
            let changed = h.value.as_ref().is_some_and(|old| *old != new);
            h.value = Some(new);
            Some(changed)
        }) else { return };
        let _ = this.update(cx, |_, cx| { if changed { cx.notify(); } then(changed, cx); });
    }).detach();
}
