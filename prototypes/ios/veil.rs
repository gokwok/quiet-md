//! 首页和文档共用的顶部 Liquid Glass：内容从下面滚过，系统负责折射、反光和深浅色适配。
//!
//! GPUI 没有模糊，所以是原生浮层最底下的一块系统材质；浮层盖在 GPUI 上面，顶栏中间的小字标题会被它糊掉，
//! 所以标题也跟着搬到这块材质上，用系统的标签写。每帧有占位才显示（`slot`、`title`），没有就收起。
use std::cell::{Cell, RefCell};

use gpui::*;
use objc2::{msg_send, Encoding, RefEncode};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

struct Caption { frame: Bounds<Pixels>, title: String, folder: String, icon: Option<String>, ink: Hsla, sub: Hsla, centered: bool }
struct Veil { view: *mut AnyObject, glass: *mut AnyObject, frost: *mut AnyObject, smoke: *mut AnyObject, milk: *mut AnyObject, haze: *mut AnyObject, rim: *mut AnyObject, title: *mut AnyObject, sub: *mut AnyObject, frame: Bounds<Pixels>, dark: Option<bool>, home: bool, wash: Option<Hsla>, text: Option<Caption>, shown: bool }
thread_local! { static VEIL: RefCell<Option<Veil>> = const { RefCell::new(None) }; }
/// 首页左上角的空间头像（系统视图：外框、图片、上次的样子）。
/// `blur`：同一个头像（立起来的那张图）的高斯模糊版，过渡完露面时先是它、再化成清楚的（`reveal`）。
struct Avatar { view: *mut AnyObject, img: *mut AnyObject, parent: *mut AnyObject, frame: Option<Bounds<Pixels>>, key: Option<std::path::PathBuf>, blurred: bool, blur: *mut AnyObject, shown: bool }
thread_local! { static AVATAR: RefCell<Option<Avatar>> = const { RefCell::new(None) }; }
// 系统头像已经连着显示了几帧（藏起时归零）。
thread_local! { static AVATAR_FRAMES: Cell<u32> = const { Cell::new(0) }; }
/// 系统头像已经稳稳在屏幕上了，GPUI 那份可以不画。刚露面的头几帧两份都画：真机上 GPUI 的一帧和原生视图的改动
/// 不一定同一下上屏，交接的那一帧两边都没有，头像就闪一下（换页滑完、玻璃回来的时候）。
pub fn avatar_settled() -> bool { on() && AVATAR_FRAMES.with(|f| f.get()) >= 3 }
// 这一帧有人要：带子、标题、首页的空间头像。
thread_local! { static SEEN: Cell<(bool, bool, bool)> = const { Cell::new((false, false, false)) }; }
// 这一帧允许显示带子。首页在绘制时读滚动位置，文档由正文的位置决定。
thread_local! { static ON: Cell<bool> = const { Cell::new(false) }; }

pub fn on() -> bool { ON.with(|o| o.get()) }
/// 正显示着的那条带子（连同上面的小字标题）：换页拍快照时把它也拍进去（`shot::capture_page`），
/// 不然它在原处一收，快照顶上就露出没有玻璃的正文。
pub fn band() -> Option<*mut AnyObject> { VEIL.with(|v| v.borrow().as_ref().filter(|v| v.shown).map(|v| v.view)) }

/// 从卡片放大打开文档，放大开始了（`shot::open_zoom`）：带子和放大一起淡掉，和缩回卡片时淡回来对称。
/// 换页那一帧就收掉的话，滚到它底下的那张卡片会先整个露出来、再开始放大（录屏 2026-12-29 22-04-57）。
pub fn release() {
    if on() { return; }
    VEIL.with(|v| if let Some(veil) = v.borrow_mut().as_mut() && veil.shown { veil.shown = false; unsafe { fade(veil.view, 0.) } });
}

/// 每帧开头调用。`on`：这一帧要这条带子。带子或标题这一帧没人要，就各自收起。
pub fn begin(on: bool, window: &Window) {
    ON.with(|o| o.set(on));
    SEEN.with(|s| s.set((false, false, false)));
    if !on && !super::shot::opening() { VEIL.with(|v| if let Some(veil) = v.borrow_mut().as_mut() && veil.shown { unsafe {
        let layer: *mut AnyObject = msg_send![veil.view, layer];
        let _: () = msg_send![layer, removeAllAnimations];
        let _: () = msg_send![veil.view, setAlpha: 0f64];
        veil.shown = false;
    } }); }
    window.on_next_frame(|_, _| {
        let (band, title, avatar) = SEEN.with(|s| s.get());
        // 换页：页面还没动时头像原样停着，一动就化开（和返回键的交接同时），别的时候立刻藏起。
        if !avatar && !super::shot::held() { AVATAR_FRAMES.with(|f| f.set(0)); AVATAR.with(|a| if let Some(a) = a.borrow_mut().as_mut() && a.shown {
            a.shown = false;
            unsafe { if super::shot::sliding() { conceal(a) } else { let _: () = msg_send![a.view, setHidden: true]; } }
        }); }
        VEIL.with(|v| if let Some(veil) = v.borrow_mut().as_mut() { unsafe {
            if !band && veil.shown { veil.shown = false; fade(veil.view, 0.); }
            if !title && veil.text.as_ref().is_some_and(|t| !t.title.is_empty()) { veil.text = None; fade(veil.title, 0.); fade(veil.sub, 0.); }
        } });
    });
}

