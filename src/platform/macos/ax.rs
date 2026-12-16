//! A thin, safe layer over the macOS accessibility API (AXUIElement) and the few CoreGraphics
//! calls that go with it. Everything unsafe on the macOS side of `win` lives in this file.

use anyhow::{bail, Result};
use core_foundation::array::CFArray;
use core_foundation::base::{CFGetTypeID, CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionaryGetValue, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use std::ffi::c_void;

type AXUIElementRef = *const c_void;
type AXError = i32;
const AX_SUCCESS: AXError = 0;
const AX_VALUE_CGPOINT: u32 = 1;
const AX_VALUE_CGSIZE: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Size {
    pub w: f64,
    pub h: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    origin: Point,
    size: Size,
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementGetPid(element: AXUIElementRef, pid: *mut i32) -> AXError;
    fn AXUIElementCopyAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: *mut CFTypeRef) -> AXError;
    fn AXUIElementCopyMultipleAttributeValues(
        element: AXUIElementRef,
        attributes: core_foundation::array::CFArrayRef,
        options: u32,
        values: *mut core_foundation::array::CFArrayRef,
    ) -> AXError;
    fn AXUIElementSetAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: CFTypeRef) -> AXError;
    fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
    fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, seconds: f32) -> AXError;
    fn AXValueGetTypeID() -> core_foundation::base::CFTypeID;
    fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(display: u32) -> Rect;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> core_foundation::array::CFArrayRef;
    fn CGPreflightScreenCaptureAccess() -> u8;
    fn CGRequestScreenCaptureAccess() -> u8;
}

const CG_WINDOW_LIST_ON_SCREEN_ONLY: u32 = 1 << 0;
const CG_WINDOW_LIST_EXCLUDE_DESKTOP: u32 = 1 << 4;
/// An app that does not answer within this time is skipped rather than waited for.
const TIMEOUT_SECONDS: f32 = 1.5;

/// Size of the main screen in the units the mouse moves in (points, not Retina pixels).
pub fn main_screen_size() -> (u32, u32) {
    // SAFETY: both calls take and return plain values.
    let bounds = unsafe { CGDisplayBounds(CGMainDisplayID()) };
    (bounds.size.w.max(1.0) as u32, bounds.size.h.max(1.0) as u32)
}

/// True when this program may read and operate other apps' windows.
pub fn trusted() -> bool {
    // SAFETY: no arguments, returns a Boolean.
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Like `trusted`, and when it is not, macOS shows its dialog that leads to the setting.
pub fn trusted_or_ask() -> bool {
    let key = CFString::from_static_string("AXTrustedCheckOptionPrompt");
    let options = core_foundation::dictionary::CFDictionary::from_CFType_pairs(&[(
        key.as_CFType(),
        CFBoolean::true_value().as_CFType(),
    )]);
    // SAFETY: `options` is a valid dictionary that outlives the call.
    unsafe { AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) != 0 }
}

/// True when this program may take pictures of the screen.
pub fn may_capture_screen() -> bool {
    // SAFETY: no arguments, returns a Boolean.
    unsafe { CGPreflightScreenCaptureAccess() != 0 }
}

/// Ask macOS for permission to take pictures of the screen (shows its dialog once).
pub fn ask_to_capture_screen() -> bool {
    // SAFETY: no arguments, returns a Boolean.
    unsafe { CGRequestScreenCaptureAccess() != 0 }
}

pub fn require_trust() -> Result<()> {
    if trusted() {
        return Ok(());
    }
    bail!(
        "macOS has not allowed KissDive to control the computer. Open System Settings > \
         Privacy & Security > Accessibility and switch on KissDive (or the terminal it was \
         started from), then try again."
    )
}

