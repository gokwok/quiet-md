//! 面板里的图：样式卡片的背景和封面、胶带、照片格。`UIImage` 要到上屏那一刻才解码，而且按原尺寸解；样式图库一页五十来张照片，
//! 点开的那一下全堆在主线程上，停一两秒。这里按要显示的大小在后台解好，回主线程再放进去；解好的留着，重排面板时当场就有。
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use block2::RcBlock;
use objc2::{msg_send, rc::Retained, runtime::{AnyClass, AnyObject}};
use objc2_core_foundation::CGSize;

use super::glass::ns_string;

/// 怎么摆：铺满一块，或者按高度缩好、横着一段段接下去的胶带。
#[derive(Clone, Copy, PartialEq)]
pub enum Fit { Fill, Tape }

/// 可以几个线程一起用的系统对象：`UIImage`、`UIFont`、`CIContext`、`NSCache`、`NSOperationQueue`（苹果的文档）。
pub struct Shared(pub Retained<AnyObject>);
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}
impl Shared { pub fn get(&self) -> *mut AnyObject { Retained::as_ptr(&self.0).cast_mut() } }

type Then = Box<dyn FnOnce(*mut AnyObject)>;
// 正在解的，和解好后要放进去的地方（可以没有：提前解的）。
thread_local! { static WAITING: RefCell<HashMap<String, Vec<Then>>> = RefCell::new(HashMap::new()); }

/// 解好的图。内存紧张时系统会自己清掉，再用到时重新解。
fn made() -> *mut AnyObject {
    static MADE: OnceLock<Shared> = OnceLock::new();
    MADE.get_or_init(|| unsafe {
        let cache: Retained<AnyObject> = msg_send![AnyClass::get(c"NSCache").unwrap(), new];
        let _: () = msg_send![&*cache, setTotalCostLimit: 64usize << 20];
        Shared(cache)
    }).get()
}

fn queue() -> *mut AnyObject {
    static QUEUE: OnceLock<Shared> = OnceLock::new();
    QUEUE.get_or_init(|| unsafe {
        let queue: Retained<AnyObject> = msg_send![AnyClass::get(c"NSOperationQueue").unwrap(), new];
        let _: () = msg_send![&*queue, setMaxConcurrentOperationCount: 3isize];
        // 25 = NSQualityOfServiceUserInitiated
        let _: () = msg_send![&*queue, setQualityOfService: 25isize];
        Shared(queue)
    }).get()
}

fn pixels(size: CGSize) -> (f64, f64) {
    let scale: f64 = unsafe { let screen: *mut AnyObject = msg_send![AnyClass::get(c"UIScreen").unwrap(), mainScreen]; msg_send![screen, scale] };
    ((size.width * scale).ceil(), (size.height * scale).ceil())
}

/// 把图放进 `view`：有现成的当场交给 `then`；没有就先空着，解好了淡进来。读不到的交一个空的。
pub unsafe fn put(view: *mut AnyObject, path: &str, size: CGSize, fit: Fit, then: impl FnOnce(*mut AnyObject, *mut AnyObject) + 'static) {
    unsafe {
        let (w, h) = pixels(size);
        let key = key(path, w, h, fit);
        let image: *mut AnyObject = msg_send![made(), objectForKey: ns_string(&key)];
        if !image.is_null() { then(view, image); return; }
        let Some(view) = Retained::retain(view) else { return };
        load(key, path, w, h, fit, Some(Box::new(move |image| {
            let to = Retained::as_ptr(&view).cast_mut();
            let fade: *mut AnyObject = msg_send![AnyClass::get(c"CATransition").unwrap(), animation];
            let _: () = msg_send![fade, setDuration: 0.18f64];
            let layer: *mut AnyObject = msg_send![to, layer];
            let _: () = msg_send![layer, addAnimation: fade, forKey: ns_string("picture")];
            then(to, image);
        })));
    }
}

/// 马上要用到的，先解着。
pub fn ahead(path: &str, size: CGSize, fit: Fit) {
    let (w, h) = pixels(size);
    let key = key(path, w, h, fit);
    let image: *mut AnyObject = unsafe { msg_send![made(), objectForKey: ns_string(&key)] };
    if image.is_null() { load(key, path, w, h, fit, None); }
}

fn key(path: &str, w: f64, h: f64, fit: Fit) -> String { format!("{w}x{h}{} {path}", if fit == Fit::Tape { "t" } else { "" }) }

fn load(key: String, path: &str, w: f64, h: f64, fit: Fit, then: Option<Then>) {
    let begun = WAITING.with(|waiting| {
        let mut waiting = waiting.borrow_mut();
        let begun = waiting.contains_key(&key);
        waiting.entry(key.clone()).or_default().extend(then);
        begun
    });
    if begun { return; }
    let path = path.to_owned();
    let work = RcBlock::new(move || unsafe {
        let image = read(&path, w, h, fit).map(Shared);
        if let Some(image) = &image {
            let size: CGSize = msg_send![image.get(), size];
            let _: () = msg_send![made(), setObject: image.get(), forKey: ns_string(&key), cost: (size.width * size.height * 4.) as usize];
        }
        let key = key.clone();
        let done = RcBlock::new(move || {
            let to = WAITING.with(|waiting| waiting.borrow_mut().remove(&key)).unwrap_or_default();
            for then in to { then(image.as_ref().map_or(std::ptr::null_mut(), Shared::get)); }
        });
        let main: *mut AnyObject = msg_send![AnyClass::get(c"NSOperationQueue").unwrap(), mainQueue];
        let _: () = msg_send![main, addOperationWithBlock: &*done];
    });
    unsafe { let _: () = msg_send![queue(), addOperationWithBlock: &*work]; }
}

/// 读一张、缩到够用的大小、解好码。
unsafe fn read(path: &str, w: f64, h: f64, fit: Fit) -> Option<Retained<AnyObject>> {
    unsafe {
        let open = |path: &str| { let image: *mut AnyObject = msg_send![AnyClass::get(c"UIImage").unwrap(), imageWithContentsOfFile: ns_string(path)]; image };
        let mut image = open(path);
        if image.is_null() { return None; }
        let mut size: CGSize = msg_send![image, size];
        if fit == Fit::Tape && w * size.height > h * size.width && let Some(wrapped) = super::washi::repeat_texture(std::path::Path::new(path)) {
            let continuous = open(&wrapped.to_string_lossy());
            if !continuous.is_null() { image = continuous; size = msg_send![image, size]; }
        }
        let k = if fit == Fit::Tape { h / size.height } else { (w / size.width).max(h / size.height) };
        let ready: *mut AnyObject = if k < 1. {
            msg_send![image, imageByPreparingThumbnailOfSize: CGSize::new((size.width * k).ceil(), (size.height * k).ceil())]
        } else {
            msg_send![image, imageByPreparingForDisplay]
        };
        Retained::retain(if ready.is_null() { image } else { ready })
    }
}