unsafe fn fade(view: *mut AnyObject, to: f64) {
    unsafe {
        let addr = view as usize;
        let body = block2::RcBlock::new(move || { let _: () = msg_send![addr as *mut AnyObject, setAlpha: to]; });
        let _: () = msg_send![AnyClass::get(c"UIView").unwrap(), animateWithDuration: 0.18f64, animations: &*body];
    }
}

/// 带子的占位：铺在这个元素的位置上。`dark`：上面的字是白的（背景深）。
pub fn slot(dark: bool) -> impl IntoElement {
    canvas(move |bounds, window, _| place(bounds, dark, false, window), |_, _, _, _| {}).absolute().inset_0()
}

/// 标题的占位（顶栏中间那一格）：两行小字写在带子上。`icon`：文件夹那一行前面的图标（照 Craft）。
pub fn title(title: SharedString, folder: Option<SharedString>, icon: Option<&'static str>, ink: Hsla, sub: Hsla) -> impl IntoElement {
    canvas(move |bounds, _, _| write(bounds, &title, folder.as_deref().unwrap_or(""), icon, ink, sub, false), |_, _, _, _| {}).w_full().h(px(34.))
}

/// 首页的滚动标题。绘制时读取偏移，惯性滚动和玻璃的位置在同一帧更新。
/// `avatar`：左上角空间头像的位置和样子（图片，没有图片时的底色）。有带子的时候（`on`）头像一直是浮层里的一个系统视图，
/// 滚没滚都是它，GPUI 那边不画（`hub.rs`）：带子浮起来会把 GPUI 画的糊掉，而在两者之间来回换会闪。照 Craft：滚动后头像仍留在顶栏。
pub fn home_header(scroll: &ScrollHandle, title: SharedString, avatar: Option<(Bounds<Pixels>, Option<std::path::PathBuf>, Hsla)>) -> impl IntoElement {
    let (scroll, under) = (scroll.clone(), scroll.clone());
    canvas(move |bounds, window, _| {
        if !on() { return; }
        let offset = -scroll.offset().y;
        if let Some((frame, image, color)) = &avatar { write_avatar(*frame, image.as_deref(), *color, window); }
        // 大标题在行内居中：以字号框的下沿完全进入玻璃为界，不等行高和整行底部的留白也滚进去。
        let title_end = px(super::hub::TOP_GAP + (super::LARGE_TITLE_H + super::LARGE_TITLE_SIZE) / 2.);
        VEIL.with(|v| if let Some(veil) = v.borrow_mut().as_mut() { unsafe {
            if offset <= px(1.) && veil.shown { veil.shown = false; fade(veil.view, 0.); }
            if offset < title_end && veil.text.as_ref().is_some_and(|t| !t.title.is_empty()) { veil.text = None; fade(veil.title, 0.); fade(veil.sub, 0.); }
        } });
        if offset <= px(1.) { return; }
        place(bounds, crate::theme::dark(), true, window);
        if offset >= title_end {
            let frame = Bounds::new(point(bounds.left() + px(72.), bounds.top() + super::insets().top + px(9.)), size(bounds.size.width - px(144.), px(34.)));
            write(frame, &title, "", None, crate::theme::Theme::text(), crate::theme::Theme::text_caption(), true);
        }
    }, move |bounds, _, window, _| plain(bounds, under.offset().y, window)).absolute().top_0().left_0().right_0().h(px(super::chrome_top()))
}

/// 设置的子页（照 Craft，IMG_9177）：内容滚到顶栏下面时，顶栏是和首页同一种磨砂（下面的字微微透出来），
/// 页名写在带子上；没滚时什么都不盖，页名由 GPUI 画在原处。
pub fn page_header(scroll: &ScrollHandle, title: SharedString) -> impl IntoElement {
    let (scroll, under) = (scroll.clone(), scroll.clone());
    canvas(move |bounds, window, _| {
        if !on() { return; }
        let offset = -scroll.offset().y;
        if offset <= px(1.) {
            VEIL.with(|v| if let Some(veil) = v.borrow_mut().as_mut() { unsafe {
                if veil.shown { veil.shown = false; fade(veil.view, 0.); }
                if veil.text.as_ref().is_some_and(|t| !t.title.is_empty()) { veil.text = None; fade(veil.title, 0.); fade(veil.sub, 0.); }
            } });
            return;
        }
        place(bounds, crate::theme::dark(), true, window);
        let frame = Bounds::new(point(bounds.left() + px(72.), bounds.top() + super::insets().top + px(9.)), size(bounds.size.width - px(144.), px(34.)));
        write(frame, &title, "", None, crate::theme::Theme::text(), crate::theme::Theme::text_caption(), true);
    }, move |bounds, _, window, _| plain(bounds, under.offset().y, window)).absolute().top_0().left_0().right_0().h(px(super::chrome_top()))
}