/// The process ids of apps that own ordinary windows, with the app's name. With `on_screen_only`
/// they come front to back, so the first one is the app in front.
pub fn apps_with_windows(on_screen_only: bool) -> Vec<(i32, String)> {
    let option = CG_WINDOW_LIST_EXCLUDE_DESKTOP | if on_screen_only { CG_WINDOW_LIST_ON_SCREEN_ONLY } else { 0 };
    // SAFETY: returns a new array (or null) that we own.
    let list = unsafe { CGWindowListCopyWindowInfo(option, 0) };
    if list.is_null() {
        return Vec::new();
    }
    // SAFETY: non-null array we own, per the Create rule.
    let list: CFArray = unsafe { CFArray::wrap_under_create_rule(list) };
    let pid_key = CFString::from_static_string("kCGWindowOwnerPID");
    let layer_key = CFString::from_static_string("kCGWindowLayer");
    let name_key = CFString::from_static_string("kCGWindowOwnerName");
    let mut out: Vec<(i32, String)> = Vec::new();
    for item in list.iter() {
        let dict = *item as CFDictionaryRef;
        let number = |key: &CFString| -> Option<i64> {
            // SAFETY: `dict` is a dictionary kept alive by `list`; the value is borrowed from it.
            let value = unsafe { CFDictionaryGetValue(dict, key.as_concrete_TypeRef().cast()) };
            if value.is_null() {
                return None;
            }
            // SAFETY: non-null CF object borrowed from the dictionary.
            unsafe { CFType::wrap_under_get_rule(value) }.downcast::<CFNumber>()?.to_i64()
        };
        // Layer 0 is where ordinary app windows are; the menu bar, Dock and overlays are above it.
        if number(&layer_key) != Some(0) {
            continue;
        }
        let Some(pid) = number(&pid_key).and_then(|p| i32::try_from(p).ok()) else {
            continue;
        };
        if out.iter().any(|(seen, _)| *seen == pid) {
            continue;
        }
        // SAFETY: as above.
        let name = unsafe { CFDictionaryGetValue(dict, name_key.as_concrete_TypeRef().cast()) };
        let name = if name.is_null() {
            String::new()
        } else {
            // SAFETY: non-null CF object borrowed from the dictionary.
            unsafe { CFType::wrap_under_get_rule(name) }
                .downcast::<CFString>()
                .map(|s| s.to_string())
                .unwrap_or_default()
        };
        out.push((pid, name));
    }
    out
}

/// One thing on the screen that accessibility knows about: an app, a window, a button...
#[derive(Clone)]
pub struct Element(CFType);

/// What `Element::describe` reads in one round trip to the app.
#[derive(Default)]
pub struct Details {
    pub role: String,
    pub title: String,
    pub description: String,
    pub value: String,
    pub position: Option<Point>,
    pub size: Option<Size>,
    pub enabled: bool,
    pub children: Vec<Element>,
}

impl Element {
    fn raw(&self) -> AXUIElementRef {
        self.0.as_CFTypeRef()
    }

    /// SAFETY: `raw` must be a non-null AXUIElement that the caller owns (Create rule).
    unsafe fn adopt(raw: AXUIElementRef) -> Self {
        // SAFETY: guaranteed by the caller.
        let element = Self(unsafe { CFType::wrap_under_create_rule(raw) });
        // SAFETY: valid element; a failure only means the default timeout stays.
        unsafe { AXUIElementSetMessagingTimeout(element.raw(), TIMEOUT_SECONDS) };
        element
    }

    pub fn app(pid: i32) -> Self {
        // SAFETY: always returns a new element, even for a pid that has gone.
        unsafe { Self::adopt(AXUIElementCreateApplication(pid)) }
    }

    /// The app that has the keyboard.
    pub fn front_app() -> Option<Self> {
        // SAFETY: always returns a new element.
        let system = unsafe { Self::adopt(AXUIElementCreateSystemWide()) };
        // The system-wide question goes unanswered at times; the window in front tells as well.
        system
            .element("AXFocusedApplication")
            .or_else(|| apps_with_windows(true).first().map(|(pid, _)| Self::app(*pid)))
    }

    pub fn pid(&self) -> Option<i32> {
        let mut pid = 0;
        // SAFETY: valid element and a valid place to write the pid.
        (unsafe { AXUIElementGetPid(self.raw(), &mut pid) } == AX_SUCCESS).then_some(pid)
    }

    fn attribute(&self, name: &str) -> Option<CFType> {
        let name = CFString::new(name);
        let mut value: CFTypeRef = std::ptr::null();
        // SAFETY: valid element and attribute name; `value` receives an object we own on success.
        let status = unsafe { AXUIElementCopyAttributeValue(self.raw(), name.as_concrete_TypeRef(), &mut value) };
        if status != AX_SUCCESS || value.is_null() {
            return None;
        }
        // SAFETY: non-null object handed to us under the Create rule.
        Some(unsafe { CFType::wrap_under_create_rule(value) })
    }

    pub fn text(&self, name: &str) -> String {
        self.attribute(name).map(|v| as_text(&v)).unwrap_or_default()
    }

    pub fn element(&self, name: &str) -> Option<Self> {
        self.attribute(name).filter(is_element).map(Self)
    }

    pub fn elements(&self, name: &str) -> Vec<Self> {
        self.attribute(name).map(|v| as_elements(&v)).unwrap_or_default()
    }

