//! The macOS menu-bar icon: an `NSStatusItem` with the app icon, the headline
//! quota as its title, and a menu of Show Orbit / New task / Quit.
//!
//! A primary click asks for the usage panel ([`TrayEvent::TogglePanel`],
//! carrying the item's frame so the panel hangs under it); a secondary click
//! (right button, or Control-click) opens the menu. Each pushes a
//! [`TrayEvent`] and never touches GPUI itself.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::AnyThread;
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSCellImagePosition, NSEventMask, NSEventModifierFlags, NSEventType, NSFont,
    NSFontWeightMedium, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusBarButton, NSStatusItem,
    NSVariableStatusItemLength, NSView,
};
use objc2_foundation::{NSCopying, NSData, NSNumber, NSRect, NSSize, NSString};

use super::{push, PanelAnchor, TrayEvent, TrayLabels};

define_class!(
    // SAFETY: `NSObject` has no subclassing requirements, the class holds no
    // ivars, and AppKit sends menu actions on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbitTrayTarget"]
    struct Target;

    impl Target {
        #[unsafe(method(showOrbit:))]
        fn show_orbit(&self, _sender: Option<&AnyObject>) {
            push(TrayEvent::Show);
        }

        #[unsafe(method(newTask:))]
        fn new_task(&self, _sender: Option<&AnyObject>) {
            push(TrayEvent::NewTask);
        }

        #[unsafe(method(quitOrbit:))]
        fn quit_orbit(&self, _sender: Option<&AnyObject>) {
            push(TrayEvent::Quit);
        }

        #[unsafe(method(statusItemClicked:))]
        fn status_item_clicked(&self, _sender: Option<&AnyObject>) {
            clicked();
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: `NSObject`'s `init` has no requirements; the object was
        // just allocated with this class and its (empty) ivars.
        unsafe { msg_send![super(this), init] }
    }
}

/// The live icon. The menu items hold their target weakly, so the target is
/// kept here for as long as the icon is up.
struct Icon {
    item: Retained<NSStatusItem>,
    _target: Retained<Target>,
    labels: TrayLabels,
    /// The menu a secondary click opens. Not set on the item: an item with a
    /// menu opens it on every click and never sends its action.
    menu: Retained<NSMenu>,
    /// The title beside the icon, so an unchanged headline costs no AppKit call.
    title: Option<String>,
    /// The whole percent the dial was last drawn at (`None`: the plain mark),
    /// so the image is rebuilt only when it would look different.
    gauge: Option<u8>,
}

thread_local! {
    static ICON: RefCell<Option<Icon>> = const { RefCell::new(None) };
}

pub(super) fn icon_up() -> bool {
    ICON.with(|icon| icon.borrow().is_some())
}

pub(super) fn set_icon(labels: Option<&TrayLabels>) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return icon_up();
    };
    ICON.with(|slot| {
        let mut slot = slot.borrow_mut();
        match labels {
            None => {
                if let Some(icon) = slot.take() {
                    NSStatusBar::systemStatusBar().removeStatusItem(&icon.item);
                }
                false
            }
            Some(labels) => {
                if slot.as_ref().is_some_and(|icon| &icon.labels == labels) {
                    return true;
                }
                if let Some(icon) = slot.as_mut() {
                    // Same icon, new language: rebuild only the menu.
                    icon.menu = menu(labels, &icon._target, mtm);
                    set_tooltip(&icon.item, &labels.tooltip, mtm);
                    icon.labels = labels.clone();
                    return true;
                }
                *slot = Some(create(labels, mtm));
                true
            }
        }
    })
}

fn create(labels: &TrayLabels, mtm: MainThreadMarker) -> Icon {
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(button) = item.button(mtm) {
        match template_image().or_else(|| app_icon(mtm)) {
            Some(image) => button.setImage(Some(&image)),
            None => button.setTitle(&NSString::from_str("Orbit")),
        }
    }
    set_tooltip(&item, &labels.tooltip, mtm);
    let target = Target::new(mtm);
    if let Some(button) = item.button(mtm) {
        // SAFETY: `statusItemClicked:` is a method `Target` implements with
        // the `(sender)` signature a control action is sent with, and the
        // target outlives the button (both live in `ICON`).
        unsafe {
            button.setTarget(Some(&target));
            button.setAction(Some(sel!(statusItemClicked:)));
        }
        // Act on release of either button, so a right click reaches the
        // action too and can open the menu.
        button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
    }
    let menu = menu(labels, &target, mtm);
    Icon {
        item,
        _target: target,
        labels: labels.clone(),
        menu,
        title: None,
        gauge: None,
    }
}

