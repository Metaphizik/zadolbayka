use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED,
};
use windows::Win32::Graphics::Gdi::{
    CreateRectRgn, GetMonitorInfoW, MonitorFromPoint, SetWindowRgn, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE,
    SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_CAPTION, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};

pub const HWND_EMPTY: HWND = HWND(std::ptr::null_mut());

pub fn make(p: *mut c_void) -> HWND {
    HWND(p)
}

fn valid(hwnd: HWND) -> bool {
    !hwnd.0.is_null()
}

/// Снимает невидимую рамку окна: без этого клиентская область не совпадает
/// с физическим размером, и попадание мышью съезжает относительно картинки.
pub fn fix_frame(hwnd: HWND) {
    if !valid(hwnd) {
        return;
    }
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let style = (style
            & !(WS_CAPTION.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0 | WS_SYSMENU.0))
            | WS_POPUP.0;
        SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
    }
}

/// Windows рисует поверх верхнего пикселя окна светлую линию (граница кадра).
/// На прозрачном окне она видна как полоса. Отсекаем первую строку регионом.
pub fn clip_top_line(hwnd: HWND) {
    if !valid(hwnd) {
        return;
    }
    let (w, h) = client_size(hwnd);
    if w <= 0 || h <= 1 {
        return;
    }
    unsafe {
        let rgn = CreateRectRgn(0, 1, w, h);
        if !rgn.is_invalid() {
            // после SetWindowRgn регион принадлежит системе, удалять его нельзя
            let _ = SetWindowRgn(hwnd, Some(rgn), true);
        }
    }
}

/// Убирает тень Windows. Геометрию окна не меняет.
pub fn no_shadow(hwnd: HWND) {
    if !valid(hwnd) {
        return;
    }
    unsafe {
        let policy = DWMNCRP_DISABLED;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY,
            &policy as *const _ as *const _,
            std::mem::size_of_val(&policy) as u32,
        );
    }
}

/// Скрыть из Alt+Tab и панели задач, не забирать фокус при клике.
pub fn tool_window(hwnd: HWND) {
    if !valid(hwnd) {
        return;
    }
    unsafe {
        let ex = (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32)
            | WS_EX_TOOLWINDOW.0
            | WS_EX_NOACTIVATE.0;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
    }
}

pub fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut r = RECT::default();
    unsafe {
        if GetClientRect(hwnd, &mut r).is_ok() {
            (r.right - r.left, r.bottom - r.top)
        } else {
            (0, 0)
        }
    }
}

/// Рабочая область (без панели задач) монитора, в котором лежит точка.
/// Возвращает (лево, верх, право, низ) в экранных пикселях.
pub fn work_area_at(x: i32, y: i32) -> Option<(i32, i32, i32, i32)> {
    unsafe {
        let hmon = MonitorFromPoint(
            windows::Win32::Foundation::POINT { x, y },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let r = info.rcWork;
            Some((r.left, r.top, r.right, r.bottom))
        } else {
            None
        }
    }
}
