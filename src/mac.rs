//! Pegamento con AppKit que winit no expone.

use objc2::ffi::class_addMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{
    NSApplication,    NSColor, NSPasteboard, NSPasteboardTypeString, NSView, NSWindow, NSWindowButton, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSString, NSUserDefaults};
use objc2_quartz_core::{CAMetalLayer, kCAGravityTopLeft};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::theme;

fn view(w: &Window) -> Retained<NSView> {
    let _main = MainThreadMarker::new().expect("hilo principal");
    let RawWindowHandle::AppKit(h) = w.window_handle().expect("ventana").as_raw() else { unreachable!() };
    // winit garantiza una NSView válida mientras exista la ventana.
    unsafe { Retained::retain(h.ns_view.as_ptr().cast()) }.expect("NSView")
}

fn ns_window(w: &Window) -> Option<Retained<NSWindow>> {
    view(w).window()
}

/// Pone `layer` como contenido de la ventana, en lugar de la que hubiera.
pub fn set_layer(w: &Window, layer: &CAMetalLayer) {
    let v = view(w);
    layer.setContentsScale(w.scale_factor());
    layer.setContentsGravity(unsafe { kCAGravityTopLeft });
    v.setLayer(Some(layer));
    v.setWantsLayer(true);
}

pub fn attach(w: &Window, layer: &CAMetalLayer) {
    set_layer(w, layer);
    if let Some(win) = ns_window(w) {
        let c = theme::BG.map(|v| v as f64 / 255.0);
        win.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(c[0], c[1], c[2], 1.0)));
        // Arrastramos la ventana a mano: así las pestañas reciben los clics.
        win.setMovable(false);
    }
}

/// Centra los botones de semáforo en la barra de pestañas (`bar` en puntos).
/// AppKit los recoloca al cambiar el título o el tamaño, así que se llama en
/// cada frame; si ya están en su sitio no hace nada.
pub fn place_buttons(w: &Window, bar: f64) {
    let Some(win) = ns_window(w) else { return };
    if win.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    let kinds = [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton];
    for (i, k) in kinds.into_iter().enumerate() {
        let Some(b) = win.standardWindowButton(k) else { return };
        let Some(title) = (unsafe { b.superview() }) else { return };
        if i == 0 && let Some(container) = unsafe { title.superview() } {
            let mut f = container.frame();
            f.origin.y = win.frame().size.height - bar;
            f.size.height = bar;
            if container.frame() != f {
                container.setFrame(f);
            }
        }
        let f = b.frame();
        let want = NSPoint::new(14.0 + 20.0 * i as f64, (bar - f.size.height) / 2.0);
        if f.origin != want {
            b.setFrameOrigin(want);
        }
    }
}

/// Doble clic en la barra: ampliar, como cualquier ventana de macOS.
pub fn zoom(w: &Window) {
    if let Some(win) = ns_window(w) {
        win.performZoom(None);
    }
}

pub fn clipboard() -> Option<String> {
    let pb = NSPasteboard::generalPasteboard();
    pb.stringForType(unsafe { NSPasteboardTypeString }).map(|s| s.to_string())
}

pub fn set_clipboard(s: &str) {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    pb.setString_forType(&NSString::from_str(s), unsafe { NSPasteboardTypeString });
}

/// Mantener pulsada una tecla la repite, en vez de abrir el menú de acentos.
pub fn enable_key_repeat() {
    let key = NSString::from_str("ApplePressAndHoldEnabled");
    NSUserDefaults::standardUserDefaults().setBool_forKey(false, &key);
}

static ON_QUIT: std::sync::OnceLock<Box<dyn Fn() -> bool + Send + Sync>> = std::sync::OnceLock::new();

/// Consulta a `allow` antes de salir por ⌘Q, el menú, el Dock o al cerrar sesión.
/// winit no expone `applicationShouldTerminate:`, así que se añade a su delegado.
pub fn on_quit(allow: impl Fn() -> bool + Send + Sync + 'static) {
    extern "C-unwind" fn should_terminate(_: *mut AnyObject, _: Sel, _: *mut AnyObject) -> usize {
        // NSTerminateNow = 1, NSTerminateCancel = 0.
        ON_QUIT.get().is_none_or(|f| f()) as usize
    }
    let _ = ON_QUIT.set(Box::new(allow));
    let app = NSApplication::sharedApplication(MainThreadMarker::new().expect("hilo principal"));
    let Some(delegate) = app.delegate() else { return };
    let object: &AnyObject = (*delegate).as_ref();
    let class: *const AnyClass = object.class();
    unsafe {
        let imp: Imp = std::mem::transmute::<extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize, Imp>(should_terminate);
        // Devuelve NSUInteger (Q); recibe self (@), _cmd (:) y el remitente (@).
        class_addMethod(class.cast_mut(), sel!(applicationShouldTerminate:), imp, c"Q@:@".as_ptr());
    }
    // AppKit mira qué métodos tiene el delegado al asignarlo.
    app.setDelegate(None);
    app.setDelegate(Some(&delegate));
}
