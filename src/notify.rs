//! Notificaciones de macOS. Solo existen dentro de Brisa.app: sin paquete
//! (por ejemplo, con `cargo run`) el sistema las rechaza y no se hace nada.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSError, NSObject, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

static ON_CLICK: OnceLock<Box<dyn Fn(u64) + Send + Sync>> = OnceLock::new();

static ALLOWED: AtomicBool = AtomicBool::new(false);

/// ¿Ha dado permiso el usuario?
pub fn allowed() -> bool {
    ALLOWED.load(Ordering::Relaxed)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "BrisaNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn clicked(&self, _: &UNUserNotificationCenter, r: &UNNotificationResponse, done: &DynBlock<dyn Fn()>) {
            let id = r.notification().request().identifier().to_string();
            if let (Some(f), Ok(pane)) = (ON_CLICK.get(), id.parse()) {
                f(pane);
            }
            done.call(());
        }
    }
);

fn center() -> Option<Retained<UNUserNotificationCenter>> {
    if cfg!(feature = "selftest") {
        return None;
    }
    // Sin identificador de paquete, `currentNotificationCenter` lanza una excepción.
    NSBundle::mainBundle().bundleIdentifier()?;
    Some(UNUserNotificationCenter::currentNotificationCenter())
}

/// Pide permiso (macOS solo pregunta la primera vez). `click` recibe el panel.
pub fn start(click: impl Fn(u64) + Send + Sync + 'static) {
    let Some(c) = center() else { return };
    let _ = ON_CLICK.set(Box::new(click));
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
    c.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // El centro no retiene a su delegado, y este vive tanto como la app.
    std::mem::forget(delegate);
    let done = RcBlock::new(|ok: Bool, e: *mut NSError| {
        ALLOWED.store(ok.as_bool(), Ordering::Relaxed);
        if let Some(e) = unsafe { e.as_ref() }.filter(|_| !ok.as_bool()) {
            eprintln!("brisa: sin permiso para notificaciones: {}", e.localizedDescription());
        }
    });
    c.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &done);
}

/// Una por panel: la nueva sustituye a la anterior.
pub fn send(pane: u64, title: &str, body: &str) {
    let Some(c) = center() else { return };
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));
    let id = NSString::from_str(&pane.to_string());
    let r = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
    let done = RcBlock::new(|e: *mut NSError| {
        if let Some(e) = unsafe { e.as_ref() } {
            eprintln!("brisa: notificación rechazada: {}", e.localizedDescription());
        }
    });
    c.addNotificationRequest_withCompletionHandler(&r, Some(&done));
}

/// Ya se ha visto en la app: fuera del centro de notificaciones.
pub fn dismiss(pane: u64) {
    let Some(c) = center() else { return };
    c.removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&[NSString::from_str(&pane.to_string())]));
}
