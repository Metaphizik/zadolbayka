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
    GetClientRect, GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
    WS_SYSMENU, WS_THICKFRAME,
};

pub fn make(p: *mut c_void) -> HWND {
    HWND(p)
}

fn valid(hwnd: HWND) -> bool {
    !hwnd.0.is_null()
}

/// Снимает невидимую рамку окна: без этого клиентская область не совпадает
/// с физическим размером, и попадание мышью съезжает относительно картинки.
/// Убирает заголовок и рамку. Окно без заголовка системных зон захвата не имеет,
/// поэтому размер меняется своим ползунком в правом нижнем углу (см. `resize_grip`).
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

/// Занят ли микрофон прямо сейчас. Windows пишет это в реестр:
/// у каждого приложения есть LastUsedTimeStart/LastUsedTimeStop,
/// и stop == 0 значит «микрофон используется, запись не закрыта».
pub fn mic_busy() -> bool {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    let root = winreg::RegKey::predef(HKEY_CURRENT_USER);
    let path = concat!(
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager",
        r"\ConsentStore\microphone\NonPackaged"
    );
    let Ok(key) = root.open_subkey_with_flags(path, KEY_READ) else {
        return false;
    };
    for name in key.enum_keys().flatten() {
        let Ok(app) = key.open_subkey_with_flags(&name, KEY_READ) else {
            continue;
        };
        let start: u64 = app.get_value("LastUsedTimeStart").unwrap_or(0);
        let stop: u64 = app.get_value("LastUsedTimeStop").unwrap_or(1);
        if start != 0 && stop == 0 {
            return true;
        }
    }
    false
}

/// Один экземпляр на пользователя. Второй процесс делит настройки и порт
/// канбана — окна начинают затирать позицию друг другу.
pub fn single_instance() -> bool {
    // тестовый режим: ZDB_MULTI=1 разрешает второй экземпляр рядом
    if std::env::var("ZDB_MULTI").ok().as_deref() == Some("1") {
        return true;
    }
    use windows::core::w;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    unsafe {
        let _ = CreateMutexW(None, true, w!("ZadolbaykaOneInstance"));
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}