/// 换页时这一页自己画一条平的底：带子钉在屏幕上、等动起来才化开，先由它盖住滚到顶栏下面的内容，跟着页面一起滑；滑完淡掉，换回带子。
fn plain(bounds: Bounds<Pixels>, offset: Pixels, window: &mut Window) {
    let k = super::shot::settling();
    if -offset <= px(1.) || k <= 0. { return; }
    // 和带子一样的颜色和厚薄：深色几乎全黑（`smoke`），浅色八成的白（`milk`），换回带子时看不出变色。
    window.paint_quad(fill(bounds, if crate::theme::dark() { black().opacity(0.96 * k) } else { white().opacity(0.8 * k) }));
    window.request_animation_frame();
}

/// 这一点被带子盖着。系统的长按菜单（`menu`）和按下的缩小（`press`）不看 GPUI 的点击区，自己来问。
pub fn covers(at: Point<Pixels>) -> bool { VEIL.with(|v| v.borrow().as_ref().is_some_and(|v| v.shown && v.frame.contains(&at))) }

fn place(frame: Bounds<Pixels>, dark: bool, home: bool, window: &mut Window) {
    // 带子盖住的卡片、行和正文点不到：系统那层玻璃不接触摸，在这里挡；从顶栏上拖着滚照旧。顶栏自己的按钮画在它后面，不受影响。
    window.insert_hitbox(frame, HitboxBehavior::BlockMouseExceptScroll);
    let smoked = dark && home;
    let Ok(handle) = HasWindowHandle::window_handle(window) else { return; };
    let RawWindowHandle::UiKit(handle) = handle.as_raw() else { return; };
    let parent = super::shot::overlay(handle.ui_view.as_ptr() as *mut AnyObject);
    SEEN.with(|s| { let (_, t, a) = s.get(); s.set((true, t, a)) });
    VEIL.with(|v| unsafe {
        let mut slot = v.borrow_mut();
        if slot.is_none() {
            let (Some(effect_view), Some(glass), Some(blur), Some(label)) = (AnyClass::get(c"UIVisualEffectView"), AnyClass::get(c"UIGlassEffect"), AnyClass::get(c"UIBlurEffect"), AnyClass::get(c"UILabel")) else { return; };
            // 薄磨砂先柔化正文，再由 Clear 玻璃折射：底色透得出来，但经过的大字不会像透镜一样重影。
            let effect: *mut AnyObject = msg_send![glass, effectWithStyle: 1isize];
            let _: () = msg_send![effect, setInteractive: false];
            let material: *mut AnyObject = msg_send![effect_view, alloc];
            let material: *mut AnyObject = msg_send![material, initWithEffect: effect];
            let view: *mut AnyObject = msg_send![AnyClass::get(c"UIView").unwrap(), new];
            let _: () = msg_send![view, setClipsToBounds: true];
            // 6 = UIBlurEffectStyleSystemUltraThinMaterial，跟随应用的深浅色。
            let diffuse: *mut AnyObject = msg_send![blur, effectWithStyle: 6isize];
            let frost: *mut AnyObject = msg_send![effect_view, alloc];
            let frost: *mut AnyObject = msg_send![frost, initWithEffect: diffuse];
            let _: () = msg_send![view, addSubview: frost];
            let _: () = msg_send![view, addSubview: material];
            let _: () = msg_send![view, setUserInteractionEnabled: false];
            if let (Some(corners), Some(radius)) = (AnyClass::get(c"UICornerConfiguration"), AnyClass::get(c"UICornerRadius")) {
                let edge: *mut AnyObject = msg_send![radius, fixedRadius: 28f64];
                let config: *mut AnyObject = msg_send![corners, configurationWithUniformRadius: edge];
                let _: () = msg_send![material, setCornerConfiguration: config];
            }
            let _: () = msg_send![view, setAlpha: 0f64];
            // 垫在浮层最底下：玻璃按钮在它上面。
            let _: () = msg_send![parent, insertSubview: view, atIndex: 0isize];
            let content = view;
            // 首页深色参考 IMG_9084：空白处约 3–7/255，原生双层材质约 61/255。
            // 只给材质加黑色渐变，标题和按钮仍在它上面；压掉系统材质抬起的灰底。
            let smoke: *mut AnyObject = msg_send![AnyClass::get(c"CAGradientLayer").unwrap(), layer];
            let shades: *mut AnyObject = msg_send![AnyClass::get(c"NSMutableArray").unwrap(), array];
            for alpha in [0.98, 0.94, 0.88] {
                let color: *const CGColor = msg_send![super::glass::ui_color(black().opacity(alpha)), CGColor];
                let _: () = msg_send![shades, addObject: color as *mut AnyObject];
            }
            let _: () = msg_send![smoke, setColors: shades];
            let host: *mut AnyObject = msg_send![view, layer];
            let _: () = msg_send![host, addSublayer: smoke];
            // 首页浅色照 Craft（IMG_9146）：下面的字只剩约 13% 的深浅、微微发糊，还认得出。系统材质糊得太开（字整个没了），
            // 所以这时不用玻璃和材质：一层只糊一点点的磨砂（`haze`，系统模糊停在动画的一小段上），上面一层八成的白。
            let milk: *mut AnyObject = msg_send![AnyClass::get(c"CALayer").unwrap(), layer];
            let wash: *const CGColor = msg_send![super::glass::ui_color(crate::theme::rgbaf(255, 255, 255, 0.8)), CGColor];
            let _: () = msg_send![milk, setBackgroundColor: wash];
            let _: () = msg_send![milk, setHidden: true];
            let _: () = msg_send![host, addSublayer: milk];
            let haze: *mut AnyObject = msg_send![effect_view, alloc];
            let haze: *mut AnyObject = msg_send![haze, initWithEffect: std::ptr::null_mut::<AnyObject>()];
            let _: () = msg_send![haze, setHidden: true];
            let _: () = msg_send![view, insertSubview: haze, atIndex: 0isize];
            let soft: *mut AnyObject = msg_send![blur, effectWithStyle: 1isize];
            let (haze_addr, soft_addr) = (haze as usize, soft as usize);
            let body = block2::RcBlock::new(move || { let _: () = msg_send![haze_addr as *mut AnyObject, setEffect: soft_addr as *mut AnyObject]; });
            let animator: *mut AnyObject = msg_send![AnyClass::get(c"UIViewPropertyAnimator").unwrap(), alloc];
            // 3 = UIViewAnimationCurveLinear。动画一直停着、一直留着（停着的动画不能放掉）。
            let animator: *mut AnyObject = msg_send![animator, initWithDuration: 1f64, curve: 3isize, animations: &*body];
            let _: () = msg_send![animator, setPausesOnCompletion: true];
            let _: () = msg_send![animator, pauseAnimation];
            let _: () = msg_send![animator, setFractionComplete: 0.08f64];
            // 底边的窄高光随横向位置变化，强调玻璃厚度，不给整块面板描边。
            let rim: *mut AnyObject = msg_send![AnyClass::get(c"CAGradientLayer").unwrap(), layer];
            let colors: *mut AnyObject = msg_send![AnyClass::get(c"NSMutableArray").unwrap(), array];
            for alpha in [0.02, 0.18, 0.04, 0.12, 0.02] {
                let color: *const CGColor = msg_send![super::glass::ui_color(white().opacity(alpha)), CGColor];
                let _: () = msg_send![colors, addObject: color as *mut AnyObject];
            }
            let _: () = msg_send![rim, setColors: colors];
            let _: () = msg_send![rim, setStartPoint: CGPoint::new(0., 0.)];
            let _: () = msg_send![rim, setEndPoint: CGPoint::new(1., 1.)];
            let host: *mut AnyObject = msg_send![view, layer];
            let _: () = msg_send![host, addSublayer: rim];
            let make = |size: f64, weight: f64| {
                let l: *mut AnyObject = msg_send![label, new];
                let font: *mut AnyObject = msg_send![AnyClass::get(c"UIFont").unwrap(), systemFontOfSize: size, weight: weight];
                let _: () = msg_send![l, setFont: font];
                let _: () = msg_send![l, setAlpha: 0f64];
                let _: () = msg_send![content, addSubview: l];
                l
            };
            *slot = Some(Veil { view, glass: material, frost, smoke, milk, haze, rim, title: make(15., 0.3), sub: make(11., 0.), frame: Bounds::default(), dark: None, home: false, wash: None, text: None, shown: false });
        }
        let veil = slot.as_mut().unwrap();
        if veil.frame != frame || veil.dark != Some(dark) || veil.home != home {
            veil.frame = frame;
            let rect = CGRect::new(CGPoint::new(f64::from(frame.origin.x), f64::from(frame.origin.y)), CGSize::new(f64::from(frame.size.width), f64::from(frame.size.height)));
            let _: () = msg_send![veil.view, setFrame: rect];
            // 裁掉屏幕外的顶边和两侧折射，只保留底边；文字保持在原本的坐标里。
            let glass = CGRect::new(CGPoint::new(-40., -80.), CGSize::new(rect.size.width + 80., rect.size.height + 80.));
            let _: () = msg_send![veil.frost, setFrame: glass];
            // 首页深色不露出系统玻璃最亮的底边，只留下面那条很淡的高光。
            let glass = CGRect::new(glass.origin, CGSize::new(glass.size.width, glass.size.height + if smoked { 3. } else { 0. }));
            let _: () = msg_send![veil.glass, setFrame: glass];
            let _: () = msg_send![veil.smoke, setFrame: CGRect::new(CGPoint::new(0., 0.), rect.size)];
            let _: () = msg_send![veil.milk, setFrame: CGRect::new(CGPoint::new(0., 0.), rect.size)];
            let _: () = msg_send![veil.haze, setFrame: CGRect::new(CGPoint::new(0., 0.), rect.size)];
            let _: () = msg_send![veil.rim, setFrame: CGRect::new(CGPoint::new(0., rect.size.height - 1.), CGSize::new(rect.size.width, 1.))];
        }
        let tint = if home { white().opacity(0.8) } else { crate::editor_theme::Theme::bg_body().opacity(0.84) };
        if veil.dark != Some(dark) || veil.home != home || veil.wash != Some(tint) {
            veil.wash = Some(tint);
            veil.dark = Some(dark);
            veil.home = home;
            let _: () = msg_send![veil.view, setOverrideUserInterfaceStyle: if dark { 2isize } else { 1isize }];
            let _: () = msg_send![veil.smoke, setHidden: !smoked];
            // 首页深色之外都用「微糊 + 一层底色」：下面的字淡淡透出来、看不真切（IMG_9146、IMG_9224）。
            // 文档页原来是系统磨砂 + Clear 玻璃，字整个糊没了，玻璃露出来的底边还是一条亮线。
            // 文档用当前纸色，即使同为浅色，切换纸张也要刷新。
            let milky = !smoked;
            let wash: *const CGColor = msg_send![super::glass::ui_color(tint), CGColor];
            let _: () = msg_send![veil.milk, setBackgroundColor: wash];
            let _: () = msg_send![veil.glass, setHidden: milky];
            let _: () = msg_send![veil.frost, setHidden: milky];
            let _: () = msg_send![veil.haze, setHidden: !milky];
            let _: () = msg_send![veil.milk, setHidden: !milky];
            let _: () = msg_send![veil.rim, setOpacity: if !home { 0f32 } else if smoked { 0.28f32 } else { 0.5f32 }];
        }
        if !veil.shown { veil.shown = true; fade(veil.view, 1.); }
    });
}

