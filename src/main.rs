#![windows_subsystem = "windows"]

#[cfg(feature = "kanban")]
mod crm;
#[cfg(not(feature = "kanban"))]
#[path = "crm_lite.rs"]
mod crm;
#[cfg(feature = "kanban")]
mod b24;
#[cfg(not(feature = "kanban"))]
#[path = "b24_lite.rs"]
mod b24;
#[cfg(feature = "kanban")]
mod http;
mod settings;
mod tray;
#[cfg(feature = "kanban")]
mod web;
#[cfg(not(feature = "kanban"))]
#[path = "web_lite.rs"]
mod web;
mod win;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use chrono::{Duration, Local, NaiveDate};
use eframe::egui;
use egui::{Color32, Sense, Vec2};
use settings::Settings;

const SETTINGS: Vec2 = Vec2::new(400.0, 800.0);
const HEAD: f32 = 30.0;
const DB_FILE: &str = "entries.jsonl";

/// Каталог, где лежит EXE: от него считаются все файлы данных.
fn exe_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// Путь к файлу записей — рядом с EXE, независимо от текущего каталога.
fn db() -> String {
    exe_dir().join(DB_FILE).to_string_lossy().to_string()
}

/// Файл выгрузки кладём рядом с EXE, а не в текущий каталог.
fn out_file(name: &str) -> std::path::PathBuf {
    exe_dir().join(name)
}

/// Подключает системный шрифт значков: в наборе egui эмодзи нет,
/// и вместо 🕳️ показывались квадратики.
fn install_emoji_font(ctx: &egui::Context) {
    let candidates = [
        r"C:\Windows\Fonts\seguiemj.ttf",
        r"C:\Windows\Fonts\seguisym.ttf",
    ];
    let mut defs = egui::FontDefinitions::default();
    let mut added = false;
    for (i, path) in candidates.iter().enumerate() {
        if let Ok(bytes) = std::fs::read(path) {
            let name = format!("system-symbols-{i}");
            defs.font_data
                .insert(name.clone(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                defs.families.entry(family).or_default().push(name.clone());
            }
            added = true;
        }
    }
    if added {
        ctx.set_fonts(defs);
    }
}

/// Строка результата служебного режима: у окна нет консоли, println! теряется.
/// Пишем в файл рядом с EXE и, если программа запущена из консоли, ещё и туда.
fn say(msg: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_file("zadolbayka-out.txt"))
    {
        let _ = writeln!(f, "{msg}");
    }
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Console::AttachConsole;
        if AttachConsole(u32::MAX).is_ok() {
            let mut line = String::from(msg);
            line.push_str("

");
            let _ = std::fs::write("CONOUT$", line.as_bytes());
        }
    }
}
/// «2026-12-01» → «01.12.2026» для поля ввода.
fn iso_to_ru(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        return format!("{}.{}.{}", &s[8..10], &s[5..7], &s[0..4]);
    }
    String::new()
}

/// «01.12.2026» → «2026-12-01». Мусор и неполную дату не принимаем.
fn ru_to_iso(s: &str) -> Option<String> {
    let parts: Vec<&str> = s.trim().split('.').collect();
    if parts.len() != 3 || parts[2].len() != 4 {
        return None;
    }
    let d: u32 = parts[0].parse().ok()?;
    let m: u32 = parts[1].parse().ok()?;
    let y: i32 = parts[2].parse().ok()?;
    if !(1..=31).contains(&d) || !(1..=12).contains(&m) {
        return None;
    }
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// «2026-12-02 09:15» → «02.12.2026 09:15». Внутри храним ISO, показываем по-русски.
fn fmt_dt(s: &str) -> String {
    let b = s.as_bytes();
    if s.len() >= 10 && b[4] == b'-' && b[7] == b'-' {
        return format!("{}.{}.{}{}", &s[8..10], &s[5..7], &s[0..4], &s[10..]);
    }
    s.to_string()
}
const TIME_BAND: f32 = 24.0;
/// Полоса над кругляшом: сумма записанных часов.
const SUM_BAND: f32 = 22.0;
/// Полоса под кругом с планом месяца («184 ч · план»).
/// Сборка с мини-канбаном (feature `kanban`). Без неё — «лёгкая» версия:
/// тег и текст, без задач, карточек и локального сервера.
const KANBAN: bool = cfg!(feature = "kanban");

const PLAN_BAND: f32 = 20.0;
/// Вписать окно размера `size` в рабочий стол `area`, начав от `base`.
/// Если окно вылезает за край — сдвигаем внутрь, но не дальше края.
fn clamp_into(base: egui::Pos2, size: Vec2, area: (i32, i32, i32, i32)) -> egui::Pos2 {
    let (left, top, right, bottom) = area;
    let mut nx = base.x as i32;
    let mut ny = base.y as i32;
    if nx + size.x as i32 > right {
        nx = right - size.x as i32;
    }
    if ny + size.y as i32 > bottom {
        ny = bottom - size.y as i32;
    }
    if nx < left {
        nx = left;
    }
    if ny < top {
        ny = top;
    }
    egui::pos2(nx as f32, ny as f32)
}

/// Светло-зелёная дуга: норма закрыта или перекрыта.
const ARC_OK: Color32 = Color32::from_rgb(168, 230, 163);
/// Серая дуга: до нормы ещё не дошёл.
const ARC_LOW: Color32 = Color32::from_rgb(150, 150, 150);
/// Риска нормы на круге.
const ARC_MARK: Color32 = Color32::from_rgb(232, 209, 138);
/// Полоса под кругляшом с кнопками «Записать»/«Отложить».
const NUDGE_BAND: f32 = 30.0;

const BG: Color32 = Color32::from_rgb(28, 32, 38);
const CIRCLE: Color32 = Color32::from_rgb(38, 50, 56);
const RUNNING: Color32 = Color32::from_rgb(46, 125, 50);

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Entry {
    #[serde(default)]
    id: u64,
    started: String,
    minutes: i64,
    tag: String,
    what: String,
    source: String,
    /// к какой карточке CRM отнести (id карточки), пусто — без привязки
    #[serde(default)]
    crm_card: String,
    /// к какой задаче карточки (id пункта items)
    #[serde(default)]
    crm_item: String,
    /// внутреннее дело (прокрастинация, учёба): в оплачиваемые часы не идёт
    #[serde(default)]
    internal: bool,
}

/// Записи за отрезок дат включительно.
fn rows_between(from_s: &str, to_s: &str) -> Vec<Entry> {
    load()
        .into_iter()
        .filter(|e| {
            let d = e.started.get(0..10).unwrap_or("");
            d >= from_s && d <= to_s
        })
        .collect()
}

fn export_csv_range(from_s: &str, to_s: &str, name: &str) -> Result<String, String> {
    let rows: Vec<Entry> = rows_between(from_s, to_s);
    if rows.is_empty() {
        return Err(format!("нет записей за {from_s} — {to_s}"));
    }
    let mut s = String::from("дата;время;тег;минуты;часы;внутр;что делал\n");
    let mut sum = 0i64;
    let mut paid = 0i64;
    for e in &rows {
        s.push_str(&format!(
            "{};{};{};{};{:.2};{};{}\n",
            fmt_dt(&e.started[0..10]),
            &e.started[11..],
            e.tag,
            e.minutes,
            e.minutes as f64 / 60.0,
            if e.internal { "внутр" } else { "" },
            e.what
        ));
        sum += e.minutes;
        if !e.internal {
            paid += e.minutes;
        }
    }
    s.push_str(&format!(";;;;{:.2};;итого всех\n", sum as f64 / 60.0));
    s.push_str(&format!(";;;;{:.2};;итого оплачиваемых\n", paid as f64 / 60.0));
    let path = out_file(&format!("zadolbayka-{name}.csv"));
    std::fs::write(&path, s).map_err(|e| format!("не записалось: {e}"))?;
    Ok(path.to_string_lossy().to_string())
}

fn export_csv(year: i32, month: u32) -> Result<String, String> {
    let prefix = format!("{year}-{month:02}");
    export_csv_range(&format!("{prefix}-01"), &format!("{prefix}-31"), &prefix)
}

fn export_md_range(from_s: &str, to_s: &str, name: &str) -> Result<String, String> {
    let rows: Vec<Entry> = rows_between(from_s, to_s);
    if rows.is_empty() {
        return Err(format!("нет записей за {from_s} — {to_s}"));
    }
    let mut by_tag: std::collections::BTreeMap<String, i64> = Default::default();
    let mut paid_by_tag: std::collections::BTreeMap<String, i64> = Default::default();
    for e in &rows {
        *by_tag.entry(e.tag.clone()).or_insert(0) += e.minutes;
        if !e.internal {
            *paid_by_tag.entry(e.tag.clone()).or_insert(0) += e.minutes;
        }
    }
    let mut s = format!("# Задолбайка — {from_s} — {to_s}\n\n");
    s.push_str("| Дата | Время | Тег | Мин | Что делал |\n|---|---|---|---|---|\n");
    for e in &rows {
        s.push_str(&format!(
            "| {} | {} | {} | {} | {} |\n",
            fmt_dt(&e.started[0..10]),
            &e.started[11..],
            e.tag,
            e.minutes,
            e.what
        ));
    }
    s.push_str("\n## Итого по тегам\n\n| Тег | Часы | Оплачиваемых |\n|---|---|---|\n");
    let mut sum = 0;
    let mut paid_sum = 0;
    for (t, m) in &by_tag {
        let paid = paid_by_tag.get(t).copied().unwrap_or(0);
        s.push_str(&format!(
            "| {t} | {:.2} | {:.2} |\n",
            *m as f64 / 60.0,
            paid as f64 / 60.0
        ));
        sum += m;
        paid_sum += paid;
    }
    s.push_str(&format!(
        "| **Всего** | **{:.2}** | **{:.2}** |\n",
        sum as f64 / 60.0,
        paid_sum as f64 / 60.0
    ));
    let path = out_file(&format!("zadolbayka-{name}.md"));
    std::fs::write(&path, s).map_err(|e| format!("не записалось: {e}"))?;
    Ok(path.to_string_lossy().to_string())
}

fn export_md(year: i32, month: u32) -> Result<String, String> {
    let prefix = format!("{year}-{month:02}");
    export_md_range(&format!("{prefix}-01"), &format!("{prefix}-31"), &prefix)
}

fn new_id() -> u64 {
    Local::now().timestamp_millis() as u64
}

/// Подсказки клиентов по введённому началу. Жёсткого списка нет:
/// пользователь может написать любого нового клиента.
fn match_clients(list: &[String], query: &str) -> Vec<String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    list.iter()
        .filter(|c| c.to_lowercase().contains(&q) && c.to_lowercase() != q)
        .take(6)
        .cloned()
        .collect()
}

/// Собирает факт часов по задачам CRM из записей.
/// Часы складываются: задача может делаться в несколько приходов.
/// Обрезать строку до n букв с многоточием — чтобы список не растягивал окно.
fn short_text(s: &str, n: usize) -> String {
    let mut it = s.chars();
    let head: String = it.by_ref().take(n).collect();
    if it.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// Дуга окружности как ломаная: концы остаются острыми (без закруглений).
fn paint_arc(
    painter: &egui::Painter,
    center: egui::Pos2,
    r: f32,
    a0: f32,
    a1: f32,
    w: f32,
    color: Color32,
) {
    let steps = (((a1 - a0).abs() * r) / 2.0).ceil().max(2.0) as usize;
    let pts: Vec<egui::Pos2> = (0..=steps)
        .map(|i| {
            let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
            egui::pos2(center.x + r * a.cos(), center.y + r * a.sin())
        })
        .collect();
    painter.add(egui::Shape::line(pts, egui::Stroke::new(w, color)));
}

/// Рабочие дни (пн–пт) в отрезке дат, включая обе границы.
fn workdays_between(from: NaiveDate, to: NaiveDate) -> i64 {
    use chrono::Datelike;
    if to < from {
        return 0;
    }
    let mut d = from;
    let mut n = 0;
    while d <= to {
        if d.weekday().num_days_from_monday() < 5 {
            n += 1;
        }
        d += Duration::days(1);
    }
    n
}

/// Прибавить месяцы к дате (31 января + 1 месяц -> 28/29 февраля).
fn add_months(d: NaiveDate, n: i64) -> NaiveDate {
    use chrono::Datelike;
    let mut y = d.year() as i64;
    let mut m = d.month() as i64 + n;
    while m > 12 {
        m -= 12;
        y += 1;
    }
    while m < 1 {
        m += 12;
        y -= 1;
    }
    let y = y as i32;
    let m = m as u32;
    let day = d.day().min(days_in_month(y, m));
    NaiveDate::from_ymd_opt(y, m, day).unwrap_or(d)
}

/// Сколько дней в месяце (31 / 30 / 28 / 29). Без рекурсии — иначе от
/// add_months к самому себе получался переполненный стек и падение при старте.
fn days_in_month(y: i32, m: u32) -> u32 {
    let next = match m {
        12 => NaiveDate::from_ymd_opt(y + 1, 1, 1),
        _ => NaiveDate::from_ymd_opt(y, m + 1, 1),
    };
    let first = NaiveDate::from_ymd_opt(y, m, 1);
    match (first, next) {
        (Some(a), Some(b)) => (b - a).num_days() as u32,
        _ => 30,
    }
}

/// Начало текущего периода. Человек задаёт его сам: день закрытия прошлого
/// периода (5–10 число), поэтому период плавающий, не календарный месяц.
/// Не задано — считаем с 1-го числа текущего месяца.
fn period_start(st: &Settings, today: NaiveDate) -> NaiveDate {
    use chrono::Datelike;
    NaiveDate::parse_from_str(st.sum_since.trim(), "%Y-%m-%d").unwrap_or_else(|_| {
        NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today)
    })
}

