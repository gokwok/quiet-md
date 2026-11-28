//! 改一段长文字（提示词的内容、正则、助手和人设的描述）：系统的页面卡片，顶上导航栏左边取消、右边完成，下面整页是 `UITextView`。
//! 预设里的字要原样留着：弯引号、破折号、自动更正、首字母大写、拼写检查都关掉。
//! 助手的运行时文件先在 `file` 里看（排好版的 Markdown），右上角「编辑」再进 `edit`。
use std::cell::RefCell;
use std::ffi::CStr;
use std::rc::Rc;

use objc2::{class, msg_send, runtime::AnyObject, Encode, Encoding};

use super::ns_string;

#[repr(C)] #[derive(Clone, Copy)] struct Insets { top: f64, left: f64, bottom: f64, right: f64 }
unsafe impl Encode for Insets { const ENCODING: Encoding = Encoding::Struct("UIEdgeInsets", &[const { Encoding::Double }; 4]); }
#[repr(C)] #[derive(Clone, Copy)] struct Affine { a: f64, b: f64, c: f64, d: f64, tx: f64, ty: f64 }
unsafe impl Encode for Affine { const ENCODING: Encoding = Encoding::Struct("CGAffineTransform", &[const { Encoding::Double }; 6]); }

/// 弹出来改 `value`；点完成时把改后的字交给 `done`（没改也交）。`mono` 用等宽字（正则）。返回假是没弹出来（上面正弹着别的）。
pub fn edit(title: &str, value: &str, mono: bool, done: impl Fn(String) + 'static) -> bool {
    edit_from(unsafe { super::super::files::root_controller() }, title, value, mono, done)
}
/// 同上，从 `host` 弹出（已经弹着的卡片上再叠一张）。
fn edit_from(host: *mut AnyObject, title: &str, value: &str, mono: bool, done: impl Fn(String) + 'static) -> bool {
    unsafe {
        if host.is_null() { return false; }
        let presented: *mut AnyObject = msg_send![host, presentedViewController];
        if !presented.is_null() { return false; }

        let text: *mut AnyObject = msg_send![class!(UITextView), new];
        let font: *mut AnyObject = if mono { msg_send![class!(UIFont), monospacedSystemFontOfSize: 15f64, weight: 0f64] } else { msg_send![class!(UIFont), systemFontOfSize: 17f64] };
        let _: () = msg_send![text, setFont: font];
        let _: () = msg_send![text, setText: ns_string(value)];
        let _: () = msg_send![text, setTextContainerInset: Insets { top: 16., left: 14., bottom: 32., right: 14. }];
        let _: () = msg_send![text, setAlwaysBounceVertical: true];
        // 2 = UIScrollViewKeyboardDismissModeInteractive：往下拖就收键盘。
        let _: () = msg_send![text, setKeyboardDismissMode: 2isize];
        let background: *mut AnyObject = msg_send![class!(UIColor), systemBackgroundColor];
        let _: () = msg_send![text, setBackgroundColor: background];
        // 输入特性在 UITextView 上是转发实现的，objc2 调试构建的方法检查找不到，直接走 objc_msgSend（同 `prompt`）。
        let set: unsafe extern "C" fn(*mut AnyObject, objc2::runtime::Sel, isize) = std::mem::transmute(objc2::ffi::objc_msgSend as *const ());
        set(text, objc2::sel!(setAutocapitalizationType:), 0);
        set(text, objc2::sel!(setAutocorrectionType:), 1);
        set(text, objc2::sel!(setSpellCheckingType:), 1);
        set(text, objc2::sel!(setSmartQuotesType:), 1);
        set(text, objc2::sel!(setSmartDashesType:), 1);
        set(text, objc2::sel!(setSmartInsertDeleteType:), 1);

        let page: *mut AnyObject = msg_send![class!(UIViewController), new];
        let _: () = msg_send![page, setView: text];
        let _: () = msg_send![page, setTitle: ns_string(title)];
        let nav: *mut AnyObject = msg_send![class!(UINavigationController), alloc];
        let nav: *mut AnyObject = msg_send![nav, initWithRootViewController: page];
        // 卡片不能往下一划就关掉：改了一半的字不会悄悄丢。
        let _: () = msg_send![nav, setModalInPresentation: true];
        let _: () = msg_send![nav, setOverrideUserInterfaceStyle: if crate::theme::dark() { 2isize } else { 1isize }];

        let close = move |save: bool| {
            if save {
                let s: *mut AnyObject = msg_send![text, text];
                let chars: *const std::ffi::c_char = if s.is_null() { std::ptr::null() } else { msg_send![s, UTF8String] };
                done(if chars.is_null() { String::new() } else { CStr::from_ptr(chars).to_string_lossy().into_owned() });
            }
            let _: bool = msg_send![text, resignFirstResponder];
            let none: Option<&block2::Block<dyn Fn()>> = None;
            let _: () = msg_send![nav, dismissViewControllerAnimated: true, completion: none];
        };
        let close = std::rc::Rc::new(close);
        let button = |system: isize, save: bool| -> *mut AnyObject {
            let run = close.clone();
            let handler = block2::RcBlock::new(move |_: *mut AnyObject| run(save));
            let action: *mut AnyObject = msg_send![class!(UIAction), actionWithTitle: ns_string(""), image: std::ptr::null_mut::<AnyObject>(), identifier: std::ptr::null_mut::<AnyObject>(), handler: &*handler];
            let item: *mut AnyObject = msg_send![class!(UIBarButtonItem), alloc];
            msg_send![item, initWithBarButtonSystemItem: system, primaryAction: action]
        };
        let item: *mut AnyObject = msg_send![page, navigationItem];
        // UIBarButtonSystemItemCancel = 1，Done = 0（iOS 26 上画成叉和勾）。
        let _: () = msg_send![item, setLeftBarButtonItem: button(1, false)];
        let _: () = msg_send![item, setRightBarButtonItem: button(0, true)];

        // 短的字直接弹键盘；长的（整段提示词）先让人看，点哪里改哪里。
        let short = value.chars().count() < 240;
        let focus = block2::RcBlock::new(move || if short { let _: bool = msg_send![text, becomeFirstResponder]; });
        let _: () = msg_send![host, presentViewController: nav, animated: true, completion: &*focus];
        let _: () = msg_send![text, release];
        let _: () = msg_send![page, release];
        let _: () = msg_send![nav, release];
        true
    }
}