/// 空间头像：和 `space::icon_el` 同样的圆角方块，有图片铺图片，没有就是底色。放在浮层里、带子的上面，不跟着带子淡入淡出。
fn write_avatar(frame: Bounds<Pixels>, image: Option<&std::path::Path>, color: Hsla, window: &Window) {
    SEEN.with(|s| { let (b, t, _) = s.get(); s.set((b, t, true)) });
    let Ok(handle) = HasWindowHandle::window_handle(window) else { return; };
    let RawWindowHandle::UiKit(handle) = handle.as_raw() else { return; };
    let parent = super::shot::overlay(handle.ui_view.as_ptr() as *mut AnyObject);
    AVATAR.with(|slot| unsafe {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            let view: *mut AnyObject = msg_send![AnyClass::get(c"UIView").unwrap(), new];
            let _: () = msg_send![view, setClipsToBounds: false];
            let _: () = msg_send![view, setUserInteractionEnabled: false];
            let img: *mut AnyObject = msg_send![AnyClass::get(c"UIImageView").unwrap(), new];
            // 2 = UIViewContentModeScaleAspectFill，同 `ObjectFit::Cover`。
            let _: () = msg_send![img, setContentMode: 2isize];
            let _: () = msg_send![view, addSubview: img];
            let _: () = msg_send![parent, addSubview: view];
            let blur: *mut AnyObject = msg_send![AnyClass::get(c"UIImageView").unwrap(), new];
            let _: () = msg_send![blur, setUserInteractionEnabled: false];
            let _: () = msg_send![blur, setAlpha: 0f64];
            let _: () = msg_send![parent, addSubview: blur];
            *slot = Some(Avatar { view, img, parent, frame: None, key: None, blurred: false, blur, shown: false });
        }
        let a = slot.as_mut().unwrap();
        // 带子后建时会插到最底下，头像总在它上面；这里只保证还在浮层里。
        if a.parent != parent {
            let _: () = msg_send![parent, addSubview: a.view];
            let _: () = msg_send![parent, addSubview: a.blur];
            a.parent = parent;
        }
        // 头像是立起来的样子（`tilt`），四周各多出 `tilt::PAD`。
        let size = f64::from(frame.size.width);
        let resized = a.frame.is_none_or(|old| old.size.width != frame.size.width);
        if a.frame != Some(frame) {
            a.frame = Some(frame);
            let pad = size * f64::from(super::tilt::PAD);
            let outer = CGRect::new(CGPoint::new(f64::from(frame.origin.x) - pad, f64::from(frame.origin.y) - pad), CGSize::new(size + pad * 2., size + pad * 2.));
            let _: () = msg_send![a.view, setFrame: outer];
            if resized { let _: () = msg_send![a.img, setFrame: CGRect::new(CGPoint::new(0., 0.), outer.size)]; }
            let _: () = msg_send![a.blur, setFrame: outer];
        }
        let tilted = super::tilt::image(image, color, frame.size.width.into(), super::tilt::ANGLE);
        if resized || a.key != tilted {
            a.key = tilted;
            let picture: *mut AnyObject = match &a.key {
                Some(p) => msg_send![AnyClass::get(c"UIImage").unwrap(), imageWithContentsOfFile: ns_string(&p.to_string_lossy())],
                None => std::ptr::null_mut(),
            };
            let _: () = msg_send![a.img, setImage: picture];
            if a.blurred {
                let _: () = msg_send![a.blur, setImage: std::ptr::null_mut::<AnyObject>()];
                a.blurred = false;
            }
        }
        if !a.shown { let _: () = msg_send![a.view, setHidden: false]; }
        // 返回首页（照 Craft）：页面一动，返回键先很快散掉，这里稍晚一点从一团模糊里清楚起来，不是一下出现。
        if !std::mem::replace(&mut a.shown, true) && (super::shot::sliding() || super::shot::just_slid()) { reveal(a); }
    });
    AVATAR_FRAMES.with(|f| f.set(f.get().saturating_add(1)));
}