/// Конец периода: день перед следующим закрытием, то есть начало + 1 месяц - 1 день.
fn period_end(start: NaiveDate) -> NaiveDate {
    add_months(start, 1) - Duration::days(1)
}

/// Округление минут в часы по математическим правилам: 29 мин -> 0 ч,
/// 31 мин -> 1 ч. Для сравнения «дотянул / не дотянул» этого достаточно.
fn round_hours(min: i64) -> i64 {
    (min.max(0) + 30) / 60
}

/// Норма минут за отрезок внутри периода, округлённая до целых часов.
/// Дневная норма округляется один раз (4,35 ч -> 4 ч), иначе «4 ч 20 м»
/// превращаются в вечное «чуть-чуть не дотянул».
fn norm_minutes_rounded(
    plan_hours: i64,
    p0: NaiveDate,
    p1: NaiveDate,
    from: NaiveDate,
    to: NaiveDate,
) -> i64 {
    if plan_hours <= 0 {
        return 0;
    }
    let total = workdays_between(p0, p1).max(1);
    let days = workdays_between(from.max(p0), to.min(p1));
    let day_h = round_hours(plan_hours * 60 / total);
    day_h * days * 60
}

/// Оплачиваемые минуты за период. Внутренние записи (прокрастинация, учёба)
/// в сумму не идут, но остаются в файле, CSV и канбане.
fn sum_billable(entries: &[Entry], from: &str, to: &str) -> i64 {
    entries
        .iter()
        .filter(|e| {
            let d = e.started.get(0..10).unwrap_or("");
            !e.internal && d >= from && d <= to
        })
        .map(|e| e.minutes)
        .sum()
}

fn build_facts(entries: &[Entry]) -> Vec<crm::Fact> {
    let mut groups: std::collections::BTreeMap<(String, String), (f64, Vec<serde_json::Value>)> =
        Default::default();
    for e in entries {
        if e.crm_card.is_empty() || e.crm_item.is_empty() {
            continue;
        }
        let key = (e.crm_card.clone(), e.crm_item.clone());
        let g = groups.entry(key).or_insert((0.0, Vec::new()));
        g.0 += e.minutes as f64 / 60.0;
        g.1.push(serde_json::json!({
            "entry_id": e.id,
            "date": e.started,
            "hours": (e.minutes as f64 / 60.0 * 100.0).round() / 100.0,
            "note": e.what
        }));
    }
    groups
        .into_iter()
        .map(|((card_id, item_id), (hours, log))| crm::Fact {
            card_id,
            item_id,
            hours,
            log,
        })
        .collect()
}

fn load() -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(db()) else {
        return Vec::new();
    };
    let mut v: Vec<Entry> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Entry>(l).ok())
        .collect();
    // записи старого формата без id получают номер при первом чтении
    let mut need_rewrite = false;
    for e in v.iter_mut() {
        if e.id == 0 {
            e.id = new_id() + e.minutes as u64;
            need_rewrite = true;
        }
    }
    if need_rewrite {
        save_all(&v);
    }
    v
}

fn save_all(v: &[Entry]) {
    let mut text = String::new();
    for e in v {
        if let Ok(s) = serde_json::to_string(e) {
            text.push_str(&s);
            text.push('\n');
        }
    }
    let tmp = format!("{}.tmp", db());
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, db());
    }
}

fn append(e: &Entry) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(db())
    {
        let _ = writeln!(f, "{}", serde_json::to_string(e).unwrap_or_default());
    }
}

