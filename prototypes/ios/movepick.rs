//! 手机上的「移动到」（照 Craft，IMG_9544）：页面稍稍压暗，上半屏浮起一张原生玻璃卡片，顶上是输入框
//! （「移动文档到…」，键盘直接弹起，打字筛文件夹）和关闭钮，下面一列去处：第一行「未分类」（文档库顶层），
//! 接着是所有文件夹，按层缩进、文件夹自己的颜色。现在所在的那一行打勾；要移动的文件夹和它里面的文件夹不列出来
//! （不能挪进自己）。点一行就移过去、卡片收起（`Workspace::move_docs`，和桌面「确定」同一条路）；点卡片外面收起。
//! 替掉桌面那个居中的对话框（`open_move` 在窄屏时转到这里）。
use std::cell::{Cell, RefCell};

use objc2::runtime::{AnyClass, AnyObject, NSObject};
use objc2::{ClassType, define_class, msg_send};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};

use crate::app::Workspace;
use crate::settings::{display_title, tr};

/// 面板里的一行：目标（`None` 是顶层）、名字、缩进几层、颜色、是不是现在所在的地方。
#[derive(Clone)]
struct Place { target: Option<String>, title: String, depth: usize, tint: gpui::Hsla, here: bool }
thread_local! { static PLACES: RefCell<Vec<Place>> = const { RefCell::new(Vec::new()) }; }
thread_local! { static IDS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }
// 搜索框里的字（小写），和照它筛出来的那几行在 `PLACES` 里的位置。搜索时不缩进。
thread_local! { static QUERY: RefCell<String> = const { RefCell::new(String::new()) }; }
thread_local! { static SHOWN: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) }; }
thread_local! { static SOURCE: Cell<*mut AnyObject> = const { Cell::new(std::ptr::null_mut()) }; }
thread_local! { static TABLE: Cell<*mut AnyObject> = const { Cell::new(std::ptr::null_mut()) }; }
const ROW_H: f64 = 42.;
/// 卡片顶上输入框那一行的高度、卡片的圆角和左右边距。
const FIELD_H: f64 = 52.;
const RADIUS: f64 = 24.;
const SIDE: f64 = 16.;

/// 比较用的样子：小写，去掉空白和拼音输入法拼写中的分隔号（打「ex」时输入框里是「e x」）。
fn squash(s: &str) -> String { s.to_lowercase().chars().filter(|c| !c.is_whitespace() && *c != '\'').collect() }

fn refilter() {
    let q = QUERY.with(|q| q.borrow().clone());
    // 顶层那一行一直在：搜不到文件夹时也能移回去。
    let shown = PLACES.with(|p| p.borrow().iter().enumerate().filter(|(_, p)| q.is_empty() || p.target.is_none() || squash(&p.title).contains(&q)).map(|(i, _)| i).collect());
    SHOWN.with(|s| *s.borrow_mut() = shown);
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "QuietMdMovePickSource"]
    struct Source;

    impl Source {
        #[unsafe(method(tableView:numberOfRowsInSection:))]
        fn rows(&self, _table: *mut AnyObject, _section: isize) -> isize { SHOWN.with(|s| s.borrow().len()) as isize }

        #[unsafe(method(tableView:cellForRowAtIndexPath:))]
        fn cell(&self, _table: *mut AnyObject, at: *mut AnyObject) -> *mut AnyObject {
            let row: isize = unsafe { msg_send![at, row] };
            let place = SHOWN.with(|s| s.borrow().get(row as usize).copied()).and_then(|i| PLACES.with(|p| p.borrow().get(i).cloned()));
            let flat = QUERY.with(|q| !q.borrow().is_empty());
            unsafe { make_cell(place.as_ref(), flat) }
        }

        #[unsafe(method(tableView:didSelectRowAtIndexPath:))]
        fn selected(&self, _table: *mut AnyObject, at: *mut AnyObject) {
            let row: isize = unsafe { msg_send![at, row] };
            let Some(place) = SHOWN.with(|s| s.borrow().get(row as usize).copied()).and_then(|i| PLACES.with(|p| p.borrow().get(i).cloned())) else { return };
            let ids = IDS.with(|i| i.borrow().clone());
            super::glass::haptic();
            unsafe { close(); }
            // 点的就是现在所在的地方：只收起面板。
            if place.here { return; }
            super::menu::dispatch(move |w, _, cx| {
                w.move_docs(&ids, place.target.clone(), cx);
                w.batch = None;
                w.row_menu = None;
            });
        }

        #[unsafe(method(scrollViewWillBeginDragging:))]
        fn dragging(&self, table: *mut AnyObject) {
            unsafe { let _: bool = msg_send![table, endEditing: true]; }
        }
    }
);

