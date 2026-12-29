//! 启动后闲下来，把「第一次用才准备」的几样在后台先准备好，不让它们落在点按钮的那一下：
//! - 系统菜单和玻璃钮的 SF Symbols：每个名字第一次取都要到系统的图标目录里找，一篇文档的菜单有几十个，合起来几十毫秒；第二次就是现成的；
//! - 系统字体的中文回退：第一次排中文要打开字体文件，样式面板一次用到好几种字重和设计；
//! - 首页头像的模糊版（`veil::warm`），样式面板上那几张要现画的图（`stylepanel::warm`），外观页的图标小样（`appicon::warm`）；
//! - MarginAI 的几份文件（`assistant::warm`）。
//! 都是低优先级，这些缓存整个进程共用。没轮到就被点了也没关系，照旧当场准备。
//!
//! 首页自己要的那几样等不到闲下来，进程一启动就在后台准备（`early`、`home_symbols`）。
use std::time::Duration;

use gpui::{App, AsyncApp, Priority, Task, WindowHandle};
use objc2::{msg_send, runtime::{AnyClass, AnyObject}};

use crate::app::Workspace;
use super::glass::ns_string;

/// 等第一屏画完、启动的动画走完。
const SETTLE: Duration = Duration::from_millis(800);

pub fn start(window: WindowHandle<Workspace>, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SETTLE).await;
        cx.background_executor().spawn_with_priority(Priority::Low, async { objc2::rc::autoreleasepool(|_| symbols(SYMBOLS)) }).await;
        measure(FONTS, cx).await;
        let _ = window.update(cx, |_, _, cx| { super::veil::warm(cx); super::assistant::warm(cx); super::stylepanel::warm(cx); super::appicon::warm(cx); });
    }).detach();
}

/// 进程一启动就调（`ios::run`）：首页第一次排版的时间一大半是第一次打开系统字体，那之前主线程在等 UIKit，正好在别的核上先打开。
/// 照 GPUI 的做法来（`gpui_apple` 的 `load_family`、`layout_line`），系统按字体文件缓存，用的就是同一份；
/// 打开的几份一直留着，放掉了系统会跟着丢。
pub fn early() {
    side(|| unsafe { MTLCreateSystemDefaultDevice(); });
    side(|| unsafe { home_fonts() });
}
/// UIKit 起来了（`ios::run` 的回调一开头）：首页菜单的图标，第一次取要打开系统的图标目录。
pub fn home_symbols() { side(|| symbols(&["ellipsis", "plus", "sparkle", "sparkles", "chevron.down", "magnifyingglass"])); }

/// 主线程马上要用，不能排到省电的核上慢慢做。
fn side(work: impl FnOnce() + Send + 'static) {
    unsafe extern "C" { fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32; }
    // 0x19：QOS_CLASS_USER_INITIATED。
    std::thread::spawn(move || { unsafe { pthread_set_qos_class_self_np(0x19, 0); } objc2::rc::autoreleasepool(|_| work()) });
}

/// 首页上的字：大小、字重（CoreText 的 −1…1）。
const HOME: &[(f64, f64)] = &[(17., 0.), (26., 0.4), (18., 0.4), (16., 0.23), (16., 0.), (15., 0.), (13., 0.), (14., 0.4)];

type Ref = *const std::ffi::c_void;
#[link(name = "Metal", kind = "framework")]
unsafe extern "C" { fn MTLCreateSystemDefaultDevice() -> Ref; }
#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontAttributeName: Ref;
    fn CTFontDescriptorCreateWithAttributes(attributes: Ref) -> Ref;
    fn CTFontCollectionCreateWithFontDescriptors(descriptors: Ref, options: Ref) -> Ref;
    fn CTFontCollectionCreateMatchingFontDescriptors(collection: Ref) -> Ref;
    fn CTFontCreateWithFontDescriptor(descriptor: Ref, size: f64, matrix: Ref) -> Ref;
    fn CTFontCreateCopyWithAttributes(font: Ref, size: f64, matrix: Ref, attributes: Ref) -> Ref;
    fn CTFontGetGlyphsForCharacters(font: Ref, characters: *const u16, glyphs: *mut u16, count: isize) -> bool;
    fn CTFontCopyTraits(font: Ref) -> Ref;
    fn CTFontCopyGraphicsFont(font: Ref, attributes: Ref) -> Ref;
    fn CTFontCreateWithGraphicsFont(font: Ref, size: f64, matrix: Ref, attributes: Ref) -> Ref;
    fn CTLineCreateWithAttributedString(string: Ref) -> Ref;
    fn CTLineGetGlyphRuns(line: Ref) -> Ref;
    fn CTRunGetAttributes(run: Ref) -> Ref;
}