/// The status item was clicked: a secondary click opens the menu, a primary
/// one asks for the usage panel.
fn clicked() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let secondary = NSApplication::sharedApplication(mtm)
        .currentEvent()
        .is_some_and(|event| {
            event.r#type() == NSEventType::RightMouseUp
                || event
                    .modifierFlags()
                    .contains(NSEventModifierFlags::Control)
        });
    // Clone out of the slot: the menu runs a nested tracking loop, and its
    // items' actions must not find `ICON` borrowed.
    let Some((item, menu)) = ICON.with(|icon| {
        icon.borrow()
            .as_ref()
            .map(|icon| (icon.item.clone(), icon.menu.clone()))
    }) else {
        return;
    };
    let Some(button) = item.button(mtm) else {
        return;
    };
    if secondary {
        // The supported way to drop a status item's menu on demand: set it,
        // click the button so AppKit opens it in place (highlight included),
        // and take it off again so the next primary click reaches us.
        item.setMenu(Some(&menu));
        // SAFETY: `performClick:` takes an optional sender; none is needed.
        unsafe { button.performClick(None) };
        item.setMenu(None);
    } else {
        push(TrayEvent::TogglePanel(anchor(&button)));
    }
}

/// The button's frame relative to the top-left of its display, and that
/// display's id, for hanging the panel under it.
fn anchor(button: &NSStatusBarButton) -> Option<PanelAnchor> {
    let view: &NSView = button;
    let window = view.window()?;
    let screen = window.screen()?;
    // The button fills the status item's own window, so that window's frame
    // is the item's frame in screen space (bottom-left origin).
    let frame: NSRect = window.frame();
    let screen_frame: NSRect = screen.frame();
    let number = screen
        .deviceDescription()
        .objectForKey(&NSString::from_str("NSScreenNumber"))?
        .downcast::<NSNumber>()
        .ok()?;
    let screen_top = screen_frame.origin.y + screen_frame.size.height;
    Some(PanelAnchor {
        display: number.unsignedIntValue(),
        x: (frame.origin.x - screen_frame.origin.x) as f32,
        width: frame.size.width as f32,
        bottom: (screen_top - frame.origin.y) as f32,
    })
}

/// Put `text` beside the icon (none for `None`), and draw the icon as a dial
/// filled to `fraction` (the plain Orbit mark for `None`).
pub(super) fn set_status(text: Option<&str>, fraction: Option<f32>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    ICON.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(icon) = slot.as_mut() else {
            return;
        };
        let Some(button) = icon.item.button(mtm) else {
            return;
        };
        let gauge = fraction.map(|f| (f.clamp(0., 1.) * 100.).round() as u8);
        if icon.gauge != gauge {
            let image = match gauge {
                Some(percent) => dial_image(f32::from(percent) / 100.),
                None => template_image(),
            };
            if let Some(image) = image {
                button.setImage(Some(&image));
                icon.gauge = gauge;
            }
        }
        if icon.title.as_deref() == text {
            return;
        }
        icon.title = text.map(str::to_string);
        // Digits of one width, so `9%` → `10%` grows the item by one digit
        // and the icon beside it never shuffles as the reading ticks.
        let font = NSFont::monospacedDigitSystemFontOfSize_weight(
            NSFont::systemFontSize(),
            // SAFETY: an AppKit constant, read-only and always initialised.
            unsafe { NSFontWeightMedium },
        );
        button.setFont(Some(&font));
        button.setTitle(&NSString::from_str(text.unwrap_or("")));
        button.setImagePosition(if text.is_some() {
            NSCellImagePosition::ImageLeading
        } else {
            NSCellImagePosition::ImageOnly
        });
    });
}

