//! 助手页 SOUL、MEMORY 两张卡片的原生画法（`assistant_list.rs` 里放占位 `slot`，同玻璃的规矩：每帧点到才露面）。
//!
//! 整张是 Core Animation 的图层，动效由系统的渲染进程跑，GPUI 不用每帧重画：
//! 底色是斜着的两色渐变，上面几团很大的径向渐变当「色块」，各自沿一圈慢慢漂、略微胀缩（几张错开）；
//! 一角有一片亮一点的「折痕」，边上一道细亮线带一点影子，形状来回慢慢变；再盖一层细颗粒、顶上一抹亮、底下一点暗，
//! 边缘一圈细的亮边（左上亮、右下淡），看着有点厚度。字（名字、ACCESS WITH CARE、日子）和右下角的图标也是原生的。
//! 不接触摸：点按落到下面的 GPUI 元素上。开了「减弱动态效果」只画静止的一帧；不在屏幕上、藏起时系统不画。
//! 卡片放在一层裁到顶栏以下的容器里（`chrome_top`），滚上去时在顶栏底边截住，压在顶栏的玻璃下面。
use std::cell::{Cell, RefCell};

use gpui::*;
use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{Encoding, RefEncode};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::glass::ns_string;

#[repr(C)] struct CGPath { _private: [u8; 0] }
unsafe impl RefEncode for CGPath { const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGPath", &[])); }
#[repr(C)] struct CGColor { _private: [u8; 0] }
unsafe impl RefEncode for CGColor { const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[])); }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Soul, Memory }

