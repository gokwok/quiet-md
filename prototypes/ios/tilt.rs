//! 空间头像的「立起来」的样子（照 Craft，IMG_9147 / 9148）：圆角方块微微转一个角度，一圈浅色的边、一道柔和的影子。GPUI 的图片转不了角度，所以画成一张图（PNG，放在临时目录），首页的两份头像（GPUI 那份和浮层里系统那份）
//! 共用同一张，设置页按同样的画法直接画到内存里。按 图片 / 颜色 / 大小 / 角度 / 深浅色 缓存，换了就是另一个文件。
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::Hsla;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};

/// 画出来的图比头像大多少（每边，按头像边长的比例）：留给转过的角和影子。
pub const PAD: f32 = 0.28;
/// 首页和设置页平时的角度（度，负的是逆时针）。
pub const ANGLE: f32 = -7.;

#[repr(C)]
struct CGContext { _private: [u8; 0] }
unsafe impl objc2::encode::RefEncode for CGContext { const ENCODING_REF: objc2::Encoding = objc2::Encoding::Pointer(&objc2::Encoding::Struct("CGContext", &[])); }
#[repr(C)]
struct CGColor { _private: [u8; 0] }
unsafe impl objc2::encode::RefEncode for CGColor { const ENCODING_REF: objc2::Encoding = objc2::Encoding::Pointer(&objc2::Encoding::Struct("CGColor", &[])); }
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGContextTranslateCTM(c: *mut CGContext, tx: f64, ty: f64);
    fn CGContextRotateCTM(c: *mut CGContext, angle: f64);
    fn CGContextSaveGState(c: *mut CGContext);
    fn CGContextRestoreGState(c: *mut CGContext);
    fn CGContextSetShadowWithColor(c: *mut CGContext, offset: CGSize, blur: f64, color: *const CGColor);
}

fn key(icon: Option<&Path>, color: Hsla, size: f32, angle: f32, dark: bool) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    icon.hash(&mut h);
    [color.h, color.s, color.l, color.a, size, angle].map(f32::to_bits).hash(&mut h);
    dark.hash(&mut h);
    h.finish()
}

fn dir() -> PathBuf { std::env::temp_dir().join("quiet-md-tilt") }

/// 头像 `size`（点）转 `angle` 度的样子，图的边长是 `size * (1 + 2 * PAD)`。画不出来时为空。
pub fn image(icon: Option<&Path>, color: Hsla, size: f32, angle: f32) -> Option<PathBuf> {
    thread_local! { static PATHS: RefCell<HashMap<u64, PathBuf>> = RefCell::new(HashMap::new()); }
    let dark = crate::theme::dark();
    let id = key(icon, color, size, angle, dark);
    if let Some(path) = PATHS.with(|paths| paths.borrow().get(&id).cloned()) { return Some(path); }
    // 磁盘上沿用旧文件名。
    let mut h = std::hash::DefaultHasher::new();
    icon.map(|p| p.to_string_lossy().into_owned()).hash(&mut h);
    format!("{color:?}").hash(&mut h);
    (size.to_bits(), angle.to_bits(), dark).hash(&mut h);
    let path = dir().join(format!("{:016x}.png", h.finish()));
    if !path.is_file() {
        let _ = std::fs::create_dir_all(dir());
        let data = unsafe { draw(icon, color, f64::from(size), f64::from(angle), dark, true) };
        if data.is_null() { return None; }
        let written: bool = unsafe { msg_send![data, writeToFile: super::glass::ns_string(&path.to_string_lossy()), atomically: true] };
        if !written { return None; }
    }
    PATHS.with(|paths| paths.borrow_mut().insert(id, path.clone()));
    Some(path)
}