fn main() -> eframe::Result<()> {
    let st = Settings::load();

    // Служебный режим: забрать задачи из Битрикс24 в файл канбана, без окна.
    // Второй экземпляр не мешает: окно не нужно, файл канбана приложение не держит.
    if std::env::args().any(|a| a == "--b24-pull") {
        let Some(path) = st.crm_path.clone() else {
            say("в настройках не указан файл канбана");
            return Ok(());
        };
        match b24::pull(std::path::Path::new(&path)) {
            Ok(s) => say(&format!(
                "Б24: всего {}, новых {}, обновлено {}, месячных {}",
                s.total, s.added, s.updated, s.monthly
            )),
            Err(e) => say(&format!("Б24: ошибка: {e}")),
        }
        return Ok(());
    }

    // Служебный режим: списать часы месяца в Б24 (по умолчанию только мок).
    if std::env::args().any(|a| a == "--b24-writeoff") {
        let Some(path) = st.crm_path.clone() else {
            say("в настройках не указан файл канбана");
            return Ok(());
        };
        let args: Vec<String> = std::env::args().collect();
        let period = args
            .iter()
            .position(|a| a == "--b24-writeoff")
            .and_then(|i| args.get(i + 1))
            .filter(|s| s.len() == 7 && s.as_bytes().get(4) == Some(&b'-'))
            .cloned()
            .unwrap_or_else(|| Local::now().format("%Y-%m").to_string());
        match b24::writeoff(std::path::Path::new(&path), &period) {
            Ok(v) => say(&format!("Б24 списание {period}: {v}")),
            Err(e) => say(&format!("Б24 списание: ошибка: {e}")),
        }
        return Ok(());
    }

    // Служебный режим: только сервер канбана, без окна и без мьютекса.
    // Для проверок страницы и ручек на стенде, когда основное приложение уже запущено.
    if std::env::args().any(|a| a == "--serve") {
        let crm = st
            .crm_path
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(|| exe_dir().join("канбан-клиенты.json"));
        let html = st
            .html_path
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(|| exe_dir().join("Канбан клиентов.html"));
        let ctx = web::Ctx {
            crm: Arc::new(Mutex::new(crm)),
            html: Arc::new(Mutex::new(html)),
        };
        match web::start(ctx) {
            Ok(p) => say(&format!("сервер канбана: http://127.0.0.1:{p}/")),
            Err(e) => say(&format!("сервер не поднялся: {e}")),
        }
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }

    // второй экземпляр не нужен: он делит файл записей и порт канбана
    if !win::single_instance() {
        return Ok(());
    }

    // Служебный режим: только выгрузить факт часов в канбан, без окна.
    // Нужен для проверки и для запуска синка руками из консоли.
    if std::env::args().any(|a| a == "--sync") {
        let Some(path) = st.crm_path.clone() else {
            say("в настройках не указан файл канбана");
            return Ok(());
        };
        let entries = load();
        let facts = build_facts(&entries);
        if facts.is_empty() {
            say("нет записей, привязанных к задачам канбана");
            return Ok(());
        }
        match crm::write_facts(std::path::Path::new(&path), &facts, 3) {
            Ok((n, msg)) => say(&format!("выгружено задач: {n}. {msg}")),
            Err(e) => say(&format!("ошибка записи: {e}")),
        }
        return Ok(());
    }

    // Служебный режим: выгрузить месяц в CSV и Markdown без окна.
    if let Some(pos) = std::env::args().position(|a| a == "--export") {
        let args: Vec<String> = std::env::args().collect();
        let now = Local::now();
        let year: i32 = args
            .get(pos + 1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(chrono::Datelike::year(&now));
        let month: u32 = args
            .get(pos + 2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(chrono::Datelike::month(&now));
        match export_csv(year, month) {
            Ok(p) => say(&format!("csv: {p}")),
            Err(e) => say(&format!("csv: {e}")),
        }
        match export_md(year, month) {
            Ok(p) => say(&format!("md: {p}")),
            Err(e) => say(&format!("md: {e}")),
        }
        return Ok(());
    }

    let size = Vec2::new(st.badge_size, st.badge_size);

    let mut vb = egui::ViewportBuilder::default()
        .with_inner_size(size)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_resizable(false)
        .with_title("Задолбайка");
    // где стоял в прошлый раз; при первом запуске — привычное место
    let (px, py) = if st.pos_x >= 0 && st.pos_y >= 0 {
        (st.pos_x as f32, st.pos_y as f32)
    } else {
        (1180.0, 220.0)
    };
    vb = vb.with_position([px, py]);

    let opts = eframe::NativeOptions {
        viewport: vb,
        ..Default::default()
    };

    eframe::run_native(
        "Задолбайка",
        opts,
        Box::new(move |cc| {
            let mut v = egui::Visuals::dark();
            v.panel_fill = Color32::TRANSPARENT;
            v.window_fill = Color32::TRANSPARENT;
            cc.egui_ctx.set_visuals(v);
            let _ = st.apply_autostart();
            Ok(Box::new(App::new(cc, st)))
        }),
    )
}

#[derive(PartialEq, Clone, Copy)]
enum View {
    Badge,
    Panel,
    Settings,
}

#[derive(PartialEq, Clone, Copy)]
enum Period {
    Today,
    Week,
    Month,
}

impl Period {
    fn name(self) -> &'static str {
        match self {
            Period::Today => "Сегодня",
            Period::Week => "Неделя",
            Period::Month => "Месяц",
        }
    }
}

struct App {
    st: Settings,
    view: View,
    period: Period,
    running: Option<Instant>,
    tag: String,
    what: String,
    minutes: i64,
    edit_id: Option<u64>,
    edit_started: String,
    rows: Vec<Entry>,
    total: i64,
    hwnd: usize,
    /// Когда последний раз запоминали позицию кругляша.
    pos_tick: Instant,
    last_size: Vec2,
    /// Где стоял кругляш до открытия формы — туда же возвращаем после закрытия.
    badge_pos: Option<egui::Pos2>,
    /// Что тянем сейчас за край окна: (правый край, нижний край).
    grip: Option<(bool, bool)>,
    avatar: Option<egui::TextureHandle>,
    avatar_src: (f32, f32),
    _tray: Option<tray::Tray>,
    pending: Arc<Mutex<Vec<String>>>,
    note: String,
    exp_year: i32,
    exp_month: u32,
    crm: crm::Crm,
    crm_stamp: Option<std::time::SystemTime>,
    crm_tick: Instant,
    sel_card: String,
    sel_item: String,
    web_crm: Arc<Mutex<PathBuf>>,
    web_html: Arc<Mutex<PathBuf>>,
    web_port: u16,
    /// Текст суммы часов для полосы над кругляшом.
    sum_text: String,
    /// Норма к сегодня, минуты (план месяца, разложенный по рабочим дням).
    plan_norm: i64,
    /// Записано за месяц, минуты (включая внутренние) — для дуги к плану.
    plan_fact: i64,
    /// Когда сумма пересчитывалась — чтобы не читать файл каждый кадр.
    sum_tick: Instant,
    /// Когда была последняя запись (для режима «спроси, что делал»).
    /// Храним календарное время: простой считаем по рабочим часам, а не по стенным.
    last_activity: chrono::DateTime<Local>,
    /// Сейчас мигает напоминание и ждём отписки.
    nudging: bool,
    /// Когда показали напоминание (для повтора через 15 минут).
    nudge_at: Instant,
    /// Отложено до этого момента.
    snooze_until: Option<Instant>,
    /// Дата, за которую сводку уже показали (пусто — не показывали).
    report_date: String,
    /// Открытая вкладка настроек.
    set_tab: usize,
    /// Поле «с даты» в русском виде: 01.12.2026. В файле храним 2026-12-01.
    since_text: String,
    /// Запись «внутреннее»: пишется в канбан, но не в оплачиваемые часы.
    internal: bool,
    /// Где плашка стояла до прыжков в центр (вернуть после записи).
    jump_home: Option<egui::Pos2>,
    /// Когда прыгали в последний раз.
    last_jump: Instant,
    /// Занят ли микрофон (обновляется раз в 2 секунды).
    mic_busy: bool,
    mic_tick: Instant,
    /// Где кругляш стоял до раскрытия формы: туда и вернёмся.
    home_pos: Option<egui::Pos2>,
    /// Автотест: нажатие «Записать» без мыши (ZDB_AUTO=1).
    auto_done: bool,
    /// Автотест: когда открыли форму (чтобы потом закрыть её сами).
    auto_at: Option<Instant>,
    /// Последняя записанная в журнал позиция окна (ZDB_LOG=1).
    log_rect: Option<(i32, i32, i32, i32)>,
    /// Сколько ещё кадров держать окно на месте кругляша после раскрытия формы:
    /// размер окна меняется не сразу, и egui сдвигает окно от центра.
    place_hold: u8,
    /// Тестовый показ напоминания из настроек: не гаснет по времени.
    nudge_test: bool,
    /// Флаг для фонового потока: сейчас мигает напоминание (частые кадры).
    nudge_flag: Arc<AtomicBool>,
}

/// Сколько рабочих минут прошло с последней записи.
/// Ночь и всё до 09:00 не считаются: если последняя запись была вчера,
/// отсчёт начинается сегодняшних 09:00. После 18:00 напоминание не показываем
/// вовсе, поэтому счётчик обнуляется и следующий день стартует с 09:00.
fn working_idle_minutes(last: chrono::DateTime<Local>, now: chrono::DateTime<Local>) -> i64 {
    use chrono::{Datelike, NaiveDate, TimeZone};

    let nine = NaiveDate::from_ymd_opt(now.year(), now.month(), now.day())
        .and_then(|d| d.and_hms_opt(9, 0, 0))
        .and_then(|n| Local.from_local_datetime(&n).single())
        .unwrap_or(now);
    let start = if last > nine { last } else { nine };
    let secs = now.timestamp() - start.timestamp();
    if secs <= 0 {
        0
    } else {
        secs / 60
    }
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, st: Settings) -> Self {
        let (tray_icon, pending) = tray::install(cc.egui_ctx.clone());
        let now = Local::now();

        // пути для встроенного сервера канбана: по умолчанию — рядом с EXE
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        let crm_file = st
            .crm_path
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(|| exe_dir.join("канбан-клиенты.json"));
        let html_file = st
            .html_path
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(|| exe_dir.join("Канбан клиентов.html"));
        install_emoji_font(&cc.egui_ctx);

        let web_crm = Arc::new(Mutex::new(crm_file));
        let web_html = Arc::new(Mutex::new(html_file));

        // Фоновый «будильник»: когда окно неактивно, egui сам не просыпается
        // по request_repaint_after. Этот поток будит его: редко в покое, часто при мигании.
        let nudge_flag = Arc::new(AtomicBool::new(false));
        {
            let flag = nudge_flag.clone();
            let ctx_wake = cc.egui_ctx.clone();
            std::thread::spawn(move || loop {
                let fast = flag.load(Ordering::Relaxed);
                std::thread::sleep(std::time::Duration::from_millis(if fast { 70 } else { 1500 }));
                ctx_wake.request_repaint();
            });
        }
        let mut note = String::new();
        let web_port = match web::start(web::Ctx {
            crm: web_crm.clone(),
            html: web_html.clone(),
        }) {
            Ok(p) => p,
            Err(e) => {
                note = format!("Сервер канбана не поднялся: {e}");
                0
            }
        };

        // подсказки: полупрозрачный фон и мягкая рамка,
        // иначе плашка закрывает половину формы
        cc.egui_ctx.all_styles_mut(|st| {
            st.visuals.window_fill = Color32::from_rgba_unmultiplied(30, 30, 36, 205);
            st.visuals.window_stroke =
                egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(110, 110, 125, 130));
            st.spacing.menu_margin = egui::Margin::same(8);
        });

        let mut a = Self {
            st,
            // --settings: открыть сразу настройки (иконка трея бывает скрыта)
            view: if std::env::args().any(|a| a == "--settings") {
                View::Settings
            } else {
                View::Badge
            },
            period: Period::Today,
            running: None,
            tag: String::new(),
            what: String::new(),
            minutes: 30,
            edit_id: None,
            edit_started: String::new(),
            rows: Vec::new(),
            total: 0,
            hwnd: 0,
            pos_tick: Instant::now(),
            last_size: Vec2::ZERO,
            badge_pos: None,
            grip: None,
            avatar: None,
            avatar_src: (1.0, 1.0),
            _tray: tray_icon,
            pending,
            note,
            exp_year: chrono::Datelike::year(&now),
            exp_month: chrono::Datelike::month(&now),
            crm: crm::Crm::default(),
            crm_stamp: None,
            crm_tick: Instant::now(),
            sel_card: String::new(),
            sel_item: String::new(),
            web_crm,
            web_html,
            web_port,
            sum_text: String::new(),
            plan_norm: 0,
            plan_fact: 0,
            sum_tick: Instant::now(),
            last_activity: Local::now(),
            nudging: false,
            nudge_at: Instant::now(),
            snooze_until: None,
            report_date: String::new(),
            set_tab: 0,
            since_text: String::new(),
            internal: false,
            jump_home: None,
            home_pos: None,
            auto_done: false,
            auto_at: None,
            log_rect: None,
            place_hold: 0,
            nudge_test: false,
            last_jump: Instant::now(),
            mic_busy: false,
            mic_tick: Instant::now(),
            nudge_flag,
        };
        a.refresh();
        a.refresh_crm();
        // размер окна считаем один раз здесь: у плашки сверху бывает полоса суммы
        let ctx0 = cc.egui_ctx.clone();
        let v = a.view;
        a.set_view(&ctx0, v);
        a
    }

    fn refresh(&mut self) {
        let today = Local::now().date_naive();
        let from = self.period_from(today);
        let today_s = today.format("%Y-%m-%d").to_string();
        let from_s = from.format("%Y-%m-%d").to_string();
        self.rows = load()
            .into_iter()
            .filter(|e| {
                let d = e.started.get(0..10).unwrap_or("");
                d <= today_s.as_str() && d >= from_s.as_str()
            })
            .collect();
        self.rows.sort_by(|a, b| b.started.cmp(&a.started));
        self.total = self.rows.iter().map(|e| e.minutes).sum();
        self.recalc_plan(today);
        self.recalc_sum();
    }

    /// Начало выбранного периода. Неделя — 7 дней, но не раньше начала
    /// периода; месяц — от заданной даты закрытия прошлого периода.
    fn period_from(&self, today: NaiveDate) -> NaiveDate {
        let start = period_start(&self.st, today);
        match self.period {
            Period::Today => today,
            Period::Week => (today - Duration::days(6)).max(start),
            Period::Month => start,
        }
    }

    /// Начало и конец выбранного периода (по сегодняшний день).
    fn period_range(&self) -> (NaiveDate, NaiveDate) {
        let today = Local::now().date_naive();
        (self.period_from(today), today)
    }

    /// Норма к сегодня и факт месяца — для дуги на кругляше.
    fn recalc_plan(&mut self, today: chrono::NaiveDate) {
        let p0 = period_start(&self.st, today);
        let p1 = period_end(p0);
        self.plan_norm = norm_minutes_rounded(self.st.plan_hours, p0, p1, p0, today);
        let from_s = p0.format("%Y-%m-%d").to_string();
        let today_s = today.format("%Y-%m-%d").to_string();
        self.plan_fact = load()
            .iter()
            .filter(|e| {
                let d = e.started.get(0..10).unwrap_or("");
                d >= from_s.as_str() && d <= today_s.as_str()
            })
            .map(|e| e.minutes)
            .sum();
    }

    /// Сумма записанных часов для полосы над кругляшом:
    /// либо за сегодня, либо с указанной даты по сейчас.
    fn recalc_sum(&mut self) {
        if !self.st.sum_show {
            self.sum_text.clear();
            self.sum_tick = Instant::now();
            return;
        }
        let today = Local::now().date_naive();
        let from = if self.st.sum_mode == "since" {
            NaiveDate::parse_from_str(self.st.sum_since.trim(), "%Y-%m-%d").unwrap_or(today)
        } else {
            today
        };
        let from_s = from.format("%Y-%m-%d").to_string();
        let today_s = today.format("%Y-%m-%d").to_string();
        let mins = sum_billable(&load(), &from_s, &today_s);
        // «2 ч 50 м»: двоеточие читалось как время суток и как доли часа
        self.sum_text = format!("{} ч {:02} м", mins / 60, mins % 60);
        self.sum_tick = Instant::now();
    }

    /// Высота полосы сверху: она есть всегда, когда сумма включена,
    /// чтобы окно не прыгало при смене числа.
    fn top_band(&self) -> f32 {
        if self.st.sum_show {
            SUM_BAND
        } else {
            0.0
        }
    }

    /// Режим «спроси, что делал»: раз в N минут без записей поднимаем напоминание.
    /// Пока не отпишется — повторяем каждые 15 минут.
    fn tick_nudge(&mut self, ctx: &egui::Context) {
        let now = Local::now();
        use chrono::{Datelike, Timelike};
        let mins = now.hour() * 60 + now.minute();
        let weekend = matches!(now.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun);
        let work = !weekend && (9 * 60..18 * 60).contains(&mins);
        let period = self.st.remind_minutes as u64;

        let today = Local::now().format("%Y-%m-%d").to_string();
        let summary_due = !weekend
            && (18 * 60..19 * 60).contains(&mins)
            && self.report_date != today;

        let mut allowed = period > 0
            && work
            && self.running.is_none()
            && self.view == View::Badge;
        // тестовый показ из настроек работает и вечером, и с нулевым периодом
        if self.nudge_test {
            allowed = true;
        }

        // сводка за день в 18:00 показывается один раз, даже если режим выключен
        if !allowed && summary_due && self.running.is_none() && self.view == View::Badge {
            self.report_date = today.clone();
            self.nudging = true;
            self.nudge_at = Instant::now();
            let size = self.badge_size();
            self.last_size = Vec2::ZERO;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            self.nudge_flag.store(true, Ordering::Relaxed);
            return;
        }

        if allowed {
            if let Some(until) = self.snooze_until {
                if Instant::now() < until {
                    allowed = false;
                } else {
                    self.snooze_until = None;
                }
            }
        }

        if !allowed {
            if self.nudging {
                self.nudging = false;
                let size = self.badge_size();
                self.last_size = Vec2::ZERO;
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            }
            // напоминание снято — плашка возвращается туда, где стояла
            if let Some(p) = self.jump_home.take() {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(p));
            }
            return;
        }

        if !self.nudging {
            if working_idle_minutes(self.last_activity, now) >= period as i64 {
                self.nudging = true;
                self.nudge_at = Instant::now();
                let size = self.badge_size();
                self.last_size = Vec2::ZERO;
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            }
        } else if self.nudge_at.elapsed().as_secs() >= 15 * 60 {
            // не отписался — поднимаем снова
            self.nudge_at = Instant::now();
        }

        // Пока не отписался — раз в N секунд плашка перескакивает в центр
        // экрана. Идёт созвон (микрофон занят) — не мешаем.
        if self.nudging && self.st.jump_center {
            let step = self.st.jump_secs.max(5) as u64;
            if self.last_jump.elapsed().as_secs() >= step {
                if self.mic_tick.elapsed().as_secs() >= 2 {
                    self.mic_busy = win::mic_busy();
                    self.mic_tick = Instant::now();
                }
                if !(self.st.jump_skip_mic && self.mic_busy) {
                    self.jump_to_center(ctx);
                }
                self.last_jump = Instant::now();
            }
        } else if self.jump_home.is_some() {
            if let Some(p) = self.jump_home.take() {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(p));
            }
        }

        if self.nudging {
            ctx.request_repaint();
        }
        self.nudge_flag.store(self.nudging, Ordering::Relaxed);

    }

    /// Поставить плашку в центр рабочей области её монитора.
    fn jump_to_center(&mut self, ctx: &egui::Context) {
        let rect = ctx.input(|i| i.viewport().outer_rect);
        let Some(rect) = rect else { return };
        if self.jump_home.is_none() {
            self.jump_home = Some(rect.min);
        }
        let c = rect.center();
        if let Some((x0, y0, x1, y1)) = win::work_area_at(c.x as i32, c.y as i32) {
            let pos = egui::pos2(
                (x0 + x1) as f32 / 2.0 - rect.width() / 2.0,
                (y0 + y1) as f32 / 2.0 - rect.height() / 2.0,
            );
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
        }
    }

    /// Сторож файла CRM: перечитывает, когда файл изменился снаружи.
    fn refresh_crm(&mut self) {
        let Some(p) = self.st.crm_path.clone() else {
            return;
        };
        let path = std::path::PathBuf::from(&p);
        let stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if stamp.is_some() && stamp == self.crm_stamp {
            return;
        }
        self.crm_stamp = stamp;
        match crm::read(&path) {
            Ok(c) => self.crm = c,
            Err(e) => self.note = e,
        }
    }

    /// Вливает накопленный факт часов в файл CRM: каждая задача получает
    /// сумму по всем записям и журнал приходов. Часы складываются, а не
    /// перезаписываются: сумма считается заново по нашим записям.
    fn sync_crm(&mut self) -> Result<String, String> {
        let Some(p) = self.st.crm_path.clone() else {
            return Err("файл CRM не выбран в настройках".into());
        };
        let path = std::path::PathBuf::from(&p);
        let all = load();
        let facts = build_facts(&all);
        if facts.is_empty() {
            return Err("нет записей, привязанных к задачам CRM".into());
        }

        let res = crm::write_facts(&path, &facts, 3);
        self.crm_stamp = None;
        self.refresh_crm();
        res.map(|(n, msg)| format!("{msg} (записей в журнале: {n})"))
    }

    fn commit(&mut self, ctx: &egui::Context) {
        // «внутреннее» всегда идёт на клиента «Внутреннее» — одной карточкой в канбане
        if self.internal {
            self.tag = "Внутреннее".to_string();
        }
        let client = self.tag.trim().to_string();
        // клиент обязателен: без него запись не пишем
        if self.tag.trim().is_empty() {
            self.note = "Укажи клиента: без него запись не сохраняется".into();
            return;
        }
        if let Some(id) = self.edit_id {
            let mut all = load();
            for e in all.iter_mut() {
                if e.id == id {
                    e.minutes = self.minutes;
                    e.tag = self.tag.trim().to_string();
                    e.what = self.what.trim().to_string();
                    e.crm_card = self.sel_card.clone();
                    e.crm_item = self.sel_item.clone();
                    e.internal = self.internal;
                }
            }
            save_all(&all);
        } else {
            let start = Local::now() - Duration::minutes(self.minutes);
            let mut crm_card = self.sel_card.clone();
            let mut crm_item = self.sel_item.clone();
            // не привязано к задаче — создаём её в канбане и сразу пишем id в запись
            if crm_item.is_empty() && KANBAN {
                if let Some(p) = self.st.crm_path.clone() {
                    if !p.is_empty() {
                        match crm::auto_task(
                            std::path::Path::new(&p),
                            &client,
                            self.what.trim(),
                            &self.st.auto_icon,
                        ) {
                            Ok((cid, iid)) => {
                                crm_card = cid;
                                crm_item = iid;
                            }
                            Err(e) => self.note = e,
                        }
                    }
                }
            }
            append(&Entry {
                id: new_id(),
                started: start.format("%Y-%m-%d %H:%M").to_string(),
                minutes: self.minutes,
                internal: self.internal,
                tag: client.to_string(),
                what: self.what.trim().to_string(),
                source: "manual".into(),
                crm_card,
                crm_item,
            });
        }
        self.what.clear();
        self.edit_id = None;
        self.last_activity = Local::now();
        self.nudging = false;
        self.refresh();
        if KANBAN {
            if let Some(p) = self.st.crm_path.clone() {
                if !p.is_empty() {
                    if let Err(e) = self.sync_crm() {
                        self.note = e;
                    }
                }
            }
        }
        self.set_view(ctx, View::Badge);
    }

    fn delete_current(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.edit_id {
            let all: Vec<Entry> = load().into_iter().filter(|e| e.id != id).collect();
            save_all(&all);
        }
        self.what.clear();
        self.edit_id = None;
        self.refresh();
        self.set_view(ctx, View::Badge);
    }

    fn start_edit(&mut self, ctx: &egui::Context, e: &Entry) {
        self.edit_id = Some(e.id);
        self.edit_started = e.started.clone();
        self.minutes = e.minutes;
        self.tag = e.tag.clone();
        self.internal = e.internal;
        self.what = e.what.clone();
        self.sel_card = e.crm_card.clone();
        self.sel_item = e.crm_item.clone();
        self.set_view(ctx, View::Panel);
    }

    fn set_view(&mut self, ctx: &egui::Context, v: View) {
        let prev = self.view;
        // уходя с кругляша — запоминаем его место, чтобы вернуть после формы.
        // Во время напоминания окно стоит в центре экрана, поэтому правильное
        // место — jump_home (куда плашка прыгнула изначально).
        if prev == View::Badge && v != View::Badge {
            let home = self
                .jump_home
                .take()
                .or(self.badge_pos)
                .or_else(|| ctx.input(|i| i.viewport().outer_rect.map(|r| r.min)));
            // home_pos — куда вернуть кругляш; badge_pos — от чего раскрывать форму
            self.home_pos = home;
            self.badge_pos = home;
        }
        // размер формы, до которого дотянули руками — запоминаем на будущее
        if prev == View::Panel && v != View::Panel {
            if let Some(r) = ctx.input(|i| i.viewport().inner_rect) {
                if r.width() >= 300.0 && r.height() >= 300.0 {
                    self.st.panel_w = r.width();
                    self.st.panel_h = r.height();
                    let _ = self.st.save();
                }
            }
        }

        self.view = v;
        let size = match v {
            View::Badge => self.badge_size(),
            View::Panel => Vec2::new(
                self.st.panel_w.max(340.0),
                self.st.panel_h.max(420.0),
            ),
            View::Settings => SETTINGS,
        };
        self.last_size = Vec2::ZERO;
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        // форму тянем за угол как обычное окно, кругляш — нет
        ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(v != View::Badge));

        if v == View::Settings {
            self.since_text = iso_to_ru(&self.st.sum_since);
            if self.since_text.is_empty() {
                self.since_text = Local::now().format("%d.%m.%Y").to_string();
            }
        }

        if v == View::Badge {
            // кругляш возвращается ровно туда, где стоял до формы
            if let Some(p) = self.home_pos.take().or(self.badge_pos.take()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(p));
            }
        } else {
            // раскрываемся от места кругляша, а не от того, где окно оказалось
            let base = self
                .badge_pos
                .or_else(|| ctx.input(|i| i.viewport().outer_rect.map(|r| r.min)));
            match base {
                Some(b) => {
                    let p = self.fit_pos(ctx, b, size);
                    self.badge_pos = Some(p);
                    self.place_hold = 10;
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(p));
                }
                None => self.place_within_monitor(ctx, size),
            }
        }
    }

    /// Ставит окно формы так, чтобы оно целиком уместилось в мониторе, где сейчас кругляш.
    /// Если у правого края — сдвигаем влево, у нижнего — вверх.
    /// Подтянуть позицию окна, чтобы оно влезло в рабочий стол своего монитора.
    fn fit_pos(&self, _ctx: &egui::Context, base: egui::Pos2, size: Vec2) -> egui::Pos2 {
        let half = (self.st.badge_size * 0.5) as i32;
        let cx = base.x as i32 + half;
        let cy = base.y as i32 + half;
        let Some(area) = win::work_area_at(cx, cy) else {
            return base;
        };
        clamp_into(base, size, area)
    }

    fn place_within_monitor(&mut self, ctx: &egui::Context, size: Vec2) {
        let Some(cur) = ctx.input(|i| i.viewport().outer_rect.map(|r| r.min)) else {
            return;
        };
        let half = (self.st.badge_size * 0.5) as i32;
        let center_x = cur.x as i32 + half;
        let center_y = cur.y as i32 + half;
        let Some((left, top, right, bottom)) = win::work_area_at(center_x, center_y) else {
            return;
        };

        let mut nx = cur.x as i32;
        let mut ny = cur.y as i32;
        if nx + size.x as i32 > right {
            nx = right - size.x as i32;
        }
        if ny + size.y as i32 > bottom {
            ny = bottom - size.y as i32;
        }
        if nx < left {
            nx = left;
        }
        if ny < top {
            ny = top;
        }

        if (nx, ny) != (cur.x as i32, cur.y as i32) {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
                nx as f32, ny as f32,
            )));
        }
    }

    /// Задан план месяца и не отключена полоса — значит рисуем дугу и цифру.
    fn plan_arc_on(&self) -> bool {
        self.st.plan_hours > 0 && self.st.plan_arc
    }

    fn badge_size(&self) -> Vec2 {
        let d = self.st.badge_size;
        let top = self.top_band();
        let mut bottom = 0.0;
        if self.running.is_some() && self.st.time_under {
            bottom += TIME_BAND;
        }
        if self.nudging {
            bottom += NUDGE_BAND;
        }
        if self.plan_arc_on() {
            bottom += PLAN_BAND;
        }
        Vec2::new(d, d + top + bottom)
    }

    fn fmt_elapsed(secs: u64) -> String {
        if secs >= 3600 {
            format!(
                "{}:{:02}:{:02}",
                secs / 3600,
                (secs % 3600) / 60,
                secs % 60
            )
        } else {
            format!("{:02}:{:02}", secs / 60, secs % 60)
        }
    }

    fn start_timer(&mut self, ctx: &egui::Context) {
        self.running = Some(Instant::now());
        self.edit_id = None;
        self.what.clear();
        self.last_activity = Local::now();
        self.nudging = false;
        let size = self.badge_size();
        self.last_size = Vec2::ZERO;
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
    }

    /// Стоп и форма: минуты посчитаны, остаётся написать, что делал.
    fn stop_timer(&mut self, ctx: &egui::Context) {
        if let Some(t) = self.running.take() {
            let secs = t.elapsed().as_secs();
            self.minutes = ((secs + 30) / 60).max(1) as i64;
        }
        self.edit_id = None;
        self.set_view(ctx, View::Panel);
    }

    fn ensure_avatar(&mut self, ctx: &egui::Context) {
        if self.avatar.is_some() {
            return;
        }
        let Some(path) = self.st.avatar.clone() else {
            return;
        };
        if let Ok(img) = image::open(&path) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let ci = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
            self.avatar = Some(ctx.load_texture("avatar", ci, egui::TextureOptions::LINEAR));
            self.avatar_src = (w as f32, h as f32);
        }
    }

    fn handle_menu(&mut self, ctx: &egui::Context) {
        let ids: Vec<String> = {
            let mut g = self.pending.lock().unwrap();
            std::mem::take(&mut *g)
        };
        for id in ids {
            match id.as_str() {
                "quit" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                "settings" => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    self.set_view(ctx, View::Settings);
                }
                "open" => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    self.edit_id = None;
                    self.set_view(ctx, View::Panel);
                }
                "kanban" => {
                    if self.web_port == 0 {
                        self.note = "Сервер канбана не поднялся".into();
                    } else {
                        let url = format!("http://127.0.0.1:{}/", self.web_port);
                        let _ = std::process::Command::new("cmd")
                            .args(["/C", "start", "", &url])
                            .spawn();
                    }
                }
                _ => {}
            }
        }
    }

    /// Один раз достаёт оконный дескриптор: без него не убрать рамку и тень.
    fn grab_window(&mut self, frame: &eframe::Frame) {
        if self.hwnd != 0 {
            return;
        }
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(h) = frame.window_handle() {
            if let RawWindowHandle::Win32(w) = h.as_raw() {
                self.hwnd = w.hwnd.get() as usize;
                let h = win::make(w.hwnd.get() as *mut core::ffi::c_void);
                win::no_shadow(h);
            }
        }
    }

    fn paint_avatar(&self, painter: &egui::Painter, center: egui::Pos2, r: f32) {
        let Some(tex) = &self.avatar else {
            return;
        };
        let (w, h) = self.avatar_src;
        let m = w.min(h);
        let uw = 0.5 * m / w.max(1.0);
        let uh = 0.5 * m / h.max(1.0);
        let n = 64usize;
        let mut mesh = egui::Mesh::with_texture(tex.id());
        mesh.vertices.push(egui::epaint::Vertex {
            pos: center,
            uv: egui::pos2(0.5, 0.5),
            color: Color32::WHITE,
        });
        for i in 0..=n {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            let (s, c) = a.sin_cos();
            mesh.vertices.push(egui::epaint::Vertex {
                pos: center + egui::vec2(c, s) * r,
                uv: egui::pos2(0.5 + uw * c, 0.5 + uh * s),
                color: Color32::WHITE,
            });
        }
        for i in 1..=n as u32 {
            mesh.indices.extend([0, i, i + 1]);
        }
        painter.add(egui::Shape::mesh(mesh));
    }

    fn badge(&mut self, ui: &mut egui::Ui) {
        let full = ui.max_rect();
        let d = self.st.badge_size;
        let top = self.top_band();
        let circle =
            egui::Rect::from_min_size(full.min + egui::vec2(0.0, top), egui::vec2(d, d));
        let center = circle.center();
        let r = d * 0.5 - 1.0;
        let resp = ui.interact(circle, ui.scope_id().with("badge"), Sense::click_and_drag());

        let running_secs = self.running.map(|t| t.elapsed().as_secs());
        let fill = if running_secs.is_some() { RUNNING } else { CIRCLE };

        // полоса сверху: сколько часов записано за выбранный период
        if top > 0.0 {
            let txt = if self.sum_text.is_empty() {
                "0:00 ч".to_string()
            } else {
                self.sum_text.clone()
            };
            let tp = egui::pos2(full.min.x + d * 0.5, full.min.y + top * 0.5);
            let plate = egui::Rect::from_center_size(tp, egui::vec2(d, top - 2.0));
            ui.painter()
                .rect_filled(plate, 6.0, Color32::from_black_alpha(195));
            ui.painter().text(
                tp,
                egui::Align2::CENTER_CENTER,
                txt,
                egui::FontId::proportional(13.0),
                Color32::WHITE,
            );
        }

        ui.painter().circle_filled(center, r, fill);
        if self.avatar.is_some() {
            self.paint_avatar(ui.painter(), center, r);
        } else {
            // Логотип — тот же, что в трее: тёмный круг с зелёной точкой в центре.
            // Когда идёт отсчёт, фон уже зелёный, поэтому точка светлее.
            let dot = if running_secs.is_some() {
                Color32::from_rgb(220, 245, 220)
            } else {
                Color32::from_rgb(76, 175, 80)
            };
            ui.painter().circle_filled(center, r * 0.35, dot);
        }

        // Дуга к плану месяца: весь круг = план, риска = норма на сегодня.
        if self.plan_arc_on() {
            let plan_min = (self.st.plan_hours * 60) as f32;
            let fact = self.plan_fact.max(0) as f32;
            let norm = self.plan_norm.max(0) as f32;
            let w = 6.0;
            let ra = r - w * 0.5 - 1.5;
            let start = -std::f32::consts::FRAC_PI_2;
            let full = std::f32::consts::TAU;
            let f = (fact / plan_min).clamp(0.0, 1.0);
            if f > 0.0 {
                let color = if fact >= norm { ARC_OK } else { ARC_LOW };
                // тёмная окантовка: на светлом фото серую дугу иначе не видно
                paint_arc(
                    ui.painter(),
                    center,
                    ra,
                    start,
                    start + full * f,
                    w + 3.0,
                    Color32::from_black_alpha(120),
                );
                paint_arc(ui.painter(), center, ra, start, start + full * f, w, color);
            }
            let n = (norm / plan_min).clamp(0.0, 1.0);
            if plan_min > 0.0 {
                let a = start + full * n;
                let (sin, cos) = (a.sin(), a.cos());
                let p0 = egui::pos2(center.x + (ra - w * 0.5 - 1.0) * cos,
                                    center.y + (ra - w * 0.5 - 1.0) * sin);
                let p1 = egui::pos2(center.x + (ra + w * 0.5 + 1.0) * cos,
                                    center.y + (ra + w * 0.5 + 1.0) * sin);
                ui.painter().line_segment([p0, p1], egui::Stroke::new(2.5, ARC_MARK));
            }
        }

        // напоминание: плавно мигающая красная обводка — внутри круга, чтобы не обрезалась краем окна
        if self.nudging {
            let t = ui.input(|i| i.time) as f32;
            let k = ((t * 7.3).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
            // Красная пелена поверх аватарки: мигает от 1/4 до 2/3 плотности,
            // не даёт глазу отдохнуть, но лицо ещё видно.
            // Всё рисуем внутри круга с отступом 3 px от края окна:
            // раньше кольцо упиралось в край и выглядело обрезанным.
            // Окно уже круга на толщину невидимой рамки, поэтому запас 7 px:
            // кольцо упиралось в край и выглядело обрезанным.
            let rin = (r - 7.0).max(4.0);
            ui.painter().circle_filled(
                center,
                rin,
                Color32::from_rgba_unmultiplied(220, 25, 25, (90.0 + 100.0 * k) as u8),
            );
            let width = rin * (0.16 + 0.12 * k);
            ui.painter().circle_stroke(
                center,
                rin - width * 0.5,
                egui::Stroke::new(width, Color32::from_rgba_unmultiplied(255, 40, 40, 240)),
            );
        }

        match running_secs {
            Some(secs) => {
                let txt = Self::fmt_elapsed(secs);
                let under = self.st.time_under && full.height() > d + 2.0;
                if under {
                    let tp = egui::pos2(center.x, d + 12.0);
                    let plate = egui::Rect::from_center_size(tp, egui::vec2(70.0, 20.0));
                    ui.painter()
                        .rect_filled(plate, 6.0, Color32::from_black_alpha(185));
                    ui.painter().text(
                        tp,
                        egui::Align2::CENTER_CENTER,
                        txt,
                        egui::FontId::proportional(15.0),
                        Color32::WHITE,
                    );
                } else {
                    let (pos, size) = if self.avatar.is_some() {
                        (egui::pos2(center.x, center.y + r * 0.55), r * 0.30)
                    } else {
                        (center, r * 0.42)
                    };
                    ui.painter().text(
                        pos,
                        egui::Align2::CENTER_CENTER,
                        txt,
                        egui::FontId::proportional(size),
                        Color32::WHITE,
                    );
                }
            }
            None => {
                // Когда таймер стоит, в круге ничего не пишем: сумму часов показывает
                // полоса сверху, а сам круг — логотип (или аватар).
            }
        }

        // подпись плана под кругом: «184 ч · план»
        if self.plan_arc_on() {
            let y = top
                + d
                + if self.running.is_some() && self.st.time_under {
                    TIME_BAND
                } else {
                    0.0
                }
                + PLAN_BAND * 0.5;
            ui.painter().text(
                egui::pos2(center.x, y),
                egui::Align2::CENTER_CENTER,
                format!("{} ч · план", self.st.plan_hours),
                egui::FontId::proportional(12.0),
                Color32::from_rgb(190, 190, 190),
            );
        }

        if self.nudging {
            let bar = egui::Rect::from_min_size(
                egui::pos2(full.min.x, full.min.y + top + d + 2.0),
                egui::vec2(d, NUDGE_BAND - 6.0),
            );
            let gap = 4.0;
            let bw = (bar.width() - gap) / 2.0;
            let left = egui::Rect::from_min_size(bar.min, egui::vec2(bw, bar.height()));
            let right = egui::Rect::from_min_size(
                egui::pos2(bar.min.x + bw + gap, bar.min.y),
                egui::vec2(bw, bar.height()),
            );
            ui.painter()
                .rect_filled(left, 6.0, Color32::from_rgb(46, 125, 50));
            ui.painter()
                .rect_filled(right, 6.0, Color32::from_rgb(72, 76, 84));
            ui.painter().text(
                left.center(),
                egui::Align2::CENTER_CENTER,
                "Записать",
                egui::FontId::proportional(11.0),
                Color32::WHITE,
            );
            ui.painter().text(
                right.center(),
                egui::Align2::CENTER_CENTER,
                "Отложить",
                egui::FontId::proportional(11.0),
                Color32::WHITE,
            );

            let b1 = ui.interact(left, ui.scope_id().with("nudge-write"), Sense::click());
            let b2 = ui.interact(right, ui.scope_id().with("nudge-snooze"), Sense::click());
            if b1.clicked() {
                self.nudging = false;
                self.nudge_test = false;
                self.edit_id = None;
                self.set_view(ui.ctx(), View::Panel);
            } else if b2.clicked() {
                self.nudging = false;
                self.nudge_test = false;
                self.snooze_until =
                    Some(Instant::now() + std::time::Duration::from_secs(15 * 60));
                let size = self.badge_size();
                self.last_size = Vec2::ZERO;
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            }
        }

        if resp.dragged() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        } else if resp.clicked() || resp.secondary_clicked() {
            if self.running.is_some() {
                self.stop_timer(ui.ctx());
            } else if resp.clicked() {
                self.start_timer(ui.ctx());
            } else {
                self.edit_id = None;
                self.set_view(ui.ctx(), View::Panel);
            }
        }
    }

    fn shell(ui: &mut egui::Ui, id: &'static str) -> egui::Rect {
        let full = ui.max_rect();
        ui.painter().rect_filled(full.expand(2.0), 0.0, BG);
        let head = egui::Rect::from_min_size(full.min, egui::vec2(full.width(), HEAD));
        let drag = ui.interact(head, ui.scope_id().with(id), Sense::drag());
        if drag.dragged() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        full
    }

    /// Ручка размера окна: правый нижний угол и края формы. Работает через
    /// Context и слой Foreground, поэтому не зависит от раскладки содержимого.
    fn resize_grip(&mut self, ctx: &egui::Context) {
        if self.view != View::Panel {
            self.grip = None;
            return;
        }
        let screen = ctx.content_rect();
        let zone = 12.0;
        let pos = ctx.input(|i| i.pointer.interact_pos());
        let (mut on_r, mut on_b) = (false, false);
        if let Some(p) = pos {
            on_r = screen.right() - p.x <= zone;
            on_b = screen.bottom() - p.y <= zone;
        }
        let hot = self.grip.is_some() || (on_r && on_b);

        // курсор подсказывает, что тут можно тянуть
        if self.grip.is_some() || on_r && on_b {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
        } else if on_r {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        } else if on_b {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }

        if ctx.input(|i| i.pointer.primary_pressed()) && (on_r || on_b) {
            self.grip = Some((on_r, on_b));
        }
        if !ctx.input(|i| i.pointer.primary_down()) {
            if self.grip.take().is_some() {
                if let Some(r) = ctx.input(|i| i.viewport().inner_rect) {
                    self.st.panel_w = r.width();
                    self.st.panel_h = r.height();
                    let _ = self.st.save();
                }
            }
        }
        if let Some((r, b)) = self.grip {
            let d = ctx.input(|i| i.pointer.delta());
            let cur = ctx
                .input(|i| i.viewport().inner_rect.map(|x| x.size()))
                .unwrap_or(egui::vec2(380.0, 540.0));
            let ns = egui::vec2(
                if r { (cur.x + d.x).clamp(340.0, 1800.0) } else { cur.x },
                if b { (cur.y + d.y).clamp(420.0, 1400.0) } else { cur.y },
            );
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(ns));
            ctx.request_repaint();
        }

        // сам значок: три чёрточки в правом нижнем углу
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("rz_grip_mark"),
        ));
        let col = if hot {
            egui::Color32::from_rgb(235, 235, 235)
        } else {
            egui::Color32::from_rgb(150, 150, 150)
        };
        let (right, bottom) = (screen.right() - 3.0, screen.bottom() - 3.0);
        for i in 0..3 {
            let o = 4.0 + i as f32 * 4.0;
            painter.line_segment(
                [
                    egui::pos2(right - o, bottom),
                    egui::pos2(right, bottom - o),
                ],
                egui::Stroke::new(1.4, col),
            );
        }
    }

    fn panel(&mut self, ui: &mut egui::Ui) {
        let mut close = false;
        let mut commit = false;
        let mut del = false;
        let mut open_edit: Option<Entry> = None;
        Self::shell(ui, "head1");

        let editing = self.edit_id.is_some();
        egui::Frame::NONE
            .fill(BG)
            .inner_margin(10.0)
            .show(ui, |ui| {
                ui.spacing_mut().text_edit_width = ui.available_width();
                ui.spacing_mut().item_spacing.y = 6.0;

                ui.horizontal(|ui| {
                    let title = if editing { "Правка записи" } else { "Запись" };
                    ui.heading(title);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("X").clicked() {
                            close = true;
                        }
                    });
                });
                ui.separator();

                if editing {
                    ui.label(format!("Начало: {}", fmt_dt(&self.edit_started)));
                    ui.add_space(2.0);
                }

                if ui
                    .checkbox(&mut self.internal, "Внутреннее — в оплачиваемые часы не идёт")
                    .changed()
                    && self.internal
                    && self.tag.trim().is_empty()
                {
                    self.tag = "Внутреннее".to_string();
                }
                if self.internal {
                    ui.label("Клиент: Внутреннее");
                } else {
                    ui.label("Тег / клиент:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tag)
                            .desired_width(ui.available_width()),
                    );
                }

                // ---- подсказки клиентов из мини-CRM ----
                // Список не жёсткий: пишешь что угодно, совпадения предлагаются.
                if !self.crm.companies.is_empty() && !self.tag.trim().is_empty() {
                    let hits = match_clients(&self.crm.companies, &self.tag);
                    if !hits.is_empty() {
                        let mut picked: Option<String> = None;
                        ui.horizontal_wrapped(|ui| {
                            for h in &hits {
                                if ui.small_button(h).clicked() {
                                    picked = Some(h.clone());
                                }
                            }
                        });
                        if let Some(p) = picked {
                            self.tag = p;
                            self.sel_card.clear();
                            self.sel_item.clear();
                        }
                    }
                }

                let cards: Vec<crm::Card> = if KANBAN {
                    self.crm.cards_of(&self.tag).into_iter().cloned().collect()
                } else {
                    Vec::new()
                };
                if !cards.is_empty() {
                    if self.sel_card.is_empty()
                        || !cards.iter().any(|c| c.id == self.sel_card)
                    {
                        self.sel_card = cards[0].id.clone();
                        self.sel_item.clear();
                    }
                    // если выбранную карточку убрали снаружи — показываем первую
                    let card = cards
                        .iter()
                        .find(|c| c.id == self.sel_card)
                        .cloned()
                        .unwrap_or_else(|| cards[0].clone());
                    let mut new_item: Option<String> = None;
                    let mut new_card: Option<String> = None;
                    ui.horizontal(|ui| {
                        ui.label("Задача:");
                        let cur = card
                            .items
                            .iter()
                            .find(|i| i.id == self.sel_item)
                            .map(|i| i.task.clone())
                            .unwrap_or_else(|| "—".into());
                        egui::ComboBox::from_id_salt("crm_item")
                            .width(ui.available_width() - 8.0)
                            .selected_text(cur)
                            .show_ui(ui, |ui| {
                                ui.set_max_width(360.0);
                                if ui
                                    .selectable_label(self.sel_item.is_empty(), "— без задачи —")
                                    .clicked()
                                {
                                    new_item = Some(String::new());
                                }
                                for it in &card.items {
                                    let label = if it.plan > 0.0 {
                                        format!("{} ({:.1} ч план)", it.task, it.plan)
                                    } else {
                                        it.task.clone()
                                    };
                                    let resp = ui.add(
                                        egui::Button::selectable(
                                            self.sel_item == it.id,
                                            label,
                                        )
                                        // длинное название переносим, а не режем:
                                        // список задач читается целиком
                                        .wrap_mode(egui::TextWrapMode::Wrap),
                                    );
                                    let clicked = resp.clicked();
                                    // полное название — в подсказке
                                    resp.on_hover_ui(|ui| {
                                        ui.set_max_width(340.0);
                                        ui.label(
                                            egui::RichText::new(&it.task).size(12.0),
                                        );
                                        if it.plan > 0.0 {
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "план {:.1} ч",
                                                    it.plan
                                                ))
                                                .size(11.0)
                                                .color(Color32::from_rgb(170, 170, 180)),
                                            );
                                        }
                                    });
                                    if clicked {
                                        new_item = Some(it.id.clone());
                                    }
                                }
                            });
                    });
                    if cards.len() > 1 {
                        ui.horizontal(|ui| {
                            ui.label("Карточка:");
                            egui::ComboBox::from_id_salt("crm_card")
                                .width(ui.available_width() - 8.0)
                                .selected_text(format!("{} — {}", card.stage, card.deadline))
                                .show_ui(ui, |ui| {
                                    for c in &cards {
                                        let t = format!(
                                            "{} — {}",
                                            c.stage,
                                            if c.deadline.is_empty() {
                                                "без срока"
                                            } else {
                                                c.deadline.as_str()
                                            }
                                        );
                                        if ui.selectable_label(c.id == self.sel_card, t).clicked()
                                        {
                                            new_card = Some(c.id.clone());
                                        }
                                    }
                                });
                        });
                    }
                    if let Some(i) = new_item {
                        self.sel_item = i;
                    }
                    if let Some(c) = new_card {
                        self.sel_card = c;
                        self.sel_item.clear();
                    }
                    if let Some((dl, days)) = self.crm.nearest_deadline(&self.tag) {
                        let color = if days < 0 {
                            Color32::from_rgb(235, 90, 90)
                        } else if days <= 2 {
                            Color32::from_rgb(235, 175, 70)
                        } else {
                            Color32::from_rgb(140, 200, 140)
                        };
                        ui.colored_label(color, format!("Срок: {dl} ({} дн.)", days));
                    }
                }

                ui.add_space(4.0);
                ui.label("Сколько минут:");
                ui.horizontal_wrapped(|ui| {
                    for m in [15, 30, 45, 60, 90, 120] {
                        let sel = self.minutes == m;
                        if ui.selectable_label(sel, format!("{}", m)).clicked() {
                            self.minutes = m;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Точно:");
                    ui.add(
                        egui::DragValue::new(&mut self.minutes)
                            .range(1..=1440)
                            .suffix(" мин"),
                    );
                });

                ui.add_space(4.0);
                ui.label("Что сделал:");
                // поле растёт вместе с окном: минимум 3 строки, дальше — доля остатка
                let field_h = (ui.available_height() * 0.30).clamp(64.0, 320.0);
                let te = ui.add_sized(
                    egui::vec2(ui.available_width(), field_h),
                    egui::TextEdit::multiline(&mut self.what).desired_width(f32::INFINITY),
                );
                if te.has_focus() {
                    let (enter, shift) = ui.input(|i| {
                        (
                            i.key_pressed(egui::Key::Enter),
                            i.modifiers.shift,
                        )
                    });
                    let want = if self.st.enter_saves {
                        enter && !shift
                    } else {
                        enter && shift
                    };
                    if want {
                        if self.what.ends_with('\n') {
                            self.what.pop();
                        }
                        commit = true;
                    }
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Сохранить").clicked() {
                        commit = true;
                    }
                    if editing && ui.button("Удалить").clicked() {
                        del = true;
                    }
                });

                ui.separator();
                ui.horizontal(|ui| {
                    for p in [Period::Today, Period::Week, Period::Month] {
                        if ui.selectable_label(self.period == p, p.name()).clicked()
                            && self.period != p
                        {
                            self.period = p;
                            // без этого список и сумма оставались от прошлого периода
                            self.refresh();
                        }
                    }
                    ui.label(format!(
                        "{} ч {} м",
                        self.total / 60,
                        self.total % 60
                    ));
                });

                // Норма периода: сколько должно быть расписано к сегодняшнему дню.
                if self.st.plan_hours > 0 {
                    let (from, to) = self.period_range();
                    let p0 = period_start(&self.st, to);
                    let norm =
                        norm_minutes_rounded(self.st.plan_hours, p0, period_end(p0), from, to);
                    ui.horizontal(|ui| {
                        // обе цифры округлены по математике: 29 мин -> 0, 31 мин -> 1 ч.
                        // Сравнение тоже по округлённым: 5 ч 40 м против 6 ч — это «5 / 6».
                        let h = round_hours(self.total);
                        let hn = round_hours(norm);
                        let left_h = hn - h;
                        ui.label(format!("{h} ч / {hn} ч"));
                        if h >= hn {
                            ui.colored_label(ARC_OK, "норма закрыта");
                        } else if left_h <= 1 && (norm - self.total) < 40 {
                            let _ = ui.colored_label(
                                Color32::from_rgb(170, 170, 170),
                                "чуть-чуть не дотянул",
                            );
                        } else {
                            let tip = format!("не хватает {left_h} ч");
                            let _ = ui.colored_label(Color32::from_rgb(170, 170, 170), tip);
                        }
                    });
                    // полоска: оплаченные и внутренние часы внутри нормы
                    let paid: i64 = self
                        .rows
                        .iter()
                        .filter(|e| !e.internal)
                        .map(|e| e.minutes)
                        .sum();
                    let inner: i64 = self
                        .rows
                        .iter()
                        .filter(|e| e.internal)
                        .map(|e| e.minutes)
                        .sum();
                    let w = ui.available_width().min(360.0);
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 6.0), Sense::hover());
                    ui.painter().rect_filled(rect, 2.0, Color32::from_rgb(48, 48, 48));
                    let k = |m: i64| (m as f32 / norm.max(1) as f32).clamp(0.0, 1.0);
                    let mut x = rect.left();
                    let w1 = rect.width() * k(paid);
                    if w1 > 0.0 {
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(rect.min, egui::vec2(w1, rect.height())),
                            2.0,
                            Color32::from_rgb(95, 212, 122),
                        );
                        x += w1;
                    }
                    let w2 = (rect.width() * k(inner)).min(rect.right() - x);
                    if w2 > 0.0 {
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(
                                egui::pos2(x, rect.top()),
                                egui::vec2(w2, rect.height()),
                            ),
                            2.0,
                            Color32::from_rgb(122, 92, 214),
                        );
                    }
                }

                // история забирает остаток высоты: тянешь окно выше — видно больше дней
                let hist_h = (ui.available_height() - 22.0).max(80.0);
                egui::ScrollArea::vertical()
                    .max_height(hist_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        // иначе длинная строка «что делал» растягивает форму
                        // и карточка ввода уезжает за край окна
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                        let w = ui.available_width();
                        for e in &self.rows {
                            let text = format!(
                                "{}  {}  {} мин  {}",
                                fmt_dt(&e.started),
                                e.tag,
                                e.minutes,
                                short_text(&e.what, 70)
                            );
                            // полный текст — в подсказке по наведению
                            // egui сам переносит по ширине подсказки
                            let full = format!(
                                "{}   {}   {} мин{}\n{}",
                                fmt_dt(&e.started),
                                e.tag,
                                e.minutes,
                                if e.internal { " · внутреннее" } else { "" },
                                e.what
                            );
                            let r = ui
                                .allocate_ui_with_layout(
                                    egui::vec2(w, 0.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Button::selectable(
                                                self.edit_id == Some(e.id),
                                                text,
                                            )
                                            .truncate(),
                                        )
                                    },
                                )
                                .inner
                                .on_hover_ui(|ui| {
                                    ui.set_max_width(340.0);
                                    ui.label(
                                        egui::RichText::new(&full)
                                            .size(12.0)
                                            .color(Color32::from_rgb(235, 235, 240)),
                                    );
                                });
                            if r.clicked() {
                                open_edit = Some(e.clone());
                            }
                        }
                    });
            });

        if commit {
            self.commit(ui.ctx());
        } else if del {
            self.delete_current(ui.ctx());
        } else if let Some(e) = open_edit {
            self.start_edit(ui.ctx(), &e);
        } else if close {
            self.edit_id = None;
            self.set_view(ui.ctx(), View::Badge);
        }
    }

    /// Выгрузка за текущий отчётный период (от даты начала до сегодня).
    fn do_export_period(&mut self, as_md: bool) {
        let today = Local::now().date_naive();
        let p0 = period_start(&self.st, today);
        let from_s = p0.format("%Y-%m-%d").to_string();
        let to_s = today.format("%Y-%m-%d").to_string();
        let name = format!("{from_s}_{to_s}");
        let r = if as_md {
            export_md_range(&from_s, &to_s, &name)
        } else {
            export_csv_range(&from_s, &to_s, &name)
        };
        self.note = match r {
            Ok(p) => format!("готово: {p}"),
            Err(e) => e,
        };
    }

    fn do_export(&mut self, year: i32, month: u32, as_md: bool) {
        let r = if as_md {
            export_md(year, month)
        } else {
            export_csv(year, month)
        };
        self.note = match r {
            Ok(p) => format!("готово: {p}"),
            Err(e) => e,
        };
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let mut close = false;
        Self::shell(ui, "head2");

        egui::Frame::NONE
            .fill(BG)
            .inner_margin(12.0)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.heading("Настройки");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("X").clicked() {
                            close = true;
                        }
                    });
                });
                ui.separator();

                // Форма выросла: делим на вкладки, низ всегда виден.
                ui.horizontal(|ui| {
                    let tabs: Vec<&str> = if KANBAN {
                        vec!["Вид", "Сумма", "Напоминание", "Канбан"]
                    } else {
                        vec!["Вид", "Сумма", "Напоминание"]
                    };
                    for (i, name) in tabs
                        .iter()
                        .enumerate()
                    {
                        if ui.selectable_label(self.set_tab == i, *name).clicked() {
                            self.set_tab = i;
                        }
                    }
                });
                ui.separator();
                let scroll_h = (ui.available_height() - 48.0).max(120.0);
                egui::ScrollArea::vertical()
                    .max_height(scroll_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                if self.set_tab == 0 {
                ui.label("Аватар:");
                ui.horizontal(|ui| {
                    let name = self
                        .st
                        .avatar
                        .as_ref()
                        .and_then(|p| {
                            std::path::Path::new(p)
                                .file_name()
                                .map(|f| f.to_string_lossy().to_string())
                        })
                        .unwrap_or_else(|| "не выбран".into());
                    ui.label(name);
                    if ui.button("Выбрать…").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("Картинки", &["png", "jpg", "jpeg", "bmp"])
                            .pick_file()
                        {
                            self.st.avatar = Some(p.to_string_lossy().to_string());
                            self.avatar = None;
                        }
                    }
                    if self.st.avatar.is_some() && ui.button("Убрать").clicked() {
                        self.st.avatar = None;
                        self.avatar = None;
                    }
                });

                ui.add_space(4.0);
                ui.add(
                    egui::Slider::new(&mut self.st.badge_size, 64.0..=160.0)
                        .integer()
                        .text("Размер аватара"),
                );

                ui.add_space(4.0);
                ui.checkbox(&mut self.st.autostart, "Запускать при входе в Windows");

                ui.add_space(4.0);
                ui.label("Счётчик времени:");
                ui.radio_value(&mut self.st.time_under, true, "под кругом");
                ui.radio_value(&mut self.st.time_under, false, "внутри круга");

                ui.add_space(4.0);
                ui.checkbox(
                    &mut self.st.enter_saves,
                    "Enter сохраняет, Shift+Enter — новая строка",
                );

                }
                if self.set_tab == 1 {
                ui.add_space(6.0);
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("План на месяц, ч:");
                    if ui
                        .add(
                            egui::DragValue::new(&mut self.st.plan_hours)
                                .range(0..=600)
                                .speed(1.0)
                                .suffix(" ч"),
                        )
                        .changed()
                    {
                        self.recalc_plan(Local::now().date_naive());
                    }
                });
                if self.st.plan_hours > 0 {
                    if ui
                        .checkbox(&mut self.st.plan_arc, "Дуга-цель на кругляше")
                        .changed()
                    {
                        let size = self.badge_size();
                        self.last_size = Vec2::ZERO;
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                    }
                    ui.label(format!(
                        "Норма к сегодня: {} ч {:02} м — план разложен по рабочим дням (пн–пт)",
                        self.plan_norm / 60,
                        self.plan_norm % 60
                    ));
                } else {
                    ui.label("0 — план не задан, дуги нет");
                }
                ui.separator();
                // начало отчётного периода = день, когда закрыл прошлый месяц
                ui.horizontal(|ui| {
                    ui.label("Начало периода:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.since_text)
                                .desired_width(110.0)
                                .hint_text("05.12.2026"),
                        )
                        .changed()
                    {
                        if let Some(iso) = ru_to_iso(&self.since_text) {
                            self.st.sum_since = iso;
                            let today = Local::now().date_naive();
                            self.recalc_plan(today);
                            self.sum_tick =
                                Instant::now() - std::time::Duration::from_secs(60);
                        }
                    }
                });
                {
                    let today = Local::now().date_naive();
                    let p0 = period_start(&self.st, today);
                    ui.small(format!(
                        "период: {} — {}",
                        p0.format("%d.%m.%Y"),
                        period_end(p0).format("%d.%m.%Y")
                    ));
                }
                if ui
                    .checkbox(&mut self.st.sum_show, "Сумма часов сверху над кругляшом")
                    .changed()
                {
                    self.sum_tick = Instant::now() - std::time::Duration::from_secs(60);
                }
                if self.st.sum_show {
                    ui.horizontal(|ui| {
                        ui.label("За период:");
                        if ui
                            .selectable_label(self.st.sum_mode != "since", "сегодня")
                            .clicked()
                            && self.st.sum_mode != "day"
                        {
                            self.st.sum_mode = "day".into();
                            self.sum_tick = Instant::now() - std::time::Duration::from_secs(60);
                        }
                        if ui
                            .selectable_label(self.st.sum_mode == "since", "с даты")
                            .clicked()
                            && self.st.sum_mode != "since"
                        {
                            self.st.sum_mode = "since".into();
                            if self.st.sum_since.trim().is_empty() {
                                self.st.sum_since =
                                    Local::now().format("%Y-%m-%d").to_string();
                            }
                            self.sum_tick = Instant::now() - std::time::Duration::from_secs(60);
                        }
                    });
                }

                }
                if self.set_tab == 2 {
                ui.add_space(6.0);
                ui.separator();
                ui.label("Напоминание «что делал» (рабочие дни 09:00–18:00):");
                ui.add(
                    egui::Slider::new(&mut self.st.remind_minutes, 0..=180)
                        .text("мин без записей (0 — выкл)"),
                );
                if ui
                    .button("Показать напоминание сейчас (проверка)")
                    .clicked()
                {
                    self.set_view(ui.ctx(), View::Badge);
                    self.nudging = true;
                    self.nudge_test = true;
                    self.nudge_at = Instant::now();
                    let size = self.badge_size();
                    self.last_size = Vec2::ZERO;
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                    self.nudge_flag.store(true, Ordering::Relaxed);
                    self.last_activity = Local::now();
                }
                ui.horizontal(|ui| {
                    ui.label("значок авто-задач:");
                    let mut icon = self.st.auto_icon.clone();
                    if ui
                        .add(egui::TextEdit::singleline(&mut icon).desired_width(36.0))
                        .changed()
                    {
                        self.st.auto_icon = icon;
                    }
                    for v in ["🕳️", "🤖", "🐴", "⚡", "🧟"] {
                        if ui.small_button(v).clicked() {
                            self.st.auto_icon = v.to_string();
                        }
                    }
                });

                ui.add_space(6.0);
                ui.separator();
                ui.checkbox(
                    &mut self.st.jump_center,
                    "Пока не записано — прыгать плашкой в центр экрана",
                );
                if self.st.jump_center {
                    ui.horizontal(|ui| {
                        ui.label("каждые");
                        ui.add(
                            egui::DragValue::new(&mut self.st.jump_secs)
                                .range(5..=600)
                                .suffix(" с"),
                        );
                    });
                    ui.checkbox(&mut self.st.jump_skip_mic, "не прыгать, если микрофон занят");
                    let mic = win::mic_busy();
                    ui.colored_label(
                        if mic {
                            Color32::from_rgb(230, 180, 80)
                        } else {
                            Color32::from_rgb(140, 200, 140)
                        },
                        if mic {
                            "микрофон сейчас занят — созвон, прыжков не будет"
                        } else {
                            "микрофон свободен — прыжки будут"
                        },
                    );
                    ui.label(
                        egui::RichText::new(
                            "Занятость микрофона читается из реестра Windows, звук не слушаем",
                        )
                        .small()
                        .weak(),
                    );
                }

                }
                if KANBAN && self.set_tab == 3 {
                ui.add_space(6.0);
                ui.separator();
                ui.label("Канбан клиентов (открывается в браузере):");
                ui.horizontal(|ui| {
                    if self.web_port == 0 {
                        ui.colored_label(Color32::from_rgb(220, 90, 90), "сервер не поднялся");
                    } else {
                        let url = format!("http://127.0.0.1:{}/", self.web_port);
                        ui.label(&url);
                        if ui.button("Открыть").clicked() {
                            let _ = std::process::Command::new("cmd")
                                .args(["/C", "start", "", &url])
                                .spawn();
                        }
                    }
                });
                ui.label("Страница рядом с EXE: «Канбан клиентов.html»");
                if ui.button("Указать страницу…").clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("Страница канбана", &["html", "htm"])
                        .pick_file()
                    {
                        self.st.html_path = Some(p.to_string_lossy().to_string());
                        self.st.save();
                        if let Ok(mut g) = self.web_html.lock() {
                            *g = p;
                        }
                        self.note = "Страница указана. Обнови вкладку в браузере (F5).".into();
                    }
                }

                ui.add_space(6.0);
                ui.separator();
                ui.label("Мини-CRM «Канбан клиентов»:");
                ui.horizontal(|ui| {
                    let name = self
                        .st
                        .crm_path
                        .as_ref()
                        .and_then(|p| {
                            std::path::Path::new(p)
                                .file_name()
                                .map(|f| f.to_string_lossy().to_string())
                        })
                        .unwrap_or_else(|| "файл не выбран".into());
                    ui.label(name);
                    if ui.button("Выбрать…").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("Файл CRM", &["json"])
                            .pick_file()
                        {
                            self.st.crm_path = Some(p.to_string_lossy().to_string());
                            self.st.save();
                            if let Ok(mut g) = self.web_crm.lock() {
                                *g = p.clone();
                            }
                            self.crm_stamp = None;
                            self.refresh_crm();
                        }
                    }
                    if ui.button("Синхронизировать").clicked() {
                        self.note = match self.sync_crm() {
                            Ok(m) => m,
                            Err(e) => e,
                        };
                    }
                });

                ui.add_space(6.0);
                ui.separator();
                // период — то же окно, что и на кругляше: от даты начала до сегодня
                let today = Local::now().date_naive();
                let p0 = period_start(&self.st, today);
                let (p0s, p1s) = (
                    p0.format("%d.%m.%Y").to_string(),
                    period_end(p0).format("%d.%m.%Y").to_string(),
                );
                ui.label(format!("Период: {p0s} — {p1s}"));
                ui.horizontal(|ui| {
                    if ui.button("Выгрузить период CSV").clicked() {
                        self.do_export_period(false);
                    }
                    if ui.button("Markdown").clicked() {
                        self.do_export_period(true);
                    }
                });
                ui.add_space(4.0);
                ui.label("Выгрузка за календарный месяц:");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut self.exp_year).range(2020..=2100));
                    ui.label("год");
                    ui.add(egui::DragValue::new(&mut self.exp_month).range(1..=12));
                    ui.label("месяц");
                });
                ui.horizontal(|ui| {
                    if ui.button("CSV").clicked() {
                        self.do_export(self.exp_year, self.exp_month, false);
                    }
                    if ui.button("Markdown").clicked() {
                        self.do_export(self.exp_year, self.exp_month, true);
                    }
                });

                ui.add_space(4.0);
                ui.label("База:");
                ui.label(db());
                }
                });

                if !self.note.is_empty() {
                    ui.add_space(4.0);
                    ui.colored_label(Color32::from_rgb(255, 180, 80), &self.note);
                }

                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!(
                        "Задолбайка {} · {} сборка",
                        env!("CARGO_PKG_VERSION"),
                        if KANBAN { "полная" } else { "лёгкая" }
                    ))
                    .small()
                    .weak(),
                );
                if ui.button("Сохранить настройки").clicked() {
                    self.st.save();
                    self.note = match self.st.apply_autostart() {
                        Ok(()) => "Сохранено".into(),
                        Err(e) => e,
                    };
                    close = true;
                }
            });

        if close {
            self.st.save();
            self.set_view(ui.ctx(), View::Badge);
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.grab_window(frame);
        self.ensure_avatar(ui.ctx());
        self.handle_menu(ui.ctx());

        // сторож файла CRM: раз в 2 секунды проверяем, не изменился ли он
        if self.crm_tick.elapsed() > std::time::Duration::from_secs(2) {
            self.crm_tick = Instant::now();
            self.refresh_crm();
        }

        // сумма часов: пересчёт раз в 30 секунд (и после каждой записи)
        if self.sum_tick.elapsed() > std::time::Duration::from_secs(30) {
            self.recalc_sum();
        }

        // окно только что сменило размер: egui мог сдвинуть его от центра —
        // возвращаем на место кругляша, пока размер не устоялся
        if self.place_hold > 0 && self.view != View::Badge {
            self.place_hold -= 1;
            if let Some(p) = self.badge_pos {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::OuterPosition(p));
            }
        }

        // тест: ZDB_NUDGE=1 — показать напоминание сразу после запуска
        if !self.auto_done
            && !self.nudge_test
            && !self.nudging
            && std::env::var("ZDB_NUDGE").is_ok()
        {
            self.nudging = true;
            self.nudge_test = true;
            self.nudge_at = Instant::now();
            let size = self.badge_size();
            self.last_size = Vec2::ZERO;
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            self.nudge_flag.store(true, Ordering::Relaxed);
        }

        // режим «спроси, что делал»
        self.tick_nudge(ui.ctx());

        // автотест: через 4 секунды после напоминания нажимаем «Записать» сами
        if !self.auto_done
            && std::env::var("ZDB_AUTO").is_ok()
            && self.nudging
            && self.nudge_at.elapsed().as_secs() >= 9
        {
            self.auto_done = true;
            self.nudging = false;
            self.nudge_test = false;
            self.edit_id = None;
            self.auto_at = Some(Instant::now());
            self.set_view(ui.ctx(), View::Panel);
        }

        // автотест, шаг 2: через 5 секунд закрываем форму — кругляш должен вернуться
        if let Some(t) = self.auto_at {
            if t.elapsed().as_secs() >= 5 && self.view == View::Panel {
                self.auto_at = None;
                self.set_view(ui.ctx(), View::Badge);
            }
        }

        // журнал позиций окна: меняется — пишем строку
        if std::env::var("ZDB_LOG").is_ok() {
            if let Some(r) = ui.ctx().input(|i| i.viewport().outer_rect) {
                let cur = (
                    r.min.x as i32,
                    r.min.y as i32,
                    r.width() as i32,
                    r.height() as i32,
                );
                if self.log_rect != Some(cur) {
                    self.log_rect = Some(cur);
                    let vname = match self.view {
                        View::Badge => "Badge",
                        View::Panel => "Panel",
                        View::Settings => "Settings",
                        _ => "Other",
                    };
                    let line = format!(
                        "{:?} view={} nudging={} badge={:?} jump={:?} hold={} rect={:?}
",
                        Local::now().format("%H:%M:%S"),
                        vname,
                        self.nudging,
                        self.badge_pos.map(|p| (p.x as i32, p.y as i32)),
                        self.jump_home.map(|p| (p.x as i32, p.y as i32)),
                        self.place_hold,
                        cur
                    );
                    use std::io::Write as _;
                    if let Ok(mut f) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open("pos.log")
                    {
                        let _ = f.write_all(line.as_bytes());
                    }
                }
            }
        }

        // позицию кругляша помним между запусками (пока он на своём месте, не в форме)
        if self.view == View::Badge && self.pos_tick.elapsed().as_secs() >= 5 {
            self.pos_tick = Instant::now();
            if let Some(p) = ui.ctx().input(|i| i.viewport().outer_rect.map(|r| r.min)) {
                let (x, y) = (p.x.round() as i32, p.y.round() as i32);
                if x != self.st.pos_x || y != self.st.pos_y {
                    self.st.pos_x = x;
                    self.st.pos_y = y;
                    self.st.save();
                }
            }
        }

        let size = ui.max_rect().size();
        if self.hwnd != 0 && (size - self.last_size).length() > 0.5 {
            self.last_size = size;
            let h = win::make(self.hwnd as *mut std::ffi::c_void);
            win::fix_frame(h);
            win::no_shadow(h);
            win::clip_top_line(h);
        }

        match self.view {
            View::Badge => self.badge(ui),
            View::Panel => self.panel(ui),
            View::Settings => self.settings_ui(ui),
        }

        self.resize_grip(ui.ctx());

        if self.running.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn простой_считается_по_рабочим_часам() {
        use chrono::{NaiveDate, TimeZone};
        fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> chrono::DateTime<Local> {
            Local
                .from_local_datetime(
                    &NaiveDate::from_ymd_opt(y, m, d)
                        .unwrap()
                        .and_hms_opt(h, min, 0)
                        .unwrap(),
                )
                .single()
                .unwrap()
        }
        let now = at(2026, 12, 9, 9, 30);
        // вчерашняя запись не тянет ночь: отсчёт с сегодняшних 09:00
        assert_eq!(working_idle_minutes(at(2026, 12, 8, 17, 0), now), 30);
        // раннее утро тоже не считается
        assert_eq!(working_idle_minutes(at(2026, 12, 9, 8, 0), now), 30);
        // запись уже в рабочее время — считаем от неё
        assert_eq!(working_idle_minutes(at(2026, 12, 9, 9, 10), now), 20);
    }

    #[test]
    fn даты_показываются_по_русски() {
        assert_eq!(fmt_dt("2026-12-02 09:15"), "02.12.2026 09:15");
        assert_eq!(fmt_dt("2026-12-02"), "02.12.2026");
        assert_eq!(fmt_dt("мусор"), "мусор");
        assert_eq!(fmt_dt(""), "");
    }

    #[test]
    fn хранилище_и_выгрузка() {
        let dir = std::env::temp_dir().join("zdb_test2");
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_current_dir(&dir).unwrap();
        let _ = std::fs::remove_file(db());
        let _ = std::fs::remove_file("zadolbayka-2026-12.csv");
        let _ = std::fs::remove_file("zadolbayka-2026-12.md");

        append(&Entry {
            id: 1,
            started: "2026-12-01 10:00".into(),
            minutes: 45,
            tag: "Волга".into(),
            what: "правка".into(),
            source: "manual".into(),
            crm_card: String::new(),
            crm_item: String::new(),
            internal: false,
        });
        append(&Entry {
            id: 2,
            started: "2026-12-01 11:00".into(),
            minutes: 90,
            tag: "Волга".into(),
            what: "звонок".into(),
            source: "manual".into(),
            crm_card: String::new(),
            crm_item: String::new(),
            internal: false,
        });

        let v = load();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].minutes, 45);
        assert_eq!(v[0].id, 1);

        let csv = export_csv(2026, 12).unwrap();
        let text = std::fs::read_to_string(&csv).unwrap();
        assert!(text.contains("Волга"));
        assert!(text.contains("2.25"), "нет итога 135 мин = 2.25 ч: {text}");

        let md = export_md(2026, 12).unwrap();
        let t2 = std::fs::read_to_string(&md).unwrap();
        assert!(t2.contains("| Волга | 2.25 |"), "нет итога по тегу: {t2}");

        assert!(export_csv(2026, 11).is_err(), "пустой месяц должен быть ошибкой");
    }

    #[test]
    fn подсказки_клиентов() {
        let list: Vec<String> = vec![
            "Волгаполимер".into(),
            "Волга".into(),
            "АСТЗ".into(),
            "Рязанов".into(),
        ];
        // начало слова находит несколько вариантов
        let h = match_clients(&list, "волг");
        assert_eq!(h.len(), 2);
        // точное совпадение не предлагается повторно
        let h = match_clients(&list, "Волга");
        assert_eq!(h, vec!["Волгаполимер".to_string()]);
        // пустой запрос — без подсказок
        assert!(match_clients(&list, "  ").is_empty());
        // новый клиент ничем не мешает
        assert!(match_clients(&list, "НовыйКлиент").is_empty());
    }

    #[test]
    fn период_и_норма_по_дате_начала() {
        let p0 = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        // конец периода — день перед следующим закрытием
        assert_eq!(period_end(p0), NaiveDate::from_ymd_opt(2026, 12, 31).unwrap());
        assert_eq!(
            period_end(NaiveDate::from_ymd_opt(2026, 12, 5).unwrap()),
            NaiveDate::from_ymd_opt(2027, 1, 4).unwrap()
        );
        // 100 ч на декабрь (23 рабочих дня): дневная норма 4,35 ч -> 4 ч целыми,
        // за 1–3 декабря — 12 ч
        let today = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        assert_eq!(
            norm_minutes_rounded(100, p0, period_end(p0), p0, today),
            12 * 60
        );
        // за один день — 4 ч, а не 4 ч 20 м
        assert_eq!(
            norm_minutes_rounded(100, p0, period_end(p0), today, today),
            4 * 60
        );
        // округление по математике: 29 мин -> 0 ч, 31 мин -> 1 ч
        assert_eq!(round_hours(29), 0);
        assert_eq!(round_hours(30), 1);
        assert_eq!(round_hours(31), 1);
        assert_eq!(round_hours(258), 4);
    }

    #[test]
    fn форма_не_уезжает_за_край_экрана() {
        // кругляш у правого нижнего края: форма прижимается к краю, а не улетает
        let area = (1920, 0, 3840, 1080);
        let p = clamp_into(egui::pos2(3700.0, 950.0), egui::vec2(539.0, 700.0), area);
        assert_eq!(p, egui::pos2(3301.0, 380.0));

        // кругляш в середине своего монитора: позиция не меняется
        let wide = (0, 0, 3840, 1080);
        let p2 = clamp_into(egui::pos2(1200.0, 300.0), egui::vec2(539.0, 700.0), wide);
        assert_eq!(p2, egui::pos2(1200.0, 300.0));

        // левый верхний край: прижимается к нулю
        let p3 = clamp_into(egui::pos2(-40.0, -20.0), egui::vec2(539.0, 700.0), area);
        assert_eq!(p3, egui::pos2(1920.0, 0.0));
    }

    #[test]
    fn внутренние_часы_не_в_сумме() {
        let mk = |internal: bool, minutes: i64| Entry {
            id: 0,
            started: "2026-12-02 10:00".into(),
            minutes,
            internal,
            tag: "x".into(),
            what: String::new(),
            source: "manual".into(),
            crm_card: String::new(),
            crm_item: String::new(),
        };
        let e = vec![mk(false, 60), mk(true, 120), mk(false, 30)];
        assert_eq!(sum_billable(&e, "2026-12-01", "2026-12-31"), 90);
        // вне периода не считаем
        assert_eq!(sum_billable(&e, "2026-12-03", "2026-12-31"), 0);
    }

    #[test]
    fn часы_складываются_по_приходам() {
        let mk = |id: u64, minutes: i64, what: &str| Entry {
            id,
            started: "2026-12-01 10:00".into(),
            minutes,
            tag: "Volga".into(),
            what: what.into(),
            source: "manual".into(),
            crm_card: "1700000000003".into(),
            crm_item: "31".into(),
            internal: false,
        };
        let e = vec![mk(1, 90, "первый приход"), mk(2, 60, "второй приход")];
        let facts = build_facts(&e);
        assert_eq!(facts.len(), 1, "должна быть одна задача");
        assert!((facts[0].hours - 2.5).abs() < 0.001, "90+60 мин = 2.5 ч");
        assert_eq!(facts[0].log.len(), 2, "в журнале два прихода");
        assert_eq!(facts[0].card_id, "1700000000003");
        assert_eq!(facts[0].item_id, "31");

        // запись без привязки не попадает в факт
        let mut free = mk(3, 30, "без задачи");
        free.crm_card.clear();
        free.crm_item.clear();
        assert_eq!(build_facts(&[free]).len(), 0);
    }
}