/// 只读地看一段分好段的字（生成图的提示词）：同样的页面卡片，左边关掉，右边「拷贝」拷 `copy`。
/// 每段一个灰色小标题，下面是内容（第一段是人写的话，用正文字；后面是标签，用等宽字；都可以选中拷贝一截）；小标题空的那段整段灰着（模型、尺寸这类附注）。
pub fn show(title: &str, sections: &[(String, String)], copy: &str) -> bool {
    unsafe {
        let host = super::super::files::root_controller();
        if host.is_null() { return false; }
        let presented: *mut AnyObject = msg_send![host, presentedViewController];
        if !presented.is_null() { return false; }

        let body: *mut AnyObject = msg_send![class!(UIFont), monospacedSystemFontOfSize: 15f64, weight: 0f64];
        let plain: *mut AnyObject = msg_send![class!(UIFont), systemFontOfSize: 17f64];
        let head: *mut AnyObject = msg_send![class!(UIFont), systemFontOfSize: 13f64, weight: 0.3f64];
        let note: *mut AnyObject = msg_send![class!(UIFont), systemFontOfSize: 13f64];
        let ink: *mut AnyObject = msg_send![class!(UIColor), labelColor];
        let grey: *mut AnyObject = msg_send![class!(UIColor), secondaryLabelColor];
        let all: *mut AnyObject = msg_send![class!(NSMutableAttributedString), new];
        let append = |s: &str, font: *mut AnyObject, color: *mut AnyObject| {
            let attrs: *mut AnyObject = msg_send![class!(NSMutableDictionary), dictionary];
            let _: () = msg_send![attrs, setObject: font, forKey: ns_string("NSFont")];
            let _: () = msg_send![attrs, setObject: color, forKey: ns_string("NSColor")];
            let piece: *mut AnyObject = msg_send![class!(NSAttributedString), alloc];
            let piece: *mut AnyObject = msg_send![piece, initWithString: ns_string(s), attributes: attrs];
            let _: () = msg_send![all, appendAttributedString: piece];
            let _: () = msg_send![piece, release];
        };
        for (i, (h, t)) in sections.iter().enumerate() {
            if i > 0 { append("\n\n", note, grey); }
            if h.is_empty() { append(t.trim(), note, grey); continue; }
            append(&format!("{h}\n"), head, grey);
            append(t.trim(), if i == 0 { plain } else { body }, ink);
        }

        let text: *mut AnyObject = msg_send![class!(UITextView), new];
        let _: () = msg_send![text, setEditable: false];
        let _: () = msg_send![text, setAttributedText: all];
        let _: () = msg_send![all, release];
        let _: () = msg_send![text, setTextContainerInset: Insets { top: 16., left: 14., bottom: 32., right: 14. }];
        let _: () = msg_send![text, setAlwaysBounceVertical: true];
        let background: *mut AnyObject = msg_send![class!(UIColor), systemBackgroundColor];
        let _: () = msg_send![text, setBackgroundColor: background];

        let page: *mut AnyObject = msg_send![class!(UIViewController), new];
        let _: () = msg_send![page, setView: text];
        let _: () = msg_send![page, setTitle: ns_string(title)];
        let nav: *mut AnyObject = msg_send![class!(UINavigationController), alloc];
        let nav: *mut AnyObject = msg_send![nav, initWithRootViewController: page];
        let _: () = msg_send![nav, setOverrideUserInterfaceStyle: if crate::theme::dark() { 2isize } else { 1isize }];

        let close = block2::RcBlock::new(move |_: *mut AnyObject| {
            let none: Option<&block2::Block<dyn Fn()>> = None;
            let _: () = msg_send![nav, dismissViewControllerAnimated: true, completion: none];
        });
        let copy = copy.to_owned();
        let copied = block2::RcBlock::new(move |_: *mut AnyObject| {
            let board: *mut AnyObject = msg_send![class!(UIPasteboard), generalPasteboard];
            let _: () = msg_send![board, setString: ns_string(&copy)];
            super::super::glass::selection_haptic();
        });
        let none = std::ptr::null_mut::<AnyObject>();
        let action = |title: &str, handler: &block2::Block<dyn Fn(*mut AnyObject)>| -> *mut AnyObject {
            msg_send![class!(UIAction), actionWithTitle: ns_string(title), image: none, identifier: none, handler: handler]
        };
        let item: *mut AnyObject = msg_send![page, navigationItem];
        // UIBarButtonSystemItemClose = 24。
        let left: *mut AnyObject = msg_send![class!(UIBarButtonItem), alloc];
        let left: *mut AnyObject = msg_send![left, initWithBarButtonSystemItem: 24isize, primaryAction: action("", &close)];
        let right: *mut AnyObject = msg_send![class!(UIBarButtonItem), alloc];
        let right: *mut AnyObject = msg_send![right, initWithPrimaryAction: action(crate::settings::tr("拷贝", "Copy"), &copied)];
        let _: () = msg_send![item, setLeftBarButtonItem: left];
        let _: () = msg_send![item, setRightBarButtonItem: right];
        let _: () = msg_send![left, release];
        let _: () = msg_send![right, release];

        let none: Option<&block2::Block<dyn Fn()>> = None;
        let _: () = msg_send![host, presentViewController: nav, animated: true, completion: none];
        let _: () = msg_send![text, release];
        let _: () = msg_send![page, release];
        let _: () = msg_send![nav, release];
        true
    }
}