// 同一套画法：首页两处共用 PNG，设置页转动时直接取 UIImage。
unsafe fn draw(icon: Option<&Path>, color: Hsla, size: f64, angle: f64, dark: bool, png: bool) -> *mut AnyObject {
    unsafe {
        let full = size * (1. + 2. * f64::from(PAD));
        // 连续转动用同一张原图，避免每半度重新解码一次。
        thread_local! { static SOURCE: RefCell<Option<(PathBuf, Retained<AnyObject>)>> = const { RefCell::new(None) }; }
        let picture = icon.and_then(|path| SOURCE.with(|source| {
            let mut source = source.borrow_mut();
            if let Some((p, image)) = source.as_ref() && p == path { return Some(image.clone()); }
            let image: Option<Retained<AnyObject>> = msg_send![AnyClass::get(c"UIImage").unwrap(), imageWithContentsOfFile: super::glass::ns_string(&path.to_string_lossy())];
            let image = image?;
            *source = Some((path.to_owned(), image.clone()));
            Some(image)
        }));
        let fill = super::glass::ui_color(color);
        let format: *mut AnyObject = msg_send![AnyClass::get(c"UIGraphicsImageRendererFormat").unwrap(), preferredFormat];
        let _: () = msg_send![format, setOpaque: false];
        let renderer: *mut AnyObject = msg_send![AnyClass::get(c"UIGraphicsImageRenderer").unwrap(), alloc];
        let renderer: *mut AnyObject = msg_send![renderer, initWithSize: CGSize::new(full, full), format: format];
        let radius = (size * 0.24).round();
        let pic = picture.as_ref().map_or(0, |p| Retained::as_ptr(p) as usize);
        let actions = block2::RcBlock::new(move |ctx: *mut AnyObject| {
            let c: *mut CGContext = msg_send![ctx, CGContext];
            let ui = AnyClass::get(c"UIColor").unwrap();
            CGContextTranslateCTM(c, full / 2., full / 2.);
            CGContextRotateCTM(c, angle.to_radians());
            let rect = CGRect::new(CGPoint::new(-size / 2., -size / 2.), CGSize::new(size, size));
            let path: *mut AnyObject = msg_send![AnyClass::get(c"UIBezierPath").unwrap(), bezierPathWithRoundedRect: rect, cornerRadius: radius];
            // 影子：往下偏一点，柔一点。
            CGContextSaveGState(c);
            let shade: *mut AnyObject = msg_send![ui, colorWithWhite: 0f64, alpha: if dark { 0.5f64 } else { 0.22f64 }];
            let shade: *const CGColor = msg_send![shade, CGColor];
            CGContextSetShadowWithColor(c, CGSize::new(0., size * 0.07), size * 0.16, shade);
            let _: () = msg_send![fill, setFill];
            let _: () = msg_send![path, fill];
            CGContextRestoreGState(c);
            // 图：铺满方块（同 `ObjectFit::Cover`）。
            CGContextSaveGState(c);
            let _: () = msg_send![path, addClip];
            if pic != 0 {
                let picture = pic as *mut AnyObject;
                let white: *mut AnyObject = msg_send![ui, whiteColor];
                let _: () = msg_send![white, setFill];
                let _: () = msg_send![path, fill];
                let s: CGSize = msg_send![picture, size];
                let k = (size / s.width.max(1.)).max(size / s.height.max(1.));
                let (w, h) = (s.width * k, s.height * k);
                let _: () = msg_send![picture, drawInRect: CGRect::new(CGPoint::new(-w / 2., -h / 2.), CGSize::new(w, h))];
            }
            CGContextRestoreGState(c);
            // 一圈浅色的边。
            let rim: *mut AnyObject = msg_send![ui, colorWithWhite: 1f64, alpha: if dark { 0.18f64 } else { 0.85f64 }];
            let _: () = msg_send![rim, setStroke];
            let edge: *mut AnyObject = msg_send![AnyClass::get(c"UIBezierPath").unwrap(), bezierPathWithRoundedRect: CGRect::new(CGPoint::new(-size / 2. + 0.75, -size / 2. + 0.75), CGSize::new(size - 1.5, size - 1.5)), cornerRadius: radius - 0.75];
            let _: () = msg_send![edge, setLineWidth: (size / 30.).clamp(1., 2.5)];
            let _: () = msg_send![edge, stroke];
        });
        let result: *mut AnyObject = if png { msg_send![renderer, PNGDataWithActions: &*actions] } else { msg_send![renderer, imageWithActions: &*actions] };
        let _: () = msg_send![renderer, release];
        result
    }
}