#[derive(Clone, PartialEq, Debug)]
struct Look { kind: Kind, dark: bool, still: bool, w: f64, h: f64 }
struct Card { frame: Option<CGRect>, key: &'static str, view: *mut AnyObject, date: *mut AnyObject, look: Option<Look>, text: String, seen: bool, shown: bool }

thread_local! {
    static CARDS: RefCell<Vec<Card>> = const { RefCell::new(Vec::new()) };
    static HOST_FRAME: Cell<Option<CGRect>> = const { Cell::new(None) };
    static HOST: Cell<*mut AnyObject> = const { Cell::new(std::ptr::null_mut()) };
    static ALLOWED: Cell<bool> = const { Cell::new(false) };
    static GRAIN: Cell<*mut AnyObject> = const { Cell::new(std::ptr::null_mut()) };
}

/// 圆角，和占位的 GPUI 元素一样。
pub const RADIUS: f64 = 26.;

/// 每帧开头（`glass::begin` 里）调用：同玻璃，`allowed` 为假全藏，这一帧没被点到的下一帧藏起。
pub fn begin(allowed: bool, window: &Window) {
    ALLOWED.with(|a| a.set(allowed));
    CARDS.with(|c| for card in c.borrow_mut().iter_mut() { card.seen = false; if !allowed { card.set_shown(false); } });
    window.on_next_frame(|_, _| CARDS.with(|c| for card in c.borrow_mut().iter_mut() { if !card.seen { card.set_shown(false); } }));
}

impl Card {
    fn set_shown(&mut self, on: bool) {
        if self.shown != on && super::shot::show(self.view, on) { self.shown = on; }
    }
}

/// 放在 GPUI 元素里的占位：这个元素的位置上摆一张原生卡片。`date` 是左下角的日子（空的不写）。
pub fn slot(key: &'static str, kind: Kind, date: String) -> impl IntoElement {
    canvas(move |bounds, window, _| place(key, kind, date, bounds, window), |_, _, _, _| {}).absolute().inset_0()
}

fn still() -> bool {
    unsafe extern "C" {
        fn UIAccessibilityIsReduceMotionEnabled() -> bool;
        static UIAccessibilityReduceMotionStatusDidChangeNotification: *mut AnyObject;
    }
    // 两张卡片共用，系统设置改变时在主队列上失效。
    thread_local! {
        static STILL: Cell<Option<bool>> = const { Cell::new(None) };
        static OBSERVER: objc2::rc::Retained<AnyObject> = unsafe {
            let center: *mut AnyObject = msg_send![class(c"NSNotificationCenter"), defaultCenter];
            let main: *mut AnyObject = msg_send![class(c"NSOperationQueue"), mainQueue];
            let changed = block2::RcBlock::new(|_: *mut AnyObject| STILL.with(|s| s.set(None)));
            msg_send![center, addObserverForName: UIAccessibilityReduceMotionStatusDidChangeNotification, object: std::ptr::null_mut::<AnyObject>(), queue: main, usingBlock: &*changed]
        };
    }
    STILL.with(|s| s.get().unwrap_or_else(|| {
        OBSERVER.with(|_| {});
        let value = unsafe { UIAccessibilityIsReduceMotionEnabled() };
        s.set(Some(value));
        value
    }))
}
fn class(name: &std::ffi::CStr) -> &'static AnyClass { AnyClass::get(name).unwrap() }
fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect { CGRect::new(CGPoint::new(x, y), CGSize::new(w, h)) }

fn place(key: &'static str, kind: Kind, date: String, bounds: Bounds<Pixels>, window: &Window) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else { return; };
    let RawWindowHandle::UiKit(handle) = handle.as_raw() else { return; };
    let parent = super::shot::overlay(handle.ui_view.as_ptr() as *mut AnyObject);
    let view_size = window.viewport_size();
    let top = f64::from(super::chrome_top());
    unsafe {
        // 裁到顶栏以下的那一层：放在最底下，玻璃按钮都在它上面。
        let mut host = HOST.with(|h| h.get());
        if host.is_null() {
            host = msg_send![class(c"UIView"), new];
            let _: () = msg_send![host, setUserInteractionEnabled: false];
            let _: () = msg_send![host, setClipsToBounds: true];
            let _: () = msg_send![parent, insertSubview: host, atIndex: 0isize];
            HOST.with(|h| h.set(host));
        }
        let frame = rect(0., top, f64::from(view_size.width), (f64::from(view_size.height) - top).max(0.));
        if HOST_FRAME.with(|f| f.replace(Some(frame))) != Some(frame) { let _: () = msg_send![host, setFrame: frame]; }
        CARDS.with(|c| {
            let mut cards = c.borrow_mut();
            let ix = match cards.iter().position(|c| c.key == key) {
                Some(ix) => ix,
                None => {
                    let view: *mut AnyObject = msg_send![class(c"UIView"), new];
                    let _: () = msg_send![view, setUserInteractionEnabled: false];
                    let _: () = msg_send![view, setHidden: true];
                    let _: () = msg_send![host, addSubview: view];
                    cards.push(Card { frame: None, key, view, date: std::ptr::null_mut(), look: None, text: String::new(), seen: false, shown: false });
                    cards.len() - 1
                }
            };
            let card = &mut cards[ix];
            card.seen = true;
            let (x, y, w, h) = (f64::from(bounds.origin.x), f64::from(bounds.origin.y) - top, f64::from(bounds.size.width), f64::from(bounds.size.height));
            let frame = rect(x, y, w, h);
            if card.frame != Some(frame) { card.frame = Some(frame); let _: () = msg_send![card.view, setFrame: frame]; }
            let look = Look { kind, dark: crate::theme::dark(), still: still(), w: (w * 2.).round() / 2., h: (h * 2.).round() / 2. };
            if card.look.as_ref() != Some(&look) && w > 1. && h > 1. {
                card.date = build(card.view, &look);
                card.look = Some(look);
                card.text = String::new();
            }
            if card.text != date && !card.date.is_null() {
                let _: () = msg_send![card.date, setText: ns_string(&date)];
                card.text = date;
            }
            card.set_shown(ALLOWED.with(|a| a.get()));
        });
    }
}

/// 一团颜色：颜色和不透明度、直径（按卡片宽）、漂的那一圈（按卡片的宽高，0–1）、一圈多久。
struct Blob { rgb: u32, alpha: f64, size: f64, path: &'static [(f64, f64)], secs: f64 }

/// 两张卡片的配色（照参考录屏调的；SOUL 浅色是橄榄灰带一团淡黄绿，深色是灰紫）。
fn palette(kind: Kind, dark: bool) -> ((u32, u32), [Blob; 3]) {
    match (kind, dark) {
        (Kind::Soul, false) => ((0xa9a88e, 0x7f7e67), [
            Blob { rgb: 0xe9efb4, alpha: 0.75, size: 1.15, path: &[(0.22, 0.78), (0.58, 0.58), (0.46, 0.26), (0.14, 0.42)], secs: 11. },
            Blob { rgb: 0xcdc9a2, alpha: 0.55, size: 0.95, path: &[(0.82, 0.18), (0.62, 0.62), (0.94, 0.58)], secs: 13. },
            Blob { rgb: 0x656450, alpha: 0.6, size: 1.0, path: &[(0.95, 0.98), (0.66, 1.05), (1.02, 0.72)], secs: 9. },
        ]),
        (Kind::Soul, true) => ((0x9a878a, 0x6a5a5e), [
            Blob { rgb: 0xd2bcc0, alpha: 0.6, size: 1.15, path: &[(0.22, 0.78), (0.58, 0.58), (0.46, 0.26), (0.14, 0.42)], secs: 11. },
            Blob { rgb: 0xb39aa0, alpha: 0.5, size: 0.95, path: &[(0.82, 0.18), (0.62, 0.62), (0.94, 0.58)], secs: 13. },
            Blob { rgb: 0x4f4246, alpha: 0.6, size: 1.0, path: &[(0.95, 0.98), (0.66, 1.05), (1.02, 0.72)], secs: 9. },
        ]),
        (Kind::Memory, _) => ((0x5b23cc, 0x2a2794), [
            Blob { rgb: 0xab90fa, alpha: 0.7, size: 1.05, path: &[(0.7, 0.2), (0.4, 0.38), (0.6, 0.62), (0.86, 0.42)], secs: 12. },
            Blob { rgb: 0xdb52dc, alpha: 0.65, size: 0.9, path: &[(1.0, 0.95), (0.78, 0.82), (0.95, 0.62)], secs: 10. },
            Blob { rgb: 0x221c78, alpha: 0.7, size: 1.1, path: &[(0.05, 0.08), (0.3, 0.0), (0.12, 0.35)], secs: 14. },
        ]),
    }
}

unsafe fn color(rgb: u32, alpha: f64) -> *mut AnyObject {
    let c = |s: u32| f64::from((rgb >> s) & 0xff) / 255.;
    unsafe { msg_send![class(c"UIColor"), colorWithRed: c(16), green: c(8), blue: c(0), alpha: alpha] }
}
unsafe fn cg(rgb: u32, alpha: f64) -> *const CGColor { unsafe { msg_send![color(rgb, alpha), CGColor] } }
unsafe fn colors(list: &[(u32, f64)]) -> *mut AnyObject {
    unsafe {
        let arr: *mut AnyObject = msg_send![class(c"NSMutableArray"), array];
        for &(rgb, a) in list { let _: () = msg_send![arr, addObject: cg(rgb, a) as *mut AnyObject]; }
        arr
    }
}
unsafe fn layer(name: &std::ffi::CStr, frame: CGRect) -> *mut AnyObject {
    unsafe { let l: *mut AnyObject = msg_send![class(name), layer]; let _: () = msg_send![l, setFrame: frame]; l }
}
unsafe fn forever(anim: *mut AnyObject, secs: f64, offset: f64) {
    unsafe {
        let _: () = msg_send![anim, setDuration: secs];
        let _: () = msg_send![anim, setRepeatCount: f32::INFINITY];
        let _: () = msg_send![anim, setRemovedOnCompletion: false];
        // 错开：从这一圈的某处开始。
        let _: () = msg_send![anim, setTimeOffset: offset * secs];
    }
}

/// 折痕的形状：从左边往下弯到底边，`t` 在两种弯法之间（0–1）。
unsafe fn fold(w: f64, h: f64, t: f64, closed: bool) -> *const CGPath {
    unsafe {
        let p: *mut AnyObject = msg_send![class(c"UIBezierPath"), bezierPath];
        let lerp = |a: f64, b: f64| a + (b - a) * t;
        let _: () = msg_send![p, moveToPoint: CGPoint::new(-2., h * lerp(0.04, 0.16))];
        let _: () = msg_send![p, addCurveToPoint: CGPoint::new(w * lerp(0.74, 0.88), h + 2.), controlPoint1: CGPoint::new(w * lerp(0.1, 0.2), h * lerp(0.52, 0.6)), controlPoint2: CGPoint::new(w * lerp(0.38, 0.5), h * lerp(0.86, 0.9))];
        if closed {
            let _: () = msg_send![p, addLineToPoint: CGPoint::new(-2., h + 2.)];
            let _: () = msg_send![p, closePath];
        }
        msg_send![p, CGPath]
    }
}

/// 细颗粒：一小块随机的明暗点，平铺（只做一次）。
unsafe fn grain() -> *mut AnyObject {
    let cur = GRAIN.with(|g| g.get());
    if !cur.is_null() { return cur; }
    const SIDE: u32 = 96;
    let Some(mut pix) = resvg::tiny_skia::Pixmap::new(SIDE, SIDE) else { return std::ptr::null_mut(); };
    let mut seed: u32 = 0x9e37_79b9;
    for px in pix.data_mut().chunks_exact_mut(4) {
        seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5;
        let a = (seed & 0xff) as f32 / 255.;
        let a = (a * a * 26.) as u8;
        // 一半亮点一半暗点（预乘过的颜色）。
        let v = if seed & 0x100 != 0 { a } else { 0 };
        px.copy_from_slice(&[v, v, v, a]);
    }
    let Ok(png) = pix.encode_png() else { return std::ptr::null_mut(); };
    unsafe {
        let data: *mut AnyObject = msg_send![class(c"NSData"), dataWithBytes: png.as_ptr() as *const std::ffi::c_void, length: png.len()];
        let image: *mut AnyObject = msg_send![class(c"UIImage"), imageWithData: data, scale: 2f64];
        let pattern: *mut AnyObject = msg_send![class(c"UIColor"), colorWithPatternImage: image];
        let _: *mut AnyObject = msg_send![pattern, retain];
        GRAIN.with(|g| g.set(pattern));
        pattern
    }
}

/// 照 `look` 重新摆一张卡片的图层和字，交回日子那个标签。
unsafe fn build(view: *mut AnyObject, look: &Look) -> *mut AnyObject {
    unsafe {
        let subs: *mut AnyObject = msg_send![view, subviews];
        let n: usize = msg_send![subs, count];
        for i in (0..n).rev() { let v: *mut AnyObject = msg_send![subs, objectAtIndex: i]; let _: () = msg_send![v, removeFromSuperview]; }
        let root: *mut AnyObject = msg_send![view, layer];
        let sublayers: *mut AnyObject = msg_send![root, sublayers];
        if !sublayers.is_null() {
            let copy: *mut AnyObject = msg_send![sublayers, copy];
            let n: usize = msg_send![copy, count];
            for i in 0..n { let l: *mut AnyObject = msg_send![copy, objectAtIndex: i]; let _: () = msg_send![l, removeFromSuperlayer]; }
            let _: () = msg_send![copy, release];
        }
        let (w, h) = (look.w, look.h);
        let all = rect(0., 0., w, h);
        let _: () = msg_send![root, setCornerRadius: RADIUS];
        let _: () = msg_send![root, setCornerCurve: ns_string("continuous")];
        let _: () = msg_send![root, setMasksToBounds: true];
        let motion = !look.still;
        let ((from, to), blobs) = palette(look.kind, look.dark);
        let offset = if look.kind == Kind::Memory { 0.37 } else { 0. };

        let base = layer(c"CAGradientLayer", all);
        let _: () = msg_send![base, setColors: colors(&[(from, 1.), (to, 1.)])];
        let _: () = msg_send![base, setStartPoint: CGPoint::new(0., 0.)];
        let _: () = msg_send![base, setEndPoint: CGPoint::new(1., 1.)];
        let _: () = msg_send![root, addSublayer: base];

        for (i, b) in blobs.iter().enumerate() {
            let d = w * b.size;
            let blob = layer(c"CAGradientLayer", rect(0., 0., d, d));
            let _: () = msg_send![blob, setType: ns_string("radial")];
            let _: () = msg_send![blob, setColors: colors(&[(b.rgb, b.alpha), (b.rgb, b.alpha * 0.45), (b.rgb, 0.)])];
            let locations: *mut AnyObject = msg_send![class(c"NSMutableArray"), array];
            for l in [0f64, 0.45, 1.] { let num: *mut AnyObject = msg_send![class(c"NSNumber"), numberWithDouble: l]; let _: () = msg_send![locations, addObject: num]; }
            let _: () = msg_send![blob, setLocations: locations];
            let _: () = msg_send![blob, setStartPoint: CGPoint::new(0.5, 0.5)];
            let _: () = msg_send![blob, setEndPoint: CGPoint::new(1., 1.)];
            let at = |p: (f64, f64)| CGPoint::new(p.0 * w, p.1 * h);
            let _: () = msg_send![blob, setPosition: at(b.path[0])];
            if motion {
                let values: *mut AnyObject = msg_send![class(c"NSMutableArray"), array];
                for &p in b.path.iter().chain(std::iter::once(&b.path[0])) { let v: *mut AnyObject = msg_send![class(c"NSValue"), valueWithCGPoint: at(p)]; let _: () = msg_send![values, addObject: v]; }
                let drift: *mut AnyObject = msg_send![class(c"CAKeyframeAnimation"), animationWithKeyPath: ns_string("position")];
                let _: () = msg_send![drift, setValues: values];
                let _: () = msg_send![drift, setCalculationMode: ns_string("cubic")];
                forever(drift, b.secs, offset + i as f64 * 0.21);
                let _: () = msg_send![blob, addAnimation: drift, forKey: ns_string("drift")];
                let breathe: *mut AnyObject = msg_send![class(c"CABasicAnimation"), animationWithKeyPath: ns_string("transform.scale")];
                let (a, z): (*mut AnyObject, *mut AnyObject) = (msg_send![class(c"NSNumber"), numberWithDouble: 0.88f64], msg_send![class(c"NSNumber"), numberWithDouble: 1.14f64]);
                let _: () = msg_send![breathe, setFromValue: a];
                let _: () = msg_send![breathe, setToValue: z];
                let _: () = msg_send![breathe, setAutoreverses: true];
                let ease: *mut AnyObject = msg_send![class(c"CAMediaTimingFunction"), functionWithName: ns_string("easeInEaseOut")];
                let _: () = msg_send![breathe, setTimingFunction: ease];
                forever(breathe, b.secs * 0.45, offset + i as f64 * 0.33);
                let _: () = msg_send![blob, addAnimation: breathe, forKey: ns_string("breathe")];
            }
            let _: () = msg_send![root, addSublayer: blob];
        }

        // 折痕：亮的一片（渐变，用形状遮出来）和沿边一道细亮线、带一点影子。
        let sheet = layer(c"CAGradientLayer", all);
        let _: () = msg_send![sheet, setColors: colors(&[(0xffffff, 0.04), (0xffffff, if look.kind == Kind::Memory { 0.2 } else { 0.24 })])];
        let _: () = msg_send![sheet, setStartPoint: CGPoint::new(0., 0.)];
        let _: () = msg_send![sheet, setEndPoint: CGPoint::new(0.7, 1.)];
        let mask = layer(c"CAShapeLayer", all);
        let _: () = msg_send![mask, setPath: fold(w, h, 0., true)];
        let _: () = msg_send![sheet, setMask: mask];
        let _: () = msg_send![root, addSublayer: sheet];
        let edge = layer(c"CAShapeLayer", all);
        let _: () = msg_send![edge, setPath: fold(w, h, 0., false)];
        let _: () = msg_send![edge, setFillColor: std::ptr::null::<CGColor>()];
        let _: () = msg_send![edge, setStrokeColor: cg(0xffffff, 0.16)];
        let _: () = msg_send![edge, setLineWidth: 1.5f64];
        let _: () = msg_send![edge, setShadowColor: cg(0x000000, 1.)];
        let _: () = msg_send![edge, setShadowOpacity: if look.kind == Kind::Memory { 0.5f32 } else { 0.32 }];
        let _: () = msg_send![edge, setShadowRadius: 10f64];
        let _: () = msg_send![edge, setShadowOffset: CGSize::new(6., 3.)];
        let _: () = msg_send![root, addSublayer: edge];
        if motion {
            for (target, closed) in [(mask, true), (edge, false)] {
                let morph: *mut AnyObject = msg_send![class(c"CABasicAnimation"), animationWithKeyPath: ns_string("path")];
                let _: () = msg_send![morph, setFromValue: fold(w, h, 0., closed) as *mut AnyObject];
                let _: () = msg_send![morph, setToValue: fold(w, h, 1., closed) as *mut AnyObject];
                let _: () = msg_send![morph, setAutoreverses: true];
                let ease: *mut AnyObject = msg_send![class(c"CAMediaTimingFunction"), functionWithName: ns_string("easeInEaseOut")];
                let _: () = msg_send![morph, setTimingFunction: ease];
                forever(morph, 7.5, offset);
                let _: () = msg_send![target, addAnimation: morph, forKey: ns_string("fold")];
            }
        }

        // 质感：顶上一抹亮、底下一点暗、细颗粒、一圈亮边。
        let top = layer(c"CAGradientLayer", all);
        let _: () = msg_send![top, setColors: colors(&[(0xffffff, 0.16), (0xffffff, 0.), (0x000000, 0.), (0x000000, 0.14)])];
        let locations: *mut AnyObject = msg_send![class(c"NSMutableArray"), array];
        for l in [0f64, 0.32, 0.62, 1.] { let num: *mut AnyObject = msg_send![class(c"NSNumber"), numberWithDouble: l]; let _: () = msg_send![locations, addObject: num]; }
        let _: () = msg_send![top, setLocations: locations];
        let _: () = msg_send![root, addSublayer: top];
        let noise: *mut AnyObject = msg_send![class(c"UIView"), alloc];
        let noise: *mut AnyObject = msg_send![noise, initWithFrame: all];
        let pattern = grain();
        if !pattern.is_null() { let _: () = msg_send![noise, setBackgroundColor: pattern]; }
        let _: () = msg_send![noise, setAlpha: 0.9f64];
        let _: () = msg_send![view, addSubview: noise];
        let _: () = msg_send![noise, release];
        let rim = layer(c"CAGradientLayer", all);
        let _: () = msg_send![rim, setColors: colors(&[(0xffffff, 0.55), (0xffffff, 0.06), (0xffffff, 0.22)])];
        let _: () = msg_send![rim, setStartPoint: CGPoint::new(0., 0.)];
        let _: () = msg_send![rim, setEndPoint: CGPoint::new(1., 1.)];
        let ring = layer(c"CAShapeLayer", all);
        let rounded: *mut AnyObject = msg_send![class(c"UIBezierPath"), bezierPathWithRoundedRect: rect(0.6, 0.6, w - 1.2, h - 1.2), cornerRadius: RADIUS - 0.6];
        let ring_path: *const CGPath = msg_send![rounded, CGPath];
        let _: () = msg_send![ring, setPath: ring_path];
        let _: () = msg_send![ring, setFillColor: std::ptr::null::<CGColor>()];
        let _: () = msg_send![ring, setStrokeColor: cg(0x000000, 1.)];
        let _: () = msg_send![ring, setLineWidth: 1.2f64];
        let _: () = msg_send![rim, setMask: ring];
        let rim_view: *mut AnyObject = msg_send![class(c"UIView"), alloc];
        let rim_view: *mut AnyObject = msg_send![rim_view, initWithFrame: all];
        let rim_layer: *mut AnyObject = msg_send![rim_view, layer];
        let _: () = msg_send![rim_layer, addSublayer: rim];
        let _: () = msg_send![view, addSubview: rim_view];
        let _: () = msg_send![rim_view, release];

        // 字和图标。
        let ink = |a: f64| color(0xffffff, a);
        let label = |frame: CGRect, font: *mut AnyObject, alpha: f64| -> *mut AnyObject {
            let l: *mut AnyObject = msg_send![class(c"UILabel"), alloc];
            let l: *mut AnyObject = msg_send![l, initWithFrame: frame];
            let _: () = msg_send![l, setFont: font];
            let _: () = msg_send![l, setTextColor: ink(alpha)];
            let _: () = msg_send![view, addSubview: l];
            let _: () = msg_send![l, release];
            l
        };
        let pad = 18.;
        let bold: *mut AnyObject = msg_send![class(c"UIFont"), systemFontOfSize: 25f64, weight: 0.4f64];
        let title = label(rect(pad, 15., w - pad * 2., 30.), bold, 0.94);
        let _: () = msg_send![title, setText: ns_string(if look.kind == Kind::Soul { "SOUL" } else { "MEMORY" })];
        let _: () = msg_send![title, setAdjustsFontSizeToFitWidth: true];
        let mono: *mut AnyObject = msg_send![class(c"UIFont"), monospacedSystemFontOfSize: 9.5f64, weight: 0.23f64];
        let sub = label(rect(pad, 47., w - pad * 2., 14.), mono, 0.58);
        let attrs: *mut AnyObject = msg_send![class(c"NSMutableDictionary"), dictionary];
        let kern: *mut AnyObject = msg_send![class(c"NSNumber"), numberWithDouble: 1.9f64];
        let _: () = msg_send![attrs, setObject: kern, forKey: ns_string("NSKern")];
        let _: () = msg_send![attrs, setObject: mono, forKey: ns_string("NSFont")];
        let _: () = msg_send![attrs, setObject: ink(0.58), forKey: ns_string("NSColor")];
        let text: *mut AnyObject = msg_send![class(c"NSAttributedString"), alloc];
        let text: *mut AnyObject = msg_send![text, initWithString: ns_string("ACCESS WITH CARE"), attributes: attrs];
        let _: () = msg_send![sub, setAttributedText: text];
        let _: () = msg_send![text, release];
        let date_font: *mut AnyObject = msg_send![class(c"UIFont"), monospacedSystemFontOfSize: 15f64, weight: 0f64];
        let date = label(rect(pad, h - 16. - 20., w * 0.6, 20.), date_font, 0.62);
        let config: *mut AnyObject = msg_send![class(c"UIImageSymbolConfiguration"), configurationWithPointSize: 23f64, weight: 6isize];
        let icon: *mut AnyObject = msg_send![class(c"UIImage"), systemImageNamed: ns_string(if look.kind == Kind::Soul { "heart.fill" } else { "message.fill" }), withConfiguration: config];
        let image: *mut AnyObject = msg_send![class(c"UIImageView"), alloc];
        let image: *mut AnyObject = msg_send![image, initWithImage: icon];
        let _: () = msg_send![image, setTintColor: ink(0.74)];
        let _: () = msg_send![image, setContentMode: 4isize];
        let _: () = msg_send![image, setFrame: rect(w - pad - 30., h - 14. - 30., 30., 30.)];
        let _: () = msg_send![view, addSubview: image];
        let _: () = msg_send![image, release];
        date
    }
}
