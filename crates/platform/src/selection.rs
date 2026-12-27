//! Capture the source before showing the popup. Selection reads never use the clipboard.
use objc2::{MainThreadMarker, available, msg_send, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSRunningApplication, NSWorkspace,
};
use objc2_foundation::{NSRange, NSString, NSURL};
use std::{cell::RefCell, ffi::c_void, ptr};

thread_local! {
    // Retain the original application so a recycled PID cannot receive focus.
    static SOURCE: RefCell<Option<Retained<NSRunningApplication>>> = const { RefCell::new(None) };
}

fn pid_of(app: &NSRunningApplication) -> i32 {
    unsafe { msg_send![app, processIdentifier] }
}

/// Call on the main thread. Repeated invocation in the popup keeps its original source.
pub fn frontmost_pid() -> Option<i32> {
    MainThreadMarker::new()?;
    let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    let pid = pid_of(&app);
    if pid <= 0 || pid == std::process::id() as i32 {
        return None;
    }
    SOURCE.set(Some(app));
    Some(pid)
}

/// Call on the main thread only for explicit dismissal while the popup has focus.
pub fn restore_focus(pid: i32) {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let Some(source) = SOURCE.with_borrow_mut(|app| app.take_if(|app| pid_of(app) == pid)) else {
        return;
    };
    if source.isTerminated() {
        return;
    }
    if available!(macos = 14.0) {
        NSApplication::sharedApplication(main).yieldActivationToApplication(&source);
        source.activateFromApplication_options(
            &NSRunningApplication::currentApplication(),
            NSApplicationActivationOptions::empty(),
        );
    } else {
        #[allow(deprecated)]
        source.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
    }
}

pub const PERMISSION_REQUIRED: &str =
    "请在系统设置中允许辅助功能权限；若列表中没有 fanyifanyi，请点 + 添加应用。";
const NO_SELECTION: &str = "未读取到选中文字，请先选择文字；也可复制后使用复制翻译。";
const READ_FAILED: &str = "未能读取选中文字，可复制后使用复制翻译。";

pub fn open_accessibility_settings() -> Result<(), &'static str> {
    let url = NSString::from_str(
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
    );
    if NSURL::URLWithString(&url).is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url)) {
        Ok(())
    } else {
        Err("无法打开系统设置，请手动进入隐私与安全性 → 辅助功能。")
    }
}

fn selection_text(value: &NSString) -> Result<String, &'static str> {
    let mut utf16 = vec![0; value.length()];
    let buffer = ptr::NonNull::from(utf16.as_mut_slice()).cast();
    unsafe {
        value.getCharacters_range(buffer, NSRange::new(0, utf16.len()));
    }
    let text = String::from_utf16(&utf16).map_err(|_| READ_FAILED)?;
    if text.trim().is_empty() {
        Err(NO_SELECTION)
    } else {
        Ok(text)
    }
}

fn ax_error(code: i32) -> &'static str {
    match code {
        -25211 => PERMISSION_REQUIRED,
        -25212 => NO_SELECTION,
        _ => READ_FAILED,
    }
}

type CFRef = *const c_void;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXUIElementCreateApplication(pid: i32) -> CFRef;
    fn AXUIElementGetTypeID() -> usize;
    fn AXUIElementSetMessagingTimeout(element: CFRef, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(element: CFRef, attribute: CFRef, value: *mut CFRef) -> i32;
    fn AXUIElementCopyParameterizedAttributeValue(
        element: CFRef,
        attribute: CFRef,
        parameter: CFRef,
        value: *mut CFRef,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: CFRef);
    fn CFGetTypeID(value: CFRef) -> usize;
    fn CFStringGetTypeID() -> usize;
}

// Only references returned by Create/Copy are owned.
struct OwnedCF(CFRef);
impl Drop for OwnedCF {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

fn owned(value: CFRef) -> Result<OwnedCF, &'static str> {
    if value.is_null() {
        Err(READ_FAILED)
    } else {
        Ok(OwnedCF(value))
    }
}

fn copy_attribute(
    element: &OwnedCF,
    name: &str,
    parameter: Option<&OwnedCF>,
) -> Result<OwnedCF, &'static str> {
    let attribute = NSString::from_str(name);
    let name = Retained::as_ptr(&attribute).cast();
    let mut value = ptr::null();
    let status = unsafe {
        match parameter {
            Some(parameter) => {
                AXUIElementCopyParameterizedAttributeValue(element.0, name, parameter.0, &mut value)
            }
            None => AXUIElementCopyAttributeValue(element.0, name, &mut value),
        }
    };
    if status != 0 {
        return Err(ax_error(status));
    }
    owned(value)
}

pub fn read_selection(pid: i32) -> Result<String, String> {
    if pid <= 0 {
        return Err(READ_FAILED.into());
    }
    if unsafe { AXIsProcessTrusted() } == 0 {
        return Err(PERMISSION_REQUIRED.into());
    }
    let app = unsafe { owned(AXUIElementCreateApplication(pid))? };
    unsafe {
        AXUIElementSetMessagingTimeout(app.0, 0.25);
    }
    // Chromium enables native accessibility when the application role is read.
    let _ = copy_attribute(&app, "AXRole", None);
    let focused = copy_attribute(&app, "AXFocusedUIElement", None)?;
    unsafe {
        if CFGetTypeID(focused.0) != AXUIElementGetTypeID() {
            return Err(READ_FAILED.into());
        }
        AXUIElementSetMessagingTimeout(focused.0, 0.25);
    }
    let text = match copy_attribute(&focused, "AXSelectedText", None) {
        Ok(text) => text,
        Err(PERMISSION_REQUIRED) => return Err(PERMISSION_REQUIRED.into()),
        Err(_) => {
            // WebKit uses opaque markers for static webpage selections.
            let range = copy_attribute(&focused, "AXSelectedTextMarkerRange", None)?;
            copy_attribute(&focused, "AXStringForTextMarkerRange", Some(&range))?
        }
    };
    unsafe {
        if CFGetTypeID(text.0) != CFStringGetTypeID() {
            return Err(READ_FAILED.into());
        }
        // CFString and NSString are toll-free bridged. The owner stays alive through the copy.
        let string = &*text.0.cast::<NSString>();
        selection_text(string).map_err(String::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_selection_is_not_a_translation_request() {
        assert_eq!(selection_text(&NSString::from_str("")), Err(NO_SELECTION));
        assert_eq!(
            selection_text(&NSString::from_str(" \n\t\u{3000}")),
            Err(NO_SELECTION)
        );
    }

    #[test]
    fn selection_preserves_unicode_and_internal_formatting() {
        let text = "  hello 世界🦀\nnext line  ";
        assert_eq!(
            selection_text(&NSString::from_str(text)),
            Ok(text.to_owned())
        );
    }

    #[test]
    fn permission_errors_are_distinct_from_missing_or_unsupported_selection() {
        assert_eq!(ax_error(-25211), PERMISSION_REQUIRED);
        assert_eq!(ax_error(-25212), NO_SELECTION);
        assert_eq!(ax_error(-25205), READ_FAILED);
    }

    #[test]
    fn invalid_source_never_queries_an_application() {
        assert_eq!(read_selection(0), Err(READ_FAILED.to_owned()));
    }
}