/// 一份运行时文件的整页卡片：顶上一段斜体的「关于这个文件」，下面是排好版的正文（空的写 `empty`）。
/// 右上角的笔就地切到原文（等宽字，整份文件可改），笔变成勾；点勾交给 `save`、切回排好版的。改着的时候关掉也先存。
/// 「⋯」里搜索、拷贝全文、分享，给了 `clear` 的还有清空（先确认）。左上角往下的箭头收起。
pub struct File { pub title: String, pub about: String, pub text: String, pub empty: String, pub save: Rc<dyn Fn(String)>, pub clear: Option<(String, Rc<dyn Fn() -> String>)> }

pub fn file(f: File) -> bool {
    unsafe {
        let host = super::super::files::root_controller();
        if host.is_null() { return false; }
        let presented: *mut AnyObject = msg_send![host, presentedViewController];
        if !presented.is_null() { return false; }
        let tr = crate::settings::tr;
        let current = Rc::new(RefCell::new(f.text.clone()));
        let (about, empty) = (Rc::new(f.about), Rc::new(f.empty));

        let text: *mut AnyObject = msg_send![class!(UITextView), new];
        let _: () = msg_send![text, setEditable: false];
        let _: () = msg_send![text, setTextContainerInset: Insets { top: 18., left: 16., bottom: 40., right: 16. }];
        let _: () = msg_send![text, setAlwaysBounceVertical: true];
        let background: *mut AnyObject = msg_send![class!(UIColor), systemBackgroundColor];
        let _: () = msg_send![text, setBackgroundColor: background];
        let find: bool = msg_send![text, respondsToSelector: objc2::sel!(setFindInteractionEnabled:)];
        if find { let _: () = msg_send![text, setFindInteractionEnabled: true]; }
        let fill = { let (about, empty) = (about.clone(), empty.clone()); move |body: &str| render(text, &about, body, &empty) };
        fill(&f.text);

        let page: *mut AnyObject = msg_send![class!(UIViewController), new];
        let _: () = msg_send![page, setView: text];
        let _: () = msg_send![page, setTitle: ns_string(&f.title)];
        let nav: *mut AnyObject = msg_send![class!(UINavigationController), alloc];
        let nav: *mut AnyObject = msg_send![nav, initWithRootViewController: page];
        let _: () = msg_send![nav, setOverrideUserInterfaceStyle: if crate::theme::dark() { 2isize } else { 1isize }];

        let none = std::ptr::null_mut::<AnyObject>();
        let action = |title: &str, symbol: &str, attributes: usize, run: Box<dyn Fn()>| -> *mut AnyObject {
            let handler = block2::RcBlock::new(move |_: *mut AnyObject| run());
            let image: *mut AnyObject = if symbol.is_empty() { none } else { msg_send![class!(UIImage), systemImageNamed: ns_string(symbol)] };
            let a: *mut AnyObject = msg_send![class!(UIAction), actionWithTitle: ns_string(title), image: image, identifier: none, handler: &*handler];
            if attributes != 0 { let _: () = msg_send![a, setAttributes: attributes]; }
            a
        };
        let item: *mut AnyObject = msg_send![page, navigationItem];
        // 改原文 ↔ 看排好版的：`editing` 记着在哪边，`pen` 是右上角那颗（建好后才有）。
        let editing = Rc::new(std::cell::Cell::new(false));
        let pen = Rc::new(std::cell::Cell::new(std::ptr::null_mut::<AnyObject>()));
        let switch: Rc<dyn Fn(bool)> = { let (editing, pen, current, save, fill) = (editing.clone(), pen.clone(), current.clone(), f.save.clone(), fill.clone()); Rc::new(move |on: bool| {
            if editing.get() == on { return; }
            editing.set(on);
            if on {
                let font: *mut AnyObject = msg_send![class!(UIFont), monospacedSystemFontOfSize: 15f64, weight: 0f64];
                let ink: *mut AnyObject = msg_send![class!(UIColor), labelColor];
                let _: () = msg_send![text, setText: ns_string(&current.borrow())];
                let _: () = msg_send![text, setFont: font];
                let _: () = msg_send![text, setTextColor: ink];
                let _: () = msg_send![text, setEditable: true];
                let _: bool = msg_send![text, becomeFirstResponder];
            } else {
                let s: *mut AnyObject = msg_send![text, text];
                let chars: *const std::ffi::c_char = if s.is_null() { std::ptr::null() } else { msg_send![s, UTF8String] };
                let t = if chars.is_null() { String::new() } else { CStr::from_ptr(chars).to_string_lossy().into_owned() };
                let _: bool = msg_send![text, resignFirstResponder];
                let _: () = msg_send![text, setEditable: false];
                if t != *current.borrow() { *current.borrow_mut() = t.clone(); save(t.clone()); }
                fill(&t);
            }
            // 改着时不能往下一划就关掉（关掉的按钮照样先存）。
            let _: () = msg_send![nav, setModalInPresentation: on];
            let b = pen.get();
            if !b.is_null() {
                let image: *mut AnyObject = msg_send![class!(UIImage), systemImageNamed: ns_string(if on { "checkmark" } else { "square.and.pencil" })];
                let _: () = msg_send![b, setImage: image];
                // 2 = UIBarButtonItemStyleProminent（iOS 26：填色的勾），0 = Plain
                let _: () = msg_send![b, setStyle: if on { 2isize } else { 0isize }];
            }
        }) };
        // 原文里的字要原样留着：弯引号、破折号、自动更正、首字母大写都关掉（同 `edit_from`）。
        let set: unsafe extern "C" fn(*mut AnyObject, objc2::runtime::Sel, isize) = std::mem::transmute(objc2::ffi::objc_msgSend as *const ());
        set(text, objc2::sel!(setAutocapitalizationType:), 0);
        set(text, objc2::sel!(setAutocorrectionType:), 1);
        set(text, objc2::sel!(setSpellCheckingType:), 1);
        set(text, objc2::sel!(setSmartQuotesType:), 1);
        set(text, objc2::sel!(setSmartDashesType:), 1);
        set(text, objc2::sel!(setSmartInsertDeleteType:), 1);
        let _: () = msg_send![text, setKeyboardDismissMode: 2isize];
        let close = { let switch = switch.clone(); action("", "chevron.down", 0, Box::new(move || {
            switch(false);
            let n: Option<&block2::Block<dyn Fn()>> = None;
            let _: () = msg_send![nav, dismissViewControllerAnimated: true, completion: n];
        })) };
        let left: *mut AnyObject = msg_send![class!(UIBarButtonItem), alloc];
        let left: *mut AnyObject = msg_send![left, initWithPrimaryAction: close];
        let _: () = msg_send![item, setLeftBarButtonItem: left];
        let _: () = msg_send![left, release];

        let edit = { let (switch, editing) = (switch.clone(), editing.clone()); action("", "square.and.pencil", 0, Box::new(move || switch(!editing.get()))) };
        let mut entries = vec![];
        if find { entries.push(action(tr("搜索", "Find"), "magnifyingglass", 0, Box::new(move || {
            let finder: *mut AnyObject = msg_send![text, findInteraction];
            if !finder.is_null() { let _: () = msg_send![finder, presentFindNavigatorShowingReplace: false]; }
        }))); }
        { let current = current.clone(); entries.push(action(tr("拷贝全文", "Copy All"), "doc.on.doc", 0, Box::new(move || {
            let board: *mut AnyObject = msg_send![class!(UIPasteboard), generalPasteboard];
            let _: () = msg_send![board, setString: ns_string(&current.borrow())];
            super::super::glass::selection_haptic();
        }))); }
        { let current = current.clone(); entries.push(action(tr("分享", "Share"), "square.and.arrow.up", 0, Box::new(move || {
            let items: *mut AnyObject = msg_send![class!(NSMutableArray), array];
            let _: () = msg_send![items, addObject: ns_string(&current.borrow())];
            let share: *mut AnyObject = msg_send![class!(UIActivityViewController), alloc];
            let share: *mut AnyObject = msg_send![share, initWithActivityItems: items, applicationActivities: none];
            let pop: *mut AnyObject = msg_send![share, popoverPresentationController];
            if !pop.is_null() { let _: () = msg_send![pop, setSourceView: text]; }
            let n: Option<&block2::Block<dyn Fn()>> = None;
            let _: () = msg_send![nav, presentViewController: share, animated: true, completion: n];
            let _: () = msg_send![share, release];
        }))); }
        let mut groups = vec![entries];
        if let Some((label, clear)) = f.clear {
            let (current, fill) = (current.clone(), fill.clone());
            let ask = label.clone();
            // 2 = UIMenuElementAttributesDestructive
            let (editing, text_view) = (editing.clone(), text as usize);
            groups.push(vec![action(&label, "trash", 2, Box::new(move || {
                let (current, fill, clear, editing) = (current.clone(), fill.clone(), clear.clone(), editing.clone());
                confirm_from(nav, &ask, "", &ask, move || {
                    let t = clear();
                    // 改着原文时清空：留在原文里，换成清空后的。
                    if editing.get() { let _: () = msg_send![text_view as *mut AnyObject, setText: ns_string(&t)]; } else { fill(&t); }
                    *current.borrow_mut() = t;
                });
            }))]);
        }
        let menus: *mut AnyObject = msg_send![class!(NSMutableArray), array];
        for g in groups {
            let kids: *mut AnyObject = msg_send![class!(NSMutableArray), array];
            for a in g { let _: () = msg_send![kids, addObject: a]; }
            // 1 = UIMenuOptionsDisplayInline
            let m: *mut AnyObject = msg_send![class!(UIMenu), menuWithTitle: ns_string(""), image: none, identifier: none, options: 1usize, children: kids];
            let _: () = msg_send![menus, addObject: m];
        }
        let menu: *mut AnyObject = msg_send![class!(UIMenu), menuWithTitle: ns_string(""), children: menus];
        let dots: *mut AnyObject = msg_send![class!(UIImage), systemImageNamed: ns_string("ellipsis")];
        let more: *mut AnyObject = msg_send![class!(UIBarButtonItem), alloc];
        let more: *mut AnyObject = msg_send![more, initWithImage: dots, menu: menu];
        let edit_item: *mut AnyObject = msg_send![class!(UIBarButtonItem), alloc];
        let edit_item: *mut AnyObject = msg_send![edit_item, initWithPrimaryAction: edit];
        pen.set(edit_item);
        let rights: *mut AnyObject = msg_send![class!(NSMutableArray), array];
        // 从右往左：⋯、笔。
        let _: () = msg_send![rights, addObject: more];
        let _: () = msg_send![rights, addObject: edit_item];
        let _: () = msg_send![item, setRightBarButtonItems: rights];
        let _: () = msg_send![more, release];
        let _: () = msg_send![edit_item, release];

        let n: Option<&block2::Block<dyn Fn()>> = None;
        let _: () = msg_send![host, presentViewController: nav, animated: true, completion: n];
        let _: () = msg_send![text, release];
        let _: () = msg_send![page, release];
        let _: () = msg_send![nav, release];
        true
    }
}

