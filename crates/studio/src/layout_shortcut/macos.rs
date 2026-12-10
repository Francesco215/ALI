use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::NSString;

use super::Status;

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

const HELPER: &str = "ALI Layout Shortcut.app";
const HELPER_ID: &str = "com.francesco215.ali.layout-shortcut";

fn service() -> Option<*mut AnyObject> {
    let exe = std::env::current_exe().ok()?;
    let contents = exe.parent()?.parent()?;
    if !contents.join("Library/LoginItems").join(HELPER).is_dir() {
        return None;
    }
    let identifier = NSString::from_str(HELPER_ID);
    // SAFETY: this is the documented SMAppService factory. The returned object
    // is autoreleased, and callers use it immediately within AppKit callbacks.
    let service: *mut AnyObject =
        unsafe { msg_send![class!(SMAppService), loginItemServiceWithIdentifier: &*identifier] };
    (!service.is_null()).then_some(service)
}

pub(super) fn status() -> Status {
    let Some(service) = service() else {
        return Status::Unavailable;
    };
    // SAFETY: service is a live SMAppService; its status is an NSUInteger.
    let status: usize = unsafe { msg_send![service, status] };
    match status {
        1 => Status::Enabled,
        2 => Status::Approval,
        0 => Status::Off,
        _ => Status::Unavailable,
    }
}

pub(super) fn hint() -> &'static str {
    "Control + Option + K"
}

pub(crate) fn open_settings() {
    // SAFETY: documented class method on macOS 13 and later.
    unsafe {
        let _: () = msg_send![class!(SMAppService), openSystemSettingsLoginItems];
    }
}

pub(super) fn set_enabled(enabled: bool) -> Result<(), String> {
    let service = service().ok_or("Install the ALI app to enable the shortcut.")?;
    // SAFETY: both methods have a BOOL result; a null NSError** is allowed.
    let ok: Bool = unsafe {
        if enabled {
            msg_send![service, registerAndReturnError: std::ptr::null_mut::<*mut AnyObject>()]
        } else {
            msg_send![service, unregisterAndReturnError: std::ptr::null_mut::<*mut AnyObject>()]
        }
    };
    if ok.as_bool()
        || matches!(
            (enabled, status()),
            (true, Status::Enabled | Status::Approval) | (false, Status::Off)
        )
    {
        Ok(())
    } else {
        Err("Couldn't change the layout shortcut. Check Login Items in System Settings.".into())
    }
}