/// 输入框里的字变了：重新筛、重载表。
fn searched(text: String) {
    QUERY.with(|s| *s.borrow_mut() = squash(&text));
    refilter();
    let table = TABLE.with(|t| t.get());
    if !table.is_null() { unsafe { let _: () = msg_send![table, reloadData]; } }
}

unsafe fn close() {
    unsafe {
        let root = super::files::root_controller();
        if !root.is_null() { let _: () = msg_send![root, dismissViewControllerAnimated: true, completion: std::ptr::null_mut::<AnyObject>()]; }
    }
}

unsafe fn ns_string(s: &str) -> *mut AnyObject {
    let c = std::ffi::CString::new(s).unwrap_or_default();
    unsafe { msg_send![AnyClass::get(c"NSString").unwrap(), stringWithUTF8String: c.as_ptr()] }
}
unsafe fn ns_str(s: *mut AnyObject) -> String {
    unsafe {
        if s.is_null() { return String::new(); }
        let utf8: *const std::ffi::c_char = msg_send![s, UTF8String];
        if utf8.is_null() { String::new() } else { std::ffi::CStr::from_ptr(utf8).to_string_lossy().into_owned() }
    }
}

/// 一行：图标（顶层是托盘，文件夹是文件夹、带它的颜色）、名字，按层缩进；现在所在的那一行行尾打勾。
unsafe fn make_cell(place: Option<&Place>, flat: bool) -> *mut AnyObject {
    unsafe {
        let cell: *mut AnyObject = msg_send![AnyClass::get(c"UITableViewCell").unwrap(), alloc];
        let cell: *mut AnyObject = msg_send![cell, initWithStyle: 0isize, reuseIdentifier: std::ptr::null_mut::<AnyObject>()];
        let Some(place) = place else { return msg_send![cell, autorelease] };
        let config: *mut AnyObject = msg_send![cell, defaultContentConfiguration];
        let _: () = msg_send![config, setText: ns_string(&place.title)];
        // 托盘和文件夹同一个字号，一列对齐（照 Craft：小一号的灰图标）。
        let size: *mut AnyObject = msg_send![AnyClass::get(c"UIImageSymbolConfiguration").unwrap(), configurationWithPointSize: 15f64];
        let icon: *mut AnyObject = msg_send![AnyClass::get(c"UIImage").unwrap(), systemImageNamed: ns_string(if place.target.is_none() { "tray" } else { "folder" }), withConfiguration: size];
        let _: () = msg_send![config, setImage: icon];
        let props: *mut AnyObject = msg_send![config, imageProperties];
        let _: () = msg_send![props, setTintColor: super::glass::ui_color(place.tint)];
        let _: () = msg_send![props, setReservedLayoutSize: CGSize::new(22., 22.)];
        let text: *mut AnyObject = msg_send![config, textProperties];
        let _: () = msg_send![text, setNumberOfLines: 1isize];
        // 默认上下边距按 44pt 行高算，42pt 的行里西文下伸部分会被切掉：上下收到 4pt。
        let _: () = msg_send![config, setDirectionalLayoutMargins: NSDirEdge { top: 4., leading: 0., bottom: 4., trailing: 0. }];
        let _: () = msg_send![cell, setContentConfiguration: config];
        // 玻璃透上来：单元格自己没有底色。
        let clear: *mut AnyObject = msg_send![AnyClass::get(c"UIColor").unwrap(), clearColor];
        let _: () = msg_send![cell, setBackgroundColor: clear];
        // 每层缩进 16pt，和首页展开的文件夹一样（`hub::INDENT`）。
        let _: () = msg_send![cell, setIndentationWidth: 16f64];
        let _: () = msg_send![cell, setIndentationLevel: if flat { 0 } else { place.depth as isize }];
        // 3 = UITableViewCellAccessoryCheckmark。
        if place.here { let _: () = msg_send![cell, setAccessoryType: 3isize]; }
        msg_send![cell, autorelease]
    }
}

