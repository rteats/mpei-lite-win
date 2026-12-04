use mpei_core::WindowPlacement;
use std::mem::{size_of, zeroed};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub(super) unsafe fn capture_placement(window: HWND) -> Option<WindowPlacement> {
    unsafe {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..zeroed()
        };
        if GetWindowPlacement(window, &mut placement) == 0 {
            return None;
        }
        let RECT {
            left,
            top,
            right,
            bottom,
        } = placement.rcNormalPosition;
        Some(WindowPlacement {
            left,
            top,
            right,
            bottom,
            maximized: placement.showCmd == SW_SHOWMAXIMIZED as u32
                || placement.flags & WPF_RESTORETOMAXIMIZED != 0,
        })
    }
}

pub(super) unsafe fn restore_placement(
    window: HWND,
    saved: Option<WindowPlacement>,
) -> Option<i32> {
    unsafe {
        let saved = saved?;
        let rect = RECT {
            left: saved.left,
            top: saved.top,
            right: saved.right,
            bottom: saved.bottom,
        };
        let valid_size = (200..=16384).contains(&(i64::from(rect.right) - i64::from(rect.left)))
            && (150..=16384).contains(&(i64::from(rect.bottom) - i64::from(rect.top)));
        if !valid_size || MonitorFromRect(&rect, MONITOR_DEFAULTTONULL).is_null() {
            return None;
        }
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..zeroed()
        };
        if GetWindowPlacement(window, &mut placement) == 0 {
            return None;
        }
        placement.rcNormalPosition = rect;
        placement.showCmd = SW_HIDE as u32;
        (SetWindowPlacement(window, &placement) != 0).then_some(if saved.maximized {
            SW_SHOWMAXIMIZED
        } else {
            SW_SHOWNORMAL
        })
    }
}
