//! A second Berth would take the engine of the first one for an external one, and
//! lose it as soon as the first one closes. Allow a single one per Windows session.

use std::ptr::null;
use windows_sys::{
    Win32::{
        Foundation::WAIT_TIMEOUT,
        System::Threading::{CreateMutexW, WaitForSingleObject},
        UI::WindowsAndMessaging::{
            FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
        },
    },
    w,
};

const RETRY_MS: u32 = 100;
// Closing Berth takes up to 15 seconds when its engine does not stop.
const RETRIES: u32 = 200;

/// Returns whether this process may run. Otherwise it brings the open window forward.
pub fn claim() -> bool {
    // SAFETY: every pointer is null or a static, null-terminated string. The mutex handle
    // is left open on purpose: Windows releases it when the process ends.
    unsafe {
        let mutex = CreateMutexW(null(), 0, w!("Local\\Berth"));
        for _ in 0..RETRIES {
            // Not a timeout: this process owns the mutex, or Windows could not create it.
            if WaitForSingleObject(mutex, RETRY_MS) != WAIT_TIMEOUT {
                return true;
            }
            // The class is the one gpui-fast registers. A folder can also be titled Berth.
            // There is no window while the other Berth opens, closes or restarts to update.
            let window = FindWindowW(w!("GpuiFast::Window"), w!("Berth"));
            if !window.is_null() {
                if IsIconic(window) != 0 {
                    ShowWindowAsync(window, SW_RESTORE);
                }
                SetForegroundWindow(window);
                return false;
            }
        }
    }
    false
}