/// The status item's dial (`menubar::dial_icon_alpha`) as a template image:
/// alpha only, painted by macOS in the menu bar's own ink like the mark.
fn dial_image(fraction: f32) -> Option<Retained<NSImage>> {
    let side = (ICON_PT * 4.) as usize;
    let alpha = crate::menubar::dial_icon_alpha(fraction, side);
    let pixels: Vec<u8> = alpha.iter().flat_map(|&a| [0, 0, 0, a]).collect();
    let rgba = image::RgbaImage::from_raw(side as u32, side as u32, pixels)?;
    let mut png = std::io::Cursor::new(Vec::new());
    rgba.write_to(&mut png, image::ImageFormat::Png).ok()?;
    let data = NSData::with_bytes(png.get_ref());
    let image = NSImage::initWithData(NSImage::alloc(), &data)?;
    image.setSize(NSSize::new(ICON_PT, ICON_PT));
    image.setTemplate(true);
    Some(image)
}

/// Give a panel window `height` points of content with its top edge where it
/// is. GPUI's own resize keeps the bottom edge, as `setContentSize:` does.
pub(super) fn fit_panel_height(window: &gpui::Window, height: f32) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: GPUI's AppKit handle points at the window's live content view,
    // which stays alive while `window` is borrowed; `NSView` is its class.
    let view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let Some(native) = view.window() else {
        return;
    };
    let mut frame = native.frame();
    let height = f64::from(height);
    if (frame.size.height - height).abs() < 0.5 {
        return;
    }
    let top = frame.origin.y + frame.size.height;
    frame.size.height = height;
    frame.origin.y = top - height;
    native.setFrame_display(frame, true);
}

/// The menu-bar mark: the app icon's rounded square with "OP" cut out, as an
/// alpha-only template. macOS paints a template in the menu bar's own ink —
/// white on a dark bar, dark on a light one, dimmed while the app is inactive
/// — the way every system icon there is drawn, so it never reads as a black
/// blob on a dark bar.
const TEMPLATE_PNG: &[u8] = include_bytes!("../../assets/tray-template.png");

/// Menu-bar icons are 18pt; the PNG carries 4× the pixels for Retina.
const ICON_PT: f64 = 18.;

fn template_image() -> Option<Retained<NSImage>> {
    let data = NSData::with_bytes(TEMPLATE_PNG);
    let image = NSImage::initWithData(NSImage::alloc(), &data)?;
    image.setSize(NSSize::new(ICON_PT, ICON_PT));
    image.setTemplate(true);
    Some(image)
}

/// Fallback when the template cannot be decoded: the full-colour app icon,
/// copied so resizing it cannot touch the Dock's.
fn app_icon(mtm: MainThreadMarker) -> Option<Retained<NSImage>> {
    let image = NSApplication::sharedApplication(mtm).applicationIconImage()?;
    let image = image.copy();
    image.setSize(NSSize::new(ICON_PT, ICON_PT));
    Some(image)
}

fn set_tooltip(item: &NSStatusItem, tooltip: &str, mtm: MainThreadMarker) {
    if let Some(button) = item.button(mtm) {
        button.setToolTip(Some(&NSString::from_str(tooltip)));
    }
}

fn menu(labels: &TrayLabels, target: &Target, mtm: MainThreadMarker) -> Retained<NSMenu> {
    let menu = NSMenu::new(mtm);
    let entries = [
        (labels.show.as_str(), sel!(showOrbit:)),
        (labels.new_task.as_str(), sel!(newTask:)),
    ];
    for (title, action) in entries {
        menu.addItem(&menu_item(title, action, target, mtm));
    }
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&menu_item(&labels.quit, sel!(quitOrbit:), target, mtm));
    menu
}

fn menu_item(
    title: &str,
    action: objc2::runtime::Sel,
    target: &Target,
    mtm: MainThreadMarker,
) -> Retained<NSMenuItem> {
    // SAFETY: `action` names a method `Target` implements with the
    // `(sender)` signature AppKit calls menu actions with, and the target
    // outlives the item (it is kept in `ICON` with the status item).
    unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(""),
        );
        item.setTarget(Some(target));
        item
    }
}