// 平常只画清晰版。只有下面两段动画会让模糊版露面。
unsafe fn prepare_blur(a: &mut Avatar) {
    if a.blurred { return; }
    unsafe {
        let picture: *mut AnyObject = msg_send![a.img, image];
        let blur = blur_image(picture);
        if !blur.is_null() { let _: () = msg_send![a.blur, setImage: blur]; a.blurred = true; }
    }
}

/// 头像从模糊到清楚：模糊版先浮出来再淡掉，清楚的那个同时淡入（都晚 `DELAY` 开始，让返回键先走）。
unsafe fn reveal(a: &mut Avatar) {
    unsafe { prepare_blur(a); }
    const DELAY: f64 = 0.05;
    const DUR: f64 = 0.3;
    unsafe {
        let number = |v: f64| -> *mut AnyObject { msg_send![AnyClass::get(c"NSNumber").unwrap(), numberWithDouble: v] };
        let array = |vs: &[f64]| -> *mut AnyObject {
            let list: *mut AnyObject = msg_send![AnyClass::get(c"NSMutableArray").unwrap(), array];
            for v in vs { let _: () = msg_send![list, addObject: number(*v)]; }
            list
        };
        let ca = AnyClass::get(c"CATransaction").unwrap();
        let _: () = msg_send![ca, begin];
        let _: () = msg_send![ca, setDisableActions: true];
        let sharp: *mut AnyObject = msg_send![a.view, layer];
        let now: f64 = msg_send![sharp, convertTime: ca_now(), fromLayer: std::ptr::null_mut::<AnyObject>()];
        let anim: *mut AnyObject = msg_send![AnyClass::get(c"CAKeyframeAnimation").unwrap(), animationWithKeyPath: ns_string("opacity")];
        let _: () = msg_send![anim, setValues: array(&[0., 0., 1.])];
        let _: () = msg_send![anim, setKeyTimes: array(&[0., 0.35, 1.])];
        let _: () = msg_send![anim, setDuration: DUR];
        let _: () = msg_send![anim, setBeginTime: now + DELAY];
        let _: () = msg_send![anim, setFillMode: ns_string("backwards")];
        let _: () = msg_send![sharp, addAnimation: anim, forKey: ns_string("reveal")];
        let soft: *mut AnyObject = msg_send![a.blur, layer];
        let anim: *mut AnyObject = msg_send![AnyClass::get(c"CAKeyframeAnimation").unwrap(), animationWithKeyPath: ns_string("opacity")];
        let _: () = msg_send![anim, setValues: array(&[0., 0.85, 0.])];
        let _: () = msg_send![anim, setKeyTimes: array(&[0., 0.3, 1.])];
        let _: () = msg_send![anim, setDuration: DUR];
        let _: () = msg_send![anim, setBeginTime: now + DELAY];
        let _: () = msg_send![anim, setFillMode: ns_string("backwards")];
        let _: () = msg_send![soft, addAnimation: anim, forKey: ns_string("reveal")];
        let _: () = msg_send![ca, commit];
    }
}
/// 反过来：化成一团模糊散掉，散完还没被叫回来才真的藏起。
unsafe fn conceal(a: &mut Avatar) {
    unsafe { prepare_blur(a); }
    unsafe {
        let array = |vs: &[f64]| -> *mut AnyObject {
            let list: *mut AnyObject = msg_send![AnyClass::get(c"NSMutableArray").unwrap(), array];
            for v in vs { let n: *mut AnyObject = msg_send![AnyClass::get(c"NSNumber").unwrap(), numberWithDouble: *v]; let _: () = msg_send![list, addObject: n]; }
            list
        };
        let ca = AnyClass::get(c"CATransaction").unwrap();
        let view = a.view as usize;
        let done = block2::RcBlock::new(move || if AVATAR.with(|a| a.try_borrow().is_ok_and(|a| a.as_ref().is_some_and(|a| !a.shown))) {
            let _: () = msg_send![view as *mut AnyObject, setHidden: true];
            let layer: *mut AnyObject = msg_send![view as *mut AnyObject, layer];
            let _: () = msg_send![layer, removeAnimationForKey: ns_string("reveal")];
        });
        let _: () = msg_send![ca, begin];
        let _: () = msg_send![ca, setCompletionBlock: &*done];
        for (view, values) in [(a.view, [1., 0., 0.]), (a.blur, [0., 0.85, 0.])] {
            let anim: *mut AnyObject = msg_send![AnyClass::get(c"CAKeyframeAnimation").unwrap(), animationWithKeyPath: ns_string("opacity")];
            let _: () = msg_send![anim, setValues: array(&values)];
            let _: () = msg_send![anim, setKeyTimes: array(&[0., 0.4, 1.])];
            let _: () = msg_send![anim, setDuration: 0.22f64];
            let _: () = msg_send![anim, setFillMode: ns_string("forwards")];
            let _: () = msg_send![anim, setRemovedOnCompletion: false];
            let layer: *mut AnyObject = msg_send![view, layer];
            let _: () = msg_send![layer, addAnimation: anim, forKey: ns_string("reveal")];
        }
        let _: () = msg_send![ca, commit];
    }
}
fn ca_now() -> f64 { unsafe extern "C" { fn CACurrentMediaTime() -> f64; } unsafe { CACurrentMediaTime() } }

