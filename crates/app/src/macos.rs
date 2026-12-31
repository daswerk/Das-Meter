//! What winit doesn't cover on macOS: the display's usable area, whether a
//! window joins fullscreen apps' Spaces, and files Finder opens with the app.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};

use dasmeter_core::{Display, Fingerprint, Rect, Screen};
use objc2::runtime::{AnyClass, AnyObject, ProtocolObject, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventModifierFlags,
    NSFloatingWindowLevel, NSNormalWindowLevel, NSScreen, NSView, NSWindow,
    NSWindowCollectionBehavior,
};
use objc2_foundation::{NSArray, NSRect, NSURL};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

// CoreGraphics' display queries: which monitor each display is (its EDID
// vendor, model and serial) and where it sits, in the same top-left-origin
// logical coordinates winit uses.
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayBounds(display: u32) -> NSRect;
    fn CGDisplayVendorNumber(display: u32) -> u32;
    fn CGDisplayModelNumber(display: u32) -> u32;
    fn CGDisplaySerialNumber(display: u32) -> u32;
    fn CGDisplayIsMain(display: u32) -> u32;
}

/// A CoreGraphics display's bounds and fingerprint.
struct CgDisplay {
    bounds: Rect,
    fingerprint: Fingerprint,
    main: bool,
}

fn cg_displays() -> Vec<CgDisplay> {
    let mut ids = [0u32; 16];
    let mut count = 0u32;
    // SAFETY: the buffer holds `ids.len()` entries and `count` is written
    // with how many were filled; the functions below only read a display ID.
    unsafe {
        if CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) != 0 {
            return Vec::new();
        }
        ids[..count as usize]
            .iter()
            .map(|&id| {
                let b = CGDisplayBounds(id);
                CgDisplay {
                    bounds: Rect {
                        x: b.origin.x as f32,
                        y: b.origin.y as f32,
                        width: b.size.width as f32,
                        height: b.size.height as f32,
                    },
                    fingerprint: Fingerprint {
                        vendor: CGDisplayVendorNumber(id),
                        model: CGDisplayModelNumber(id),
                        serial: CGDisplaySerialNumber(id),
                    },
                    main: CGDisplayIsMain(id) != 0,
                }
            })
            .collect()
    }
}

/// Every display: its whole and usable area (without the menu bar and Dock)
/// in logical pixels from the main display's top-left, which monitor it is,
/// its name, and whether it's the main one.
pub fn screens() -> Vec<Screen> {
    let Some(mtm) = MainThreadMarker::new() else {
        return Vec::new();
    };
    let ns_screens = NSScreen::screens(mtm);
    // Cocoa measures up from the bottom-left of the first screen.
    let Some(first) = ns_screens.firstObject() else {
        return Vec::new();
    };
    let height = first.frame().size.height;
    let flip = |r: NSRect| Rect {
        x: r.origin.x as f32,
        y: (height - (r.origin.y + r.size.height)) as f32,
        width: r.size.width as f32,
        height: r.size.height as f32,
    };
    let cg = cg_displays();
    ns_screens
        .iter()
        .map(|screen| {
            let frame = flip(screen.frame());
            // The same display in CoreGraphics: the one with the same bounds.
            let same = cg.iter().find(|d| {
                (d.bounds.x - frame.x).abs() < 1.0
                    && (d.bounds.y - frame.y).abs() < 1.0
                    && (d.bounds.width - frame.width).abs() < 1.0
            });
            Screen {
                display: Display {
                    frame,
                    usable: flip(screen.visibleFrame()),
                },
                fingerprint: same
                    .map(|d| d.fingerprint)
                    .filter(|f| f.vendor != 0 || f.model != 0),
                name: screen.localizedName().to_string(),
                main: same.map_or(frame.x == 0.0 && frame.y == 0.0, |d| d.main),
            }
        })
        .collect()
}

fn ns_window(window: &Window) -> Option<objc2::rc::Retained<NSWindow>> {
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    // SAFETY: winit's AppKit handle points at the window's content view, which
    // lives as long as `window`; this runs on the main thread.
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    view.window()
}

/// Whether ⌘ is down right now, whichever window or app has the focus.
pub fn command_held() -> bool {
    NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Command)
}

/// Where the pointer is in the window, in logical px from its content's top
/// left. winit doesn't tell while a file is being dragged in.
pub fn pointer_in(window: &Window) -> Option<[f32; 2]> {
    let ns_window = ns_window(window)?;
    let at = ns_window.mouseLocationOutsideOfEventStream();
    let height = ns_window.contentView()?.frame().size.height;
    Some([at.x as f32, (height - at.y) as f32])
}