/// 一族字体里每个字重一份：字体、字重（CoreText 的 −1…1）、斜不斜。
unsafe fn faces(family: &str) -> Vec<(Ref, f64, bool)> {
    unsafe {
        let (Some(array), Some(dictionary)) = (AnyClass::get(c"NSArray"), AnyClass::get(c"NSDictionary")) else { return vec![] };
        let family: *mut AnyObject = msg_send![dictionary, dictionaryWithObject: ns_string(family), forKey: ns_string("NSFontFamilyAttribute")];
        let one: *mut AnyObject = msg_send![array, arrayWithObject: CTFontDescriptorCreateWithAttributes(family.cast()).cast::<AnyObject>()];
        let found = CTFontCollectionCreateMatchingFontDescriptors(CTFontCollectionCreateWithFontDescriptors(one.cast(), std::ptr::null())) as *mut AnyObject;
        if found.is_null() { return vec![]; }
        let count: usize = msg_send![found, count];
        (0..count).map(|i| {
            let descriptor: *mut AnyObject = msg_send![found, objectAtIndex: i];
            let font = opened(CTFontCreateWithFontDescriptor(descriptor.cast(), 16., std::ptr::null()));
            let traits = CTFontCopyTraits(font) as *mut AnyObject;
            let of = |key: &str| -> f64 { let v: *mut AnyObject = msg_send![traits, objectForKey: ns_string(key)]; if v.is_null() { 0. } else { msg_send![v, doubleValue] } };
            (font, of("NSCTFontWeightTrait"), of("NSCTFontSlantTrait") != 0.)
        }).collect()
    }
}
/// 查过一个字形，字体文件才真的打开。
unsafe fn opened(font: Ref) -> Ref { let mut glyph = 0u16; unsafe { CTFontGetGlyphsForCharacters(font, &(b'm' as u16), &mut glyph, 1); } font }

/// 用这几份里最接近 `weight` 的排一行中英文；中文回退到的那份 GPUI 会另外转一次，也先转好。
unsafe fn set_line(faces: &[(Ref, f64, bool)], size: f64, weight: f64) {
    unsafe {
        let (Some(dictionary), Some(string)) = (AnyClass::get(c"NSDictionary"), AnyClass::get(c"NSAttributedString")) else { return };
        let Some((font, ..)) = faces.iter().filter(|f| !f.2).min_by(|a, b| (a.1 - weight).abs().total_cmp(&(b.1 - weight).abs())) else { return };
        let key = kCTFontAttributeName.cast::<AnyObject>();
        let look: *mut AnyObject = msg_send![dictionary, dictionaryWithObject: CTFontCreateCopyWithAttributes(*font, size, std::ptr::null(), std::ptr::null()).cast::<AnyObject>(), forKey: key];
        let line: *mut AnyObject = msg_send![string, alloc];
        let line: *mut AnyObject = msg_send![line, initWithString: ns_string("主页，文件夹 Aa1"), attributes: look];
        let runs = CTLineGetGlyphRuns(CTLineCreateWithAttributedString(line.cast())) as *mut AnyObject;
        let count: usize = msg_send![runs, count];
        for i in 0..count {
            let run: *mut AnyObject = msg_send![runs, objectAtIndex: i];
            let used: *mut AnyObject = msg_send![CTRunGetAttributes(run.cast()).cast::<AnyObject>(), objectForKey: key];
            if !used.is_null() { opened(CTFontCreateWithGraphicsFont(CTFontCopyGraphicsFont(used.cast(), std::ptr::null()), 16., std::ptr::null(), std::ptr::null())); }
        }
    }
}

unsafe fn home_fonts() {
    unsafe {
        let system = faces(".AppleSystemUIFont");
        for &(size, weight) in HOME { set_line(&system, size, weight); }
        // 卡片预览里的文档字体（`style::font`）。
        for family in [".AppleSystemUIFontSerif", crate::themes::SYSTEM_MONO] { set_line(&faces(family), 15., 0.); }
    }
}

