use std::sync::{Arc, Mutex};

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub struct Tray {
    _icon: TrayIcon,
}

/// Ставит иконку в трей и слушает пункты меню в отдельном потоке.
/// Возвращает канал-накопитель id нажатых пунктов: "open", "settings", "quit".
pub fn install(ctx: egui::Context) -> (Option<Tray>, Arc<Mutex<Vec<String>>>) {
    let pending: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let menu = Menu::new();
    let open = MenuItem::with_id("open", "Открыть", true, None);
    let kanban = MenuItem::with_id("kanban", "Канбан клиентов", true, None);
    let settings = MenuItem::with_id("settings", "Настройки…", true, None);
    let quit = MenuItem::with_id("quit", "Выход", true, None);
    let sep = PredefinedMenuItem::separator();
    if menu
        .append_items(&[&open, &kanban, &sep, &settings, &quit])
        .is_err()
    {
        return (None, pending);
    }

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Задолбайка")
        .with_icon(circle_icon(32))
        .build()
        .ok()
        .map(|i| Tray { _icon: i });

    let sink = pending.clone();
    std::thread::spawn(move || {
        let rx = MenuEvent::receiver();
        while let Ok(ev) = rx.recv() {
            let id = ev.id.0.clone();
            if let Ok(mut v) = sink.lock() {
                v.push(id);
            }
            ctx.request_repaint();
        }
    });

    (tray, pending)
}

fn circle_icon(size: u32) -> Icon {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let c = size as f32 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - c;
            let dy = y as f32 + 0.5 - c;
            let d = (dx * dx + dy * dy).sqrt();
            let i = ((y * size + x) * 4) as usize;
            if d <= c - 1.0 {
                // тёмный круг с зелёной точкой — узнаваемо в трее
                let inner = d <= c * 0.35;
                rgba[i] = if inner { 76 } else { 38 };
                rgba[i + 1] = if inner { 175 } else { 50 };
                rgba[i + 2] = if inner { 80 } else { 56 };
                rgba[i + 3] = 255;
            }
        }
    }
    Icon::from_rgba(rgba, size, size).unwrap_or_else(|_| Icon::from_rgba(vec![0; 16], 2, 2).unwrap())
}