    pub fn flag(&self, name: &str) -> Option<bool> {
        self.attribute(name)?.downcast::<CFBoolean>().map(bool::from)
    }

    pub fn set_flag(&self, name: &str, on: bool) -> bool {
        let name = CFString::new(name);
        let value = if on { CFBoolean::true_value() } else { CFBoolean::false_value() };
        // SAFETY: valid element, attribute name and value, all alive for the call.
        unsafe { AXUIElementSetAttributeValue(self.raw(), name.as_concrete_TypeRef(), value.as_CFTypeRef()) == AX_SUCCESS }
    }

    pub fn perform(&self, action: &str) -> bool {
        let action = CFString::new(action);
        // SAFETY: valid element and action name.
        unsafe { AXUIElementPerformAction(self.raw(), action.as_concrete_TypeRef()) == AX_SUCCESS }
    }

    /// Everything the tree listing needs about this element, fetched in one go.
    pub fn describe(&self) -> Details {
        const NAMES: [&str; 8] =
            ["AXRole", "AXTitle", "AXDescription", "AXValue", "AXPosition", "AXSize", "AXEnabled", "AXChildren"];
        let names: Vec<CFString> = NAMES.iter().map(|n| CFString::from_static_string(n)).collect();
        let names = CFArray::from_CFTypes(&names);
        let mut values: core_foundation::array::CFArrayRef = std::ptr::null();
        // SAFETY: valid element and name list; `values` receives an array we own on success.
        let status = unsafe {
            AXUIElementCopyMultipleAttributeValues(self.raw(), names.as_concrete_TypeRef(), 0, &mut values)
        };
        if status != AX_SUCCESS || values.is_null() {
            return Details::default();
        }
        // SAFETY: non-null array handed to us under the Create rule.
        let values: CFArray = unsafe { CFArray::wrap_under_create_rule(values) };
        let at = |index: isize| -> Option<CFType> {
            let item = values.get(index)?;
            if item.is_null() {
                return None;
            }
            // SAFETY: non-null CF object borrowed from `values`.
            Some(unsafe { CFType::wrap_under_get_rule(*item) })
        };
        let text = |index: isize| at(index).map(|v| as_text(&v)).unwrap_or_default();
        Details {
            role: text(0),
            title: text(1),
            description: text(2),
            value: text(3),
            position: at(4).and_then(|v| ax_value::<Point>(&v, AX_VALUE_CGPOINT)),
            size: at(5).and_then(|v| ax_value::<Size>(&v, AX_VALUE_CGSIZE)),
            // Things that do not say are taken to be usable.
            enabled: at(6).and_then(|v| v.downcast::<CFBoolean>()).is_none_or(bool::from),
            children: at(7).map(|v| as_elements(&v)).unwrap_or_default(),
        }
    }
}

/// Text when the value is text; numbers and everything else read as empty.
fn as_text(value: &CFType) -> String {
    value.downcast::<CFString>().map(|s| s.to_string()).unwrap_or_default()
}

fn is_element(value: &CFType) -> bool {
    // An AXUIElement is the only CF type these attributes return that is not a common value type.
    !value.instance_of::<CFString>()
        && !value.instance_of::<CFArray>()
        && !value.instance_of::<CFBoolean>()
        && !value.instance_of::<CFNumber>()
        && !is_ax_value(value)
}

fn is_ax_value(value: &CFType) -> bool {
    // SAFETY: valid CF object; both calls only read its type.
    unsafe { CFGetTypeID(value.as_CFTypeRef()) == AXValueGetTypeID() }
}

fn as_elements(value: &CFType) -> Vec<Element> {
    let Some(array) = value.downcast::<CFArray>() else {
        return Vec::new();
    };
    array
        .iter()
        .filter(|item| !item.is_null())
        // SAFETY: non-null CF object borrowed from `array`.
        .map(|item| unsafe { CFType::wrap_under_get_rule(*item) })
        .filter(is_element)
        .map(Element)
        .collect()
}

/// Read a point or a size out of an AXValue. `T` must be the struct that goes with `kind`.
fn ax_value<T: Default + Copy>(value: &CFType, kind: u32) -> Option<T> {
    if !is_ax_value(value) {
        return None;
    }
    let mut out = T::default();
    // SAFETY: `value` is an AXValue; it only writes when it holds `kind`, whose layout is `T`
    // (both callers pair the kind with its matching repr(C) struct).
    let ok = unsafe { AXValueGetValue(value.as_CFTypeRef(), kind, (&mut out as *mut T).cast()) };
    (ok != 0).then_some(out)
}