/// 上面正弹着系统的卡片（阅读、编辑、确认框）：底下的页面看不见，动效先停。
pub fn covered() -> bool {
    unsafe {
        let host = super::super::files::root_controller();
        if host.is_null() { return false; }
        let p: *mut AnyObject = msg_send![host, presentedViewController];
        !p.is_null()
    }
}

/// 系统的确认框（红色的确定），点了确定才 `ok`。从最上面那张弹出。
pub fn confirm(title: &str, body: &str, action: &str, ok: impl Fn() + 'static) -> bool {
    unsafe {
        let mut host = super::super::files::root_controller();
        if host.is_null() { return false; }
        loop { let p: *mut AnyObject = msg_send![host, presentedViewController]; if p.is_null() { break; } host = p; }
        confirm_from(host, title, body, action, ok)
    }
}
fn confirm_from(host: *mut AnyObject, title: &str, body: &str, action: &str, ok: impl Fn() + 'static) -> bool {
    unsafe {
        let message = if body.is_empty() { std::ptr::null_mut() } else { ns_string(body) };
        // 1 = UIAlertControllerStyleAlert
        let alert: *mut AnyObject = msg_send![class!(UIAlertController), alertControllerWithTitle: ns_string(title), message: message, preferredStyle: 1isize];
        let yes = block2::RcBlock::new(move |_: *mut AnyObject| ok());
        let no = block2::RcBlock::new(|_: *mut AnyObject| {});
        // 1 = UIAlertActionStyleCancel，2 = Destructive
        let cancel: *mut AnyObject = msg_send![class!(UIAlertAction), actionWithTitle: ns_string(crate::settings::tr("取消", "Cancel")), style: 1isize, handler: &*no];
        let go: *mut AnyObject = msg_send![class!(UIAlertAction), actionWithTitle: ns_string(action), style: 2isize, handler: &*yes];
        let _: () = msg_send![alert, addAction: cancel];
        let _: () = msg_send![alert, addAction: go];
        let n: Option<&block2::Block<dyn Fn()>> = None;
        let _: () = msg_send![host, presentViewController: alert, animated: true, completion: n];
        true
    }
}

