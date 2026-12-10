//! Discover USB devices and their serial callout ports through IOKit.

use std::ffi::{CStr, c_char};
use std::path::{Path, PathBuf};

use core_foundation::ConcreteCFType;
use core_foundation::base::{CFAllocatorRef, CFType, CFTypeRef, TCFType};
use core_foundation::dictionary::{CFDictionaryRef, CFMutableDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};

use super::{SerialPort, UsbIds, open_serial};

const USB_DEVICE: &CStr = c"IOUSBHostDevice";
const SERIAL_PORT: &CStr = c"IOSerialBSDClient";

/// The keyboard's serial port, when it is plugged in.
pub(crate) fn find_ports(ids: &UsbIds) -> Vec<SerialPort> {
    let mut ports: Vec<_> = services(SERIAL_PORT)
        .filter_map(|serial| {
            // Associate the port with its own USB device, never another
            // serial device or the USB hub farther up the registry tree.
            let mut device = serial.parent()?;
            while !device.conforms_to(USB_DEVICE) {
                device = device.parent()?;
            }
            if !device.matches_usb(ids) {
                return None;
            }
            let path = PathBuf::from(serial.property::<CFString>("IOCalloutDevice")?.to_string());
            (path.parent() == Some(Path::new("/dev"))
                && path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with("cu.")))
                .then_some(path)
        })
        .collect();
    ports.sort();
    ports.into_iter().map(|tty| {
        let accessible = open_serial(&tty).is_ok();
        SerialPort { tty, accessible }
    }).collect()
}

/// Whether the keyboard (either half) is plugged in over USB.
pub fn plugged_in(ids: &UsbIds) -> bool {
    services(USB_DEVICE).any(|device| device.matches_usb(ids))
}

/// The names ("Corne") of the plugged-in devices matching `ids`.
pub fn connected(ids: &UsbIds) -> Vec<String> {
    let mut names: Vec<_> = services(USB_DEVICE)
        .filter(|device| device.matches_usb(ids))
        .map(|device| device.product().unwrap_or_else(|| "a ZMK keyboard".to_string()))
        .collect();
    names.sort();
    names
}

/// An owned handle to an IOKit registry object or iterator.
struct Object(u32);

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns one reference to a nonzero IOKit handle.
        unsafe { IOObjectRelease(self.0) };
    }
}

impl Object {
    fn parent(&self) -> Option<Self> {
        let mut parent = 0;
        // SAFETY: the handle is held alive and parent points to a writable handle slot.
        let result = unsafe { IORegistryEntryGetParentEntry(self.0, c"IOService".as_ptr(), &mut parent) };
        (result == 0 && parent != 0).then(|| Self(parent))
    }

    fn conforms_to(&self, class: &CStr) -> bool {
        // SAFETY: the handle is held alive and class is null-terminated.
        unsafe { IOObjectConformsTo(self.0, class.as_ptr()) != 0 }
    }

    fn property<T: ConcreteCFType>(&self, name: &'static str) -> Option<T> {
        let key = CFString::from_static_string(name);
        // SAFETY: the handle and key are held alive. Null selects the default allocator.
        let value = unsafe {
            IORegistryEntryCreateCFProperty(self.0, key.as_concrete_TypeRef(), std::ptr::null(), 0)
        };
        if value.is_null() {
            return None;
        }
        // SAFETY: this is a retained Core Foundation object from a create function.
        unsafe { CFType::wrap_under_create_rule(value) }.downcast_into()
    }

    fn product(&self) -> Option<String> {
        self.property::<CFString>("USB Product Name")
            .or_else(|| self.property("kUSBProductString"))
            .map(|name| name.to_string())
            .filter(|name| !name.is_empty())
    }

    fn matches_usb(&self, ids: &UsbIds) -> bool {
        let number = |name| self.property::<CFNumber>(name)?.to_i32();
        number("idVendor") == Some(i32::from(ids.vid))
            && number("idProduct") == Some(i32::from(ids.pid))
            && ids.product.as_ref().is_none_or(|name| self.product().as_ref() == Some(name))
    }
}

fn services(class: &CStr) -> impl Iterator<Item = Object> {
    // SAFETY: class is null-terminated. Matching consumes the dictionary on
    // either success or failure.
    let iterator = unsafe {
        let dictionary = IOServiceMatching(class.as_ptr());
        let mut handle = 0;
        (!dictionary.is_null() && IOServiceGetMatchingServices(0, dictionary, &mut handle) == 0 && handle != 0)
            .then(|| Object(handle))
    };
    std::iter::from_fn(move || {
        // SAFETY: the iterator is held alive and each returned handle is owned.
        let handle = unsafe { IOIteratorNext(iterator.as_ref()?.0) };
        (handle != 0).then(|| Object(handle))
    })
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(class: *const c_char) -> CFMutableDictionaryRef;
    fn IOServiceGetMatchingServices(port: u32, matching: CFDictionaryRef, iterator: *mut u32) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOObjectConformsTo(object: u32, class: *const c_char) -> i32;
    fn IORegistryEntryGetParentEntry(object: u32, plane: *const c_char, parent: *mut u32) -> i32;
    fn IORegistryEntryCreateCFProperty(
        object: u32,
        key: CFStringRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;
}
