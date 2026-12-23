//! Inspect the host's desktop session without capturing a frame or generating input.
use crate::i18n::Language;
use eframe::egui::{Color32, Ui};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Permissions {
    checked: Option<Instant>,
    states: [bool; 2],
    #[cfg(target_os = "macos")]
    error: Option<String>,
}

impl Permissions {
    pub fn show(&mut self, ui: &mut Ui, l: Language) {
        ui.horizontal(|ui| {
            ui.strong(l.text("system_access"));
            if ui.button(l.text("refresh")).clicked() {
                self.checked = None;
            }
        });
        if self
            .checked
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(3))
        {
            self.states = platform::status();
            self.checked = Some(Instant::now());
        }
        ui.label(l.text(platform::NOTE));
        for (i, (label, desc)) in [
            ("screen_permission", "screen_hint"),
            ("input_permission", "input_hint"),
        ]
        .into_iter()
        .enumerate()
        {
            ui.separator();
            let ok = self.states[i];
            ui.horizontal_wrapped(|ui| {
                ui.strong(l.text(label));
                ui.colored_label(
                    if ok {
                        Color32::from_rgb(0, 118, 94)
                    } else {
                        Color32::from_rgb(153, 80, 17)
                    },
                    l.text(if ok { platform::YES } else { platform::NO }),
                );
            });
            ui.small(l.text(desc));
            #[cfg(target_os = "macos")]
            ui.horizontal_wrapped(|ui| {
                if !ok && ui.button(l.text("request_permission")).clicked() {
                    platform::request(i);
                    self.checked = None;
                }
                if ui.button(l.text("system_settings")).clicked() {
                    self.error = platform::open(i).err().map(|e| e.to_string());
                }
            });
        }
        #[cfg(target_os = "macos")]
        if let Some(error) = &self.error {
            ui.colored_label(Color32::DARK_RED, error);
        }
        ui.separator();
        ui.small(l.text("file_permissions"));
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use core_foundation::{
        base::TCFType,
        boolean::CFBoolean,
        dictionary::{CFDictionary, CFDictionaryRef},
        string::{CFString, CFStringRef},
    };
    pub const NOTE: &str = "mac_permissions";
    pub const YES: &str = "granted";
    pub const NO: &str = "needs_permission";
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
        static kAXTrustedCheckOptionPrompt: CFStringRef;
    }
    pub fn status() -> [bool; 2] {
        // SAFETY: both are read-only OS queries without arguments or out-pointers.
        unsafe { [CGPreflightScreenCaptureAccess(), AXIsProcessTrusted()] }
    }
    pub fn request(index: usize) {
        // SAFETY: Apple's constant is borrowed. The dictionary lives through the synchronous call.
        unsafe {
            if index == 0 {
                CGRequestScreenCaptureAccess();
            } else {
                let key = CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt);
                let options = CFDictionary::from_CFType_pairs(&[(key, CFBoolean::true_value())]);
                AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef());
            }
        }
    }
    pub fn open(index: usize) -> anyhow::Result<()> {
        let pane = if index == 0 {
            "Privacy_ScreenCapture"
        } else {
            "Privacy_Accessibility"
        };
        let status = std::process::Command::new("/usr/bin/open")
            .arg(format!(
                "x-apple.systempreferences:com.apple.preference.security?{pane}"
            ))
            .status()?;
        anyhow::ensure!(status.success(), "Could not open System Settings");
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use x11rb::protocol::xtest::ConnectionExt;
    pub const NOTE: &str = "linux_permissions";
    pub const YES: &str = "session_available";
    pub const NO: &str = "session_unavailable";
    pub fn status() -> [bool; 2] {
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland")
        {
            return [false, false];
        }
        let Ok((display, _)) = x11rb::connect(None) else {
            return [false, false];
        };
        let input = display
            .xtest_get_version(2, 2)
            .ok()
            .and_then(|r| r.reply().ok())
            .is_some();
        [true, input]
    }
}

#[cfg(windows)]
mod platform {
    pub const NOTE: &str = "windows_permissions";
    pub const YES: &str = "session_available";
    pub const NO: &str = "session_unavailable";
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> *mut std::ffi::c_void;
        fn CloseDesktop(handle: *mut std::ffi::c_void) -> i32;
    }
    pub fn status() -> [bool; 2] {
        // These are desktop object access rights, not a guarantee of access to elevated apps.
        [0x0001, 0x0080].map(|right| unsafe {
            let handle = OpenInputDesktop(0, 0, right);
            if handle.is_null() {
                return false;
            }
            CloseDesktop(handle);
            true
        })
    }
}