/// GPUI 里的立起来的头像：占 `size` 见方的位置（和平直的头像一样），图往四周多出 `PAD`。
pub fn element(icon: Option<&Path>, id: &str, size: f32, angle: f32) -> gpui::AnyElement {
    use gpui::{div, img, px, IntoElement, ParentElement, Styled};
    let color = crate::space::color(id);
    match image(icon, color, size, angle) {
        Some(p) => {
            let pad = size * PAD;
            div().size(px(size)).flex_none().relative()
                .child(img(p).absolute().left(px(-pad)).top(px(-pad)).size(px(size + 2. * pad)))
                .into_any_element()
        }
        None => crate::space::icon_el(icon, id, size),
    }
}

#[repr(C)] struct CGImage { _private: [u8; 0] }
unsafe impl objc2::RefEncode for CGImage { const ENCODING_REF: objc2::Encoding = objc2::Encoding::Pointer(&objc2::Encoding::Struct("CGImage", &[])); }
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGImageGetWidth(image: *mut CGImage) -> usize;
    fn CGImageGetHeight(image: *mut CGImage) -> usize;
    fn CGColorSpaceCreateDeviceRGB() -> *mut std::ffi::c_void;
    fn CGColorSpaceRelease(space: *mut std::ffi::c_void);
    fn CGBitmapContextCreate(data: *mut std::ffi::c_void, w: usize, h: usize, component: usize, stride: usize, space: *mut std::ffi::c_void, info: u32) -> *mut CGContext;
    fn CGContextDrawImage(ctx: *mut CGContext, rect: CGRect, image: *mut CGImage);
    fn CGContextRelease(ctx: *mut CGContext);
}

// 直接交给 GPUI 解好码的帧，避免转到新角度时等文件异步载入而空一帧。
unsafe fn pixels(picture: *mut AnyObject) -> Option<Arc<gpui::RenderImage>> {
    unsafe {
        if picture.is_null() { return None; }
        let cg: *mut CGImage = msg_send![picture, CGImage];
        if cg.is_null() { return None; }
        let (w, h) = (CGImageGetWidth(cg), CGImageGetHeight(cg));
        let mut buf = image::RgbaImage::new(w.try_into().ok()?, h.try_into().ok()?);
        let space = CGColorSpaceCreateDeviceRGB();
        if space.is_null() { return None; }
        // 32Little | PremultipliedFirst：内存里是 BGRA，GPUI 要去掉预乘。
        let ctx = CGBitmapContextCreate(buf.as_mut_ptr().cast(), w, h, 8, w * 4, space, (2 << 12) | 2);
        CGColorSpaceRelease(space);
        if ctx.is_null() { return None; }
        CGContextDrawImage(ctx, CGRect::new(CGPoint::new(0., 0.), CGSize::new(w as f64, h as f64)), cg);
        CGContextRelease(ctx);
        for px in buf.pixels_mut() {
            let a = u16::from(px[3]);
            if a != 0 && a != 255 {
                for c in &mut px.0[..3] { *c = ((u16::from(*c) * 255 + a / 2) / a).min(255) as u8; }
            }
        }
        Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(buf)])))
    }
}

/// 设置页已按半度取整。只画当前角度，一次转动用到的帧留给下一次。
pub fn turning(icon: Option<&Path>, id: &str, size: f32, angle: f32) -> gpui::AnyElement {
    use gpui::{div, img, px, IntoElement, ParentElement, Styled};
    thread_local! { static FRAMES: RefCell<HashMap<u64, Arc<gpui::RenderImage>>> = RefCell::new(HashMap::new()); }
    let (color, dark) = (crate::space::color(id), crate::theme::dark());
    let key = key(icon, color, size, angle, dark);
    let picture = FRAMES.with(|frames| {
        if let Some(frame) = frames.borrow().get(&key) { return Some(frame.clone()); }
        let frame = unsafe { pixels(draw(icon, color, f64::from(size), f64::from(angle), dark, false)) }?;
        let mut frames = frames.borrow_mut();
        if frames.len() >= 32 { frames.clear(); }
        frames.insert(key, frame.clone());
        Some(frame)
    });
    let Some(picture) = picture else { return element(icon, id, size, angle); };
    let pad = size * PAD;
    div().size(px(size)).flex_none().relative()
        .child(img(picture).absolute().left(px(-pad)).top(px(-pad)).size(px(size + 2. * pad)))
        .into_any_element()
}