/// 菜单、玻璃钮、键盘条和样式面板上的图标。漏了哪个，只是它第一次露面慢一点。
const SYMBOLS: &[&str] = &[
    "ellipsis", "plus", "xmark", "clock", "sparkle", "sparkles", "square.and.pencil", "chevron.left", "chevron.down", "chevron.up.chevron.down", "checkmark", "magnifyingglass",
    "trash", "folder", "folder.badge.plus", "star", "star.fill", "star.slash", "pin", "pin.slash", "pencil", "tag", "number", "lock.fill", "link", "globe", "eye", "info.circle", "printer",
    "doc", "doc.text", "doc.richtext", "doc.on.doc", "doc.on.clipboard", "doc.badge.plus", "doc.badge.ellipsis", "doc.text.image", "square.and.arrow.up", "square.and.arrow.down", "plus.square.on.square",
    "square.grid.2x2", "rectangle.grid.1x2", "list.bullet", "list.number", "checklist", "line.3.horizontal", "slider.horizontal.3", "arrow.up.arrow.down", "arrow.clockwise", "arrow.counterclockwise",
    "arrow.up", "arrow.uturn.backward", "arrow.uturn.forward", "arrow.left.and.right", "arrow.triangle.2.circlepath", "arrow.up.left.and.arrow.down.right", "arrow.down.right.and.arrow.up.left", "arrowshape.turn.up.right.fill",
    "text.alignleft", "text.aligncenter", "text.alignright", "text.quote", "text.bubble", "text.magnifyingglass", "textformat.size", "bold", "italic", "underline", "strikethrough", "increase.indent", "decrease.indent",
    "character.cursor.ibeam", "chevron.left.forwardslash.chevron.right", "quote.bubble", "tablecells", "eraser", "scissors", "repeat", "circle", "minus.circle", "ellipsis.circle", "checkmark.circle", "checkmark.square", "xmark.circle.fill",
    "photo", "photo.on.rectangle", "camera", "paintbrush", "paintpalette", "wand.and.sparkles", "sparkle.magnifyingglass", "rectangle", "rectangle.portrait", "rectangle.portrait.on.rectangle.portrait", "square", "square.fill",
    "person", "person.crop.circle", "person.crop.square", "theatermasks", "cpu", "waveform", "play.fill", "stop.fill", "at", "icloud", "iphone", "heart.fill", "message.fill",
];

/// `UIImage` 可以在任何线程取。
fn symbols(names: &[&str]) {
    let Some(class) = AnyClass::get(c"UIImage") else { return };
    for name in names { unsafe { let _: *mut AnyObject = msg_send![class, systemImageNamed: ns_string(name)]; } }
}

/// 原生面板、菜单和标题栏上的字：大小、字重、设计。回退字体按字重和大小分开备着，要和用的地方一样才算数。
const FONTS: &[(f64, f64, &str)] = &[
    (17., 0., ""), (16., 0., ""), (15., 0., ""), (14., 0., ""), (13., 0., ""), (12., 0., ""), (11., 0., ""),
    (17., 0.23, ""), (16., 0.23, ""), (15., 0.23, ""), (14., 0.23, ""), (13., 0.23, ""), (11., 0.23, ""),
    (17., 0.29, ""), (17., 0.3, ""), (16., 0.3, ""), (13., 0.3, ""), (34., 0.3, ""), (22., 0.3, ""), (16., 0.31, ""), (17., 0.33, ""), (25., 0.4, ""),
    (9., 0.42, ""), (9., 0.42, "serif"), (9., 0.42, "rounded"), (9., 0.42, "mono"),
];

/// 在后台把给的几种字各量一行中英文混排：量一次，字体文件和回退表就都打开了。
pub fn measure(fonts: &[(f64, f64, &'static str)], cx: &AsyncApp) -> Task<()> {
    let fonts = fonts.to_vec();
    cx.background_executor().spawn_with_priority(Priority::Low, async move { objc2::rc::autoreleasepool(|_| {
        let (Some(attributes), Some(string)) = (AnyClass::get(c"NSDictionary"), AnyClass::get(c"NSAttributedString")) else { return };
        for (size, weight, design) in fonts { unsafe {
            let look: *mut AnyObject = msg_send![attributes, dictionaryWithObject: super::panel::font(size, weight, design), forKey: ns_string("NSFont")];
            let line: *mut AnyObject = msg_send![string, alloc];
            let line: *mut AnyObject = msg_send![line, initWithString: ns_string("文本颜色，设置 Aa1"), attributes: look];
            let _: objc2_core_foundation::CGSize = msg_send![line, size];
            let _: () = msg_send![line, release];
        } }
    }) })
}