#[repr(C)]
struct CGImage { _private: [u8; 0] }
unsafe impl RefEncode for CGImage { const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGImage", &[])); }
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" { fn CGImageRelease(image: *mut CGImage); }
#[link(name = "CoreImage", kind = "framework")]
unsafe extern "C" {}

use super::pictures::Shared;
fn context() -> *mut AnyObject {
    static CONTEXT: std::sync::OnceLock<Shared> = std::sync::OnceLock::new();
    CONTEXT.get_or_init(|| Shared(unsafe { msg_send![AnyClass::get(c"CIContext").unwrap(), context] })).get()
}

/// 头像的模糊版先在后台做好（`warm.rs`）：第一次做要建 CIContext、编译滤镜，几十毫秒，不占第一次换页的那一下。
pub fn warm(cx: &mut gpui::Context<crate::app::Workspace>) {
    let Some(picture) = AVATAR.with(|a| a.borrow().as_ref().filter(|a| !a.blurred).and_then(|a| unsafe { objc2::rc::Retained::retain(msg_send![a.img, image]) })).map(Shared) else { return };
    let made = cx.background_executor().spawn_with_priority(gpui::Priority::Low, async move {
        let picture = picture;
        let blur = objc2::rc::autoreleasepool(|_| unsafe { objc2::rc::Retained::retain(blur_image(objc2::rc::Retained::as_ptr(&picture.0).cast_mut())) }).map(Shared);
        (picture, blur)
    });
    cx.spawn(async move |_, _| {
        let (picture, Some(blur)) = made.await else { return };
        AVATAR.with(|a| if let Some(a) = a.borrow_mut().as_mut().filter(|a| !a.blurred) { unsafe {
            // 做的时候换了头像：这张不要。
            let now: *mut AnyObject = msg_send![a.img, image];
            if !std::ptr::eq(now, objc2::rc::Retained::as_ptr(&picture.0)) { return; }
            let _: () = msg_send![a.blur, setImage: &*blur.0];
            a.blurred = true;
        } });
    }).detach();
}

/// 一张图（立起来的头像）的高斯模糊版，大小不变。
unsafe fn blur_image(picture: *mut AnyObject) -> *mut AnyObject {
    unsafe {
        if picture.is_null() { return std::ptr::null_mut(); }
        let scale: f64 = msg_send![picture, scale];
        let cg: *mut CGImage = msg_send![picture, CGImage];
        let Some(ci_class) = AnyClass::get(c"CIImage") else { return std::ptr::null_mut(); };
        let input: *mut AnyObject = msg_send![ci_class, imageWithCGImage: cg];
        let extent: CGRect = msg_send![input, extent];
        let filter: *mut AnyObject = msg_send![AnyClass::get(c"CIFilter").unwrap(), filterWithName: ns_string("CIGaussianBlur")];
        if filter.is_null() { return std::ptr::null_mut(); }
        let _: () = msg_send![filter, setValue: input, forKey: ns_string("inputImage")];
        let radius: *mut AnyObject = msg_send![AnyClass::get(c"NSNumber").unwrap(), numberWithDouble: 4. * scale];
        let _: () = msg_send![filter, setValue: radius, forKey: ns_string("inputRadius")];
        let output: *mut AnyObject = msg_send![filter, outputImage];
        let out: *mut CGImage = msg_send![context(), createCGImage: output, fromRect: extent];
        if out.is_null() { return std::ptr::null_mut(); }
        let image: *mut AnyObject = msg_send![AnyClass::get(c"UIImage").unwrap(), imageWithCGImage: out, scale: scale, orientation: 0isize];
        CGImageRelease(out);
        image
    }
}


fn write(frame: Bounds<Pixels>, title: &str, folder: &str, icon: Option<&str>, ink: Hsla, sub: Hsla, centered: bool) {
    SEEN.with(|s| { let (b, _, a) = s.get(); s.set((b, true, a)) });
    VEIL.with(|v| unsafe {
        let mut slot = v.borrow_mut();
        let Some(veil) = slot.as_mut() else { return; };
        let frame = Bounds::new(frame.origin - veil.frame.origin, frame.size);
        let icon = icon.filter(|_| !folder.is_empty());
        let old = veil.text.as_ref();
        let align = old.is_none_or(|t| t.centered != centered);
        let layout = align || old.is_none_or(|t| t.frame != frame || t.folder.is_empty() != folder.is_empty());
        let title_changed = old.is_none_or(|t| t.title != title);
        let folder_changed = old.is_none_or(|t| t.folder != folder || t.icon.as_deref() != icon);
        let ink_changed = old.is_none_or(|t| t.ink != ink);
        let sub_changed = old.is_none_or(|t| t.sub != sub);
        if !(layout || title_changed || folder_changed || ink_changed || sub_changed) { return; }
        if align {
            let (size, weight) = if centered { (f64::from(super::hub::SECTION_TITLE_SIZE), 0.4) } else { (15., 0.3) };
            let font: *mut AnyObject = msg_send![AnyClass::get(c"UIFont").unwrap(), systemFontOfSize: size, weight: weight];
            let _: () = msg_send![veil.title, setFont: font];
            let _: () = msg_send![veil.title, setTextAlignment: if centered { 1isize } else { 0isize }];
            let _: () = msg_send![veil.sub, setTextAlignment: if centered { 1isize } else { 0isize }];
        }
        if layout {
            let (x, y, w) = (f64::from(frame.origin.x), f64::from(frame.origin.y), f64::from(frame.size.width));
            let height = if centered { f64::from(super::hub::SECTION_TITLE_LINE) } else { 20. };
            let (ty, sy) = if folder.is_empty() { (y + (34. - height) / 2., y + 27.) } else { (y, y + 20.) };
            let _: () = msg_send![veil.title, setFrame: CGRect::new(CGPoint::new(x, ty), CGSize::new(w, height))];
            let _: () = msg_send![veil.sub, setFrame: CGRect::new(CGPoint::new(x, sy), CGSize::new(w, 14.))];
        }
        if ink_changed { let _: () = msg_send![veil.title, setTextColor: super::glass::ui_color(ink)]; }
        if title_changed { let _: () = msg_send![veil.title, setText: ns_string(title)]; }
        if let Some(icon) = icon {
            if folder_changed || sub_changed { sub_with_icon(veil.sub, icon, folder, sub); }
        } else {
            if sub_changed || old.is_some_and(|t| t.icon.is_some()) { let _: () = msg_send![veil.sub, setTextColor: super::glass::ui_color(sub)]; }
            if folder_changed { let _: () = msg_send![veil.sub, setText: ns_string(folder)]; }
        }
        if old.is_none_or(|t| t.title.is_empty()) && (!title.is_empty() || !folder.is_empty()) { fade(veil.title, 1.); fade(veil.sub, 1.); }
        let text = veil.text.get_or_insert_with(|| Caption { frame, title: String::new(), folder: String::new(), icon: None, ink, sub, centered });
        if title_changed { title.clone_into(&mut text.title); }
        if folder_changed { folder.clone_into(&mut text.folder); text.icon = icon.map(str::to_owned); }
        (text.frame, text.ink, text.sub, text.centered) = (frame, ink, sub, centered);
    });
}

/// 文件夹那一行：前面一个和字同色的小图标（照 Craft），再空一格是文件夹名。图标是现成的 SVG（`glass::icon_image`），着好色再插进字里。
unsafe fn sub_with_icon(label: *mut AnyObject, icon: &str, folder: &str, color: Hsla) {
    unsafe {
        let ink = super::glass::ui_color(color);
        let _: () = msg_send![label, setTextColor: ink];
        let image = super::glass::icon_image(icon, 11.);
        if image.is_null() { let _: () = msg_send![label, setText: ns_string(folder)]; return; }
        // 1 = UIImageRenderingModeAlwaysOriginal：颜色画进图里，不跟着 tintColor 变。
        let image: *mut AnyObject = msg_send![image, imageWithTintColor: ink, renderingMode: 1isize];
        let attachment: *mut AnyObject = msg_send![AnyClass::get(c"NSTextAttachment").unwrap(), new];
        let _: () = msg_send![attachment, setImage: image];
        // 11pt 的字：图标底边落在基线下面一点，和字的视觉中线对齐。
        let _: () = msg_send![attachment, setBounds: CGRect::new(CGPoint::new(0., -1.5), CGSize::new(11., 11.))];
        let glyph: *mut AnyObject = msg_send![AnyClass::get(c"NSAttributedString").unwrap(), attributedStringWithAttachment: attachment];
        let text: *mut AnyObject = msg_send![AnyClass::get(c"NSMutableAttributedString").unwrap(), new];
        let _: () = msg_send![text, appendAttributedString: glyph];
        let rest: *mut AnyObject = msg_send![AnyClass::get(c"NSAttributedString").unwrap(), alloc];
        let rest: *mut AnyObject = msg_send![rest, initWithString: ns_string(&format!(" {folder}"))];
        let _: () = msg_send![text, appendAttributedString: rest];
        let _: () = msg_send![rest, release];
        let _: () = msg_send![label, setAttributedText: text];
        let _: () = msg_send![text, release];
        let _: () = msg_send![attachment, release];
        // 换成带属性的字之后，字号和颜色照这一行原来的。
        let font: *mut AnyObject = msg_send![AnyClass::get(c"UIFont").unwrap(), systemFontOfSize: 11f64, weight: 0f64];
        let _: () = msg_send![label, setFont: font];
        let _: () = msg_send![label, setTextColor: ink];
    }
}

unsafe fn ns_string(s: &str) -> *mut AnyObject {
    let c = std::ffi::CString::new(s).unwrap_or_default();
    unsafe { msg_send![AnyClass::get(c"NSString").unwrap(), stringWithUTF8String: c.as_ptr()] }
}

#[repr(C)]
struct CGColor { _private: [u8; 0] }
unsafe impl RefEncode for CGColor { const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[])); }