/// Lets `window` show over fullscreen apps (on every Space, as a fullscreen
/// app's auxiliary window), or keeps it out of their Spaces. It only works
/// while the app has no Dock icon: see [`set_dock_icon`].
pub fn set_over_fullscreen(window: &Window, over: bool) {
    let Some(ns_window) = ns_window(window) else {
        return;
    };
    ns_window.setCollectionBehavior(if over {
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
    } else {
        NSWindowCollectionBehavior::Managed
    });
}

/// Puts `window` just above floating windows (a Bar or Window that floats
/// on top), so it can't end up behind them; or back at the normal level.
pub fn set_above_floating(window: &Window, above: bool) {
    let Some(ns_window) = ns_window(window) else {
        return;
    };
    ns_window.setLevel(if above {
        NSFloatingWindowLevel + 1
    } else {
        NSNormalWindowLevel
    });
}

/// Shows or hides the app's Dock icon. Since macOS 10.14 an app with a Dock
/// icon can't put windows over other apps' fullscreen windows, so the icon
/// goes while a window should show over them (as Electron does for
/// `visibleOnFullScreen`).
pub fn set_dock_icon(shown: bool) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let policy = if shown {
        NSApplicationActivationPolicy::Regular
    } else {
        NSApplicationActivationPolicy::Accessory
    };
    if app.activationPolicy() == policy {
        return;
    }
    app.setActivationPolicy(policy);
    // Changing the policy deactivates the app; stay in front.
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
}

/// Makes Das-Meter the active app (the menu bar icon's Show Das-Meter).
pub fn activate() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
}

/// Brings `windows` in front of the others at their level without giving
/// them the keyboard. Among themselves they stay in the order they're in.
pub fn order_front<'a>(windows: impl Iterator<Item = &'a Window>) {
    let mut windows: Vec<_> = windows.filter_map(ns_window).collect();
    windows.sort_by_key(|window| std::cmp::Reverse(window.orderedIndex()));
    for window in windows {
        window.orderFront(None);
    }
}

/// Where Finder's opened files go: the files, and how to wake the event loop.
type Opened = (mpsc::Sender<PathBuf>, Arc<dyn Fn() + Send + Sync>);
static OPENED: Mutex<Option<Opened>> = Mutex::new(None);

/// `-[NSApplicationDelegate application:openURLs:]`: a `.dasmeter-preset`
/// double-clicked in Finder (or dropped on the Dock icon), at launch or later.
unsafe extern "C-unwind" fn open_urls(
    _delegate: &AnyObject,
    _selector: Sel,
    _app: &AnyObject,
    urls: &NSArray<NSURL>,
) {
    let Ok(opened) = OPENED.lock() else { return };
    let Some((sender, wake)) = opened.as_ref() else {
        return;
    };
    for url in urls.iter() {
        if let Some(path) = url.path() {
            let _ = sender.send(PathBuf::from(path.to_string()));
        }
    }
    wake();
}

/// Makes Finder's "open this file" reach the app: winit's app delegate gets
/// `application:openURLs:` (winit 0.30 has no event for it). Call after the
/// event loop is built (which sets the delegate) and before it runs, so files
/// that launched the app arrive too.
pub fn receive_opened_files(wake: Arc<dyn Fn() + Send + Sync>) -> mpsc::Receiver<PathBuf> {
    let (sender, files) = mpsc::channel();
    if let Ok(mut opened) = OPENED.lock() {
        *opened = Some((sender, wake));
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return files;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(delegate) = app.delegate() else {
        return files;
    };
    let class: &AnyClass = AnyObject::class(ProtocolObject::as_ref(&*delegate));
    let imp: unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>) = open_urls;
    // SAFETY: the function matches the method's type encoding (void; self,
    // _cmd, NSApplication *, NSArray<NSURL *> *). Adding a method to a
    // registered class is allowed; if the class already has one, nothing changes.
    unsafe {
        objc2::ffi::class_addMethod(
            class as *const AnyClass as *mut AnyClass,
            sel!(application:openURLs:),
            std::mem::transmute::<
                unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>),
                objc2::runtime::Imp,
            >(imp),
            c"v@:@@".as_ptr(),
        );
    }
    // AppKit looks at what the delegate answers to when it's set: set it again.
    app.setDelegate(None);
    app.setDelegate(Some(&delegate));
    files
}

/// Whether macOS opens Das-Meter at login (System Settings ▸ General ▸
/// Login Items can change it too).
pub fn launch_at_login() -> bool {
    use objc2_service_management::{SMAppService, SMAppServiceStatus};
    // SAFETY: plain ServiceManagement calls on the app's own main app service.
    unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
}

/// Turns launch at login on or off. Only works for the app bundle.
pub fn set_launch_at_login(on: bool) -> Result<(), String> {
    use objc2_service_management::SMAppService;
    // SAFETY: as above.
    let result = unsafe {
        let service = SMAppService::mainAppService();
        if on {
            service.registerAndReturnError()
        } else {
            service.unregisterAndReturnError()
        }
    };
    result.map_err(|error| error.localizedDescription().to_string())
}