/// 把 `ids` 移到别处：浮起卡片。已经有别的东西浮着（或还没有窗口）时不做事。
pub fn open(w: &Workspace, ids: Vec<String>) {
    if ids.is_empty() { return; }
    let tree = crate::tree::Tree::new(&w.entries);
    // 要移动的文件夹连同里面的东西：不列出来。
    let hidden: std::collections::HashSet<String> = ids.iter().flat_map(|id| tree.subtree(id)).collect();
    let moving: Vec<&crate::store::Entry> = ids.iter().filter_map(|id| w.entries.iter().find(|e| &e.id == id)).collect();
    // 大家都在同一处时那一处打勾。
    let here = moving.first().map(|e| e.meta.parent.clone()).filter(|p| moving.iter().all(|e| &e.meta.parent == p));
    let only_folders = !moving.is_empty() && moving.iter().all(|e| e.meta.folder.is_some());
    // 文档的顶层就是「未分类」；只挪文件夹时那是文件夹的最外层。
    let root = if only_folders { tr("顶层", "Top level") } else { tr("未分类", "Unsorted") };
    let mut places = vec![Place { target: None, title: root.to_string(), depth: 0, tint: crate::theme::Theme::text_caption(), here: here == Some(None) }];
    for (e, depth) in tree.rows(|_| true) {
        if e.meta.folder.is_none() || hidden.contains(&e.id) { continue; }
        let tint = if e.meta.folder_color.is_some() { super::folder_tint(e) } else { crate::theme::Theme::text_caption() };
        places.push(Place { target: Some(e.id.clone()), title: display_title(&e.title), depth, tint, here: here.as_ref().is_some_and(|h| h.as_deref() == Some(e.id.as_str())) });
    }
    let n = places.len();
    let prompt = match (moving.len(), only_folders) {
        (1, false) => tr("移动文档到…", "Move Document to…").to_string(),
        (1, true) => tr("移动文件夹到…", "Move Folder to…").to_string(),
        (k, _) => if crate::settings::english() { format!("Move {k} Items to…") } else { format!("移动 {k} 项到…") },
    };
    PLACES.with(|p| *p.borrow_mut() = places);
    IDS.with(|i| *i.borrow_mut() = ids);
    QUERY.with(|q| q.borrow_mut().clear());
    refilter();
    unsafe {
        let root = super::files::root_controller();
        if root.is_null() { return; }
        let presented: *mut AnyObject = msg_send![root, presentedViewController];
        if !presented.is_null() { return; }
        let mut source = SOURCE.with(|s| s.get());
        if source.is_null() {
            // 表格对代理是弱引用：这一个一直留着。
            source = msg_send![Source::class(), new];
            SOURCE.with(|s| s.set(source));
        }
        let color = AnyClass::get(c"UIColor").unwrap();
        let clear: *mut AnyObject = msg_send![color, clearColor];
        let rview: *mut AnyObject = msg_send![root, view];
        let full: CGRect = msg_send![rview, bounds];
        let (sw, sh) = (full.size.width, full.size.height);
        // 停在页面的大标题下面一点（照 Craft）。
        let top = f64::from(f32::from(super::insets().top)) + 136.;
        // 键盘大约占下面 46%：卡片停在它上面，放不下就在卡片里滚。
        let max_h = (sh * 0.54 - top - 12.).max(FIELD_H + ROW_H * 2.);
        let h = (FIELD_H + 1. + 8. + ROW_H * n as f64 + 8.).min(max_h);

        // 整页：一层很淡的压暗，点它收起。
        let view: *mut AnyObject = msg_send![AnyClass::get(c"UIView").unwrap(), alloc];
        let view: *mut AnyObject = msg_send![view, initWithFrame: full];
        let dim: *mut AnyObject = msg_send![AnyClass::get(c"UIButton").unwrap(), buttonWithType: 0isize];
        let _: () = msg_send![dim, setFrame: full];
        let _: () = msg_send![dim, setAutoresizingMask: 18usize];
        let shade: *mut AnyObject = msg_send![color, colorWithWhite: 0f64, alpha: if crate::theme::dark() { 0.35f64 } else { 0.12f64 }];
        let _: () = msg_send![dim, setBackgroundColor: shade];
        super::assist::card::on(dim, 64, || close());
        let _: () = msg_send![view, addSubview: dim];

        // 卡片：原生玻璃（没有 Liquid Glass 时是系统的材质模糊），圆角 24。
        let frame = CGRect::new(CGPoint::new(SIDE, top), CGSize::new(sw - SIDE * 2., h));
        let effect: *mut AnyObject = match AnyClass::get(c"UIGlassEffect").filter(|_| super::glass::supported()) {
            Some(glass) => msg_send![glass, effectWithStyle: 0isize],
            // 10 = UIBlurEffectStyleSystemMaterial
            None => msg_send![AnyClass::get(c"UIBlurEffect").unwrap(), effectWithStyle: 10isize],
        };
        let card: *mut AnyObject = msg_send![AnyClass::get(c"UIVisualEffectView").unwrap(), alloc];
        let card: *mut AnyObject = msg_send![card, initWithEffect: effect];
        let _: () = msg_send![card, setFrame: frame];
        if let (Some(corners), Some(corner)) = (AnyClass::get(c"UICornerConfiguration"), AnyClass::get(c"UICornerRadius")) {
            let fixed: *mut AnyObject = msg_send![corner, fixedRadius: RADIUS];
            let config: *mut AnyObject = msg_send![corners, configurationWithUniformRadius: fixed];
            let _: () = msg_send![card, setCornerConfiguration: config];
        } else {
            let layer: *mut AnyObject = msg_send![card, layer];
            let _: () = msg_send![layer, setCornerRadius: RADIUS];
            let _: () = msg_send![card, setClipsToBounds: true];
        }
        let content: *mut AnyObject = msg_send![card, contentView];
        let w = frame.size.width;

        // 输入框那一行：放大镜、输入框、关闭钮。
        let symbol: *mut AnyObject = msg_send![AnyClass::get(c"UIImageSymbolConfiguration").unwrap(), configurationWithPointSize: 15f64];
        let glass: *mut AnyObject = msg_send![AnyClass::get(c"UIImage").unwrap(), systemImageNamed: ns_string("magnifyingglass"), withConfiguration: symbol];
        let lens: *mut AnyObject = msg_send![AnyClass::get(c"UIImageView").unwrap(), alloc];
        let lens: *mut AnyObject = msg_send![lens, initWithImage: glass];
        let _: () = msg_send![lens, setFrame: CGRect::new(CGPoint::new(18., (FIELD_H - 20.) / 2.), CGSize::new(20., 20.))];
        let _: () = msg_send![lens, setContentMode: 4isize];
        let sub: *mut AnyObject = msg_send![color, secondaryLabelColor];
        let _: () = msg_send![lens, setTintColor: sub];
        let _: () = msg_send![content, addSubview: lens];
        let _: () = msg_send![lens, release];
        let field: *mut AnyObject = msg_send![AnyClass::get(c"UITextField").unwrap(), alloc];
        let field: *mut AnyObject = msg_send![field, initWithFrame: CGRect::new(CGPoint::new(46., 0.), CGSize::new(w - 46. - 48., FIELD_H))];
        let font: *mut AnyObject = msg_send![AnyClass::get(c"UIFont").unwrap(), preferredFontForTextStyle: ns_string("UICTFontTextStyleBody")];
        let _: () = msg_send![field, setFont: font];
        let _: () = msg_send![field, setPlaceholder: ns_string(&prompt)];
        let _: () = msg_send![field, setTintColor: super::glass::ui_color(crate::theme::Theme::primary())];
        // 输入特性在输入框上是转发实现的，objc2 调试构建的方法检查找不到，直接走 objc_msgSend（同 unsplash.rs）：
        // 9 = UIReturnKeyDone，1 = 不自动更正。
        let set: unsafe extern "C" fn(*mut AnyObject, objc2::runtime::Sel, isize) = std::mem::transmute(objc2::ffi::objc_msgSend as *const ());
        set(field, objc2::sel!(setReturnKeyType:), 9);
        set(field, objc2::sel!(setAutocorrectionType:), 1);
        let f = field as usize;
        // 131072 = UIControlEventEditingChanged；524288 = UIControlEventEditingDidEndOnExit（按「完成」收键盘）。
        super::assist::card::on(field, 131072, move || searched(super::assist::card::text_of(f as *mut AnyObject)));
        super::assist::card::on(field, 524288, || {});
        let _: () = msg_send![content, addSubview: field];
        let _: () = msg_send![field, release];
        // 关闭：灰色实心圆里一个叉（照 Craft）。
        let x: *mut AnyObject = msg_send![AnyClass::get(c"UIButton").unwrap(), buttonWithType: 0isize];
        let _: () = msg_send![x, setFrame: CGRect::new(CGPoint::new(w - 46., (FIELD_H - 34.) / 2.), CGSize::new(34., 34.))];
        let size: *mut AnyObject = msg_send![AnyClass::get(c"UIImageSymbolConfiguration").unwrap(), configurationWithPointSize: 20f64];
        let mark: *mut AnyObject = msg_send![AnyClass::get(c"UIImage").unwrap(), systemImageNamed: ns_string("xmark.circle.fill"), withConfiguration: size];
        let _: () = msg_send![x, setImage: mark, forState: 0usize];
        let faint: *mut AnyObject = msg_send![color, tertiaryLabelColor];
        let _: () = msg_send![x, setTintColor: faint];
        let _: () = msg_send![x, setAccessibilityLabel: ns_string(tr("关闭", "Close"))];
        super::assist::card::on(x, 64, || close());
        let _: () = msg_send![content, addSubview: x];
        // 一道细线，下面是去处。
        let line: *mut AnyObject = msg_send![AnyClass::get(c"UIView").unwrap(), alloc];
        let line: *mut AnyObject = msg_send![line, initWithFrame: CGRect::new(CGPoint::new(0., FIELD_H), CGSize::new(w, 1. / 3.))];
        let sep: *mut AnyObject = msg_send![color, separatorColor];
        let _: () = msg_send![line, setBackgroundColor: sep];
        let _: () = msg_send![content, addSubview: line];
        let _: () = msg_send![line, release];

        let table: *mut AnyObject = msg_send![AnyClass::get(c"UITableView").unwrap(), alloc];
        // 0 = UITableViewStylePlain
        let table: *mut AnyObject = msg_send![table, initWithFrame: CGRect::new(CGPoint::new(0., FIELD_H + 1.), CGSize::new(w, h - FIELD_H - 1.)), style: 0isize];
        TABLE.with(|t| t.set(table));
        let _: () = msg_send![table, setDataSource: source];
        let _: () = msg_send![table, setDelegate: source];
        let _: () = msg_send![table, setRowHeight: ROW_H];
        let _: () = msg_send![table, setBackgroundColor: clear];
        // 0 = UITableViewCellSeparatorStyleNone：照 Craft，行之间没有线。
        let _: () = msg_send![table, setSeparatorStyle: 0isize];
        let _: () = msg_send![table, setContentInset: UIEdge { top: 8., left: 0., bottom: 8., right: 0. }];
        let _: () = msg_send![table, setKeyboardDismissMode: 1isize];
        let _: () = msg_send![content, addSubview: table];
        let _: () = msg_send![table, release];
        let _: () = msg_send![view, addSubview: card];
        let _: () = msg_send![card, release];

        let controller: *mut AnyObject = msg_send![AnyClass::get(c"UIViewController").unwrap(), new];
        let _: () = msg_send![controller, setView: view];
        let _: () = msg_send![view, release];
        let _: () = msg_send![view, setBackgroundColor: clear];
        let _: () = msg_send![controller, setOverrideUserInterfaceStyle: if crate::theme::dark() { 2isize } else { 1isize }];
        // 5 = UIModalPresentationOverFullScreen（下面的页面留着）；2 = UIModalTransitionStyleCrossDissolve。
        let _: () = msg_send![controller, setModalPresentationStyle: 5isize];
        let _: () = msg_send![controller, setModalTransitionStyle: 2isize];
        let _: () = msg_send![root, presentViewController: controller, animated: true, completion: std::ptr::null_mut::<AnyObject>()];
        let _: bool = msg_send![field, becomeFirstResponder];
        let _: () = msg_send![controller, release];
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NSDirEdge { top: f64, leading: f64, bottom: f64, trailing: f64 }
unsafe impl objc2::Encode for NSDirEdge { const ENCODING: objc2::Encoding = objc2::Encoding::Struct("NSDirectionalEdgeInsets", &[const { objc2::Encoding::Double }; 4]); }
#[repr(C)]
#[derive(Clone, Copy)]
struct UIEdge { top: f64, left: f64, bottom: f64, right: f64 }
unsafe impl objc2::Encode for UIEdge { const ENCODING: objc2::Encoding = objc2::Encoding::Struct("UIEdgeInsets", &[const { objc2::Encoding::Double }; 4]); }