/// 简单的 Markdown 排版：`#` 标题、`-` / `*` 列表、`>` 引用、代码块，`**粗体**` 照粗体排；`about` 斜体灰字在最前。
unsafe fn render(text: *mut AnyObject, about: &str, body: &str, empty: &str) {
    unsafe {
        let font = |size: f64, weight: f64| -> *mut AnyObject { msg_send![class!(UIFont), systemFontOfSize: size, weight: weight] };
        // 中文字体没有斜体：说明那段用斜切过的系统字（字形矩阵里切 12°），中英文一起斜。
        let italic: *mut AnyObject = {
            let base: *mut AnyObject = msg_send![class!(UIFont), systemFontOfSize: 15f64];
            let d: *mut AnyObject = msg_send![base, fontDescriptor];
            let d: *mut AnyObject = msg_send![d, fontDescriptorWithMatrix: Affine { a: 1., b: 0., c: 0.21, d: 1., tx: 0., ty: 0. }];
            msg_send![class!(UIFont), fontWithDescriptor: d, size: 15f64]
        };
        let mono: *mut AnyObject = msg_send![class!(UIFont), monospacedSystemFontOfSize: 15f64, weight: 0f64];
        let ink: *mut AnyObject = msg_send![class!(UIColor), labelColor];
        let grey: *mut AnyObject = msg_send![class!(UIColor), secondaryLabelColor];
        let faint: *mut AnyObject = msg_send![class!(UIColor), tertiaryLabelColor];
        let all: *mut AnyObject = msg_send![class!(NSMutableAttributedString), new];
        let append = |s: &str, font: *mut AnyObject, color: *mut AnyObject, before: f64| {
            let style: *mut AnyObject = msg_send![class!(NSMutableParagraphStyle), new];
            let _: () = msg_send![style, setLineSpacing: 4f64];
            let _: () = msg_send![style, setParagraphSpacingBefore: before];
            let attrs: *mut AnyObject = msg_send![class!(NSMutableDictionary), dictionary];
            let _: () = msg_send![attrs, setObject: font, forKey: ns_string("NSFont")];
            let _: () = msg_send![attrs, setObject: color, forKey: ns_string("NSColor")];
            let _: () = msg_send![attrs, setObject: style, forKey: ns_string("NSParagraphStyle")];
            let piece: *mut AnyObject = msg_send![class!(NSAttributedString), alloc];
            let piece: *mut AnyObject = msg_send![piece, initWithString: ns_string(s), attributes: attrs];
            let _: () = msg_send![all, appendAttributedString: piece];
            let _: () = msg_send![piece, release];
            let _: () = msg_send![style, release];
        };
        append(&format!("{}\n", about.trim()), italic, grey, 0.);
        if fdl_ai::files::blank(body) { append(&format!("\n{}", empty.trim()), font(17., 0.), faint, 6.); }
        let mut code = false;
        for raw in body.trim().lines() {
            let line = raw.trim_end();
            if line.trim_start().starts_with("```") { code = !code; continue; }
            if code { append(&format!("\n{line}"), mono, ink, 0.); continue; }
            let t = line.trim_start();
            let level = t.chars().take_while(|c| *c == '#').count();
            // 一行里 `**` 隔开的几段轮流是常规、粗体。
            let runs = |s: &str, color: *mut AnyObject, before: f64, lead: &str| {
                let s = s.replace("__", "**");
                for (i, part) in format!("\n{lead}{s}").split("**").enumerate() {
                    if !part.is_empty() { append(part, font(17., if i % 2 == 1 { 0.3 } else { 0. }), color, before); }
                }
            };
            if level > 0 && t[level..].starts_with(' ') {
                let size = match level { 1 => 22., 2 => 19., _ => 17. };
                append(&format!("\n{}", t[level..].trim().replace("**", "")), font(size, 0.4), ink, if level == 1 { 18. } else { 12. });
            } else if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
                runs(rest, ink, 2., "•  ");
            } else if let Some(rest) = t.strip_prefix("> ") {
                runs(rest, grey, 4., "");
            } else if t.is_empty() {
                continue;
            } else {
                runs(t, ink, 6., "");
            }
        }
        let _: () = msg_send![text, setAttributedText: all];
        let _: () = msg_send![all, release];
    }
}
