//! Мини-сервер на 127.0.0.1: отдаёт HTML канбана и держит его данные в файле.
//!
//! Зачем: браузер не умеет надёжно писать в выбранный файл сам. Поэтому страница
//! открывается не с диска, а с этого сервера — тогда чтение и запись идут через
//! HTTP, без разрешений браузера и без localStorage.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

pub const PORT: u16 = 8791;

#[derive(Clone)]
pub struct Ctx {
    /// Файл данных канбана (JSON).
    pub crm: Arc<Mutex<PathBuf>>,
    /// Файл страницы канбана (HTML).
    pub html: Arc<Mutex<PathBuf>>,
}

/// Запускает сервер в отдельном потоке. Возвращает фактический порт:
/// первый свободный из диапазона 8791–8810 (рядом могут жить чужие службы).
pub fn start(ctx: Ctx) -> std::io::Result<u16> {
    let mut last_err = None;
    for port in PORT..PORT + 20 {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => {
                std::thread::spawn(move || {
                    for stream in listener.incoming() {
                        let Ok(s) = stream else { continue };
                        let c = ctx.clone();
                        std::thread::spawn(move || {
                            let _ = handle(s, c);
                        });
                    }
                });
                return Ok(port);
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("нет свободного порта")))
}

fn handle(mut s: TcpStream, ctx: Ctx) -> std::io::Result<()> {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut head_end = None;
    let mut body_len = 0usize;

    loop {
        let n = s.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if head_end.is_none() {
            if let Some(pos) = find_sub(&buf, b"\r\n\r\n") {
                head_end = Some(pos);
                let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                body_len = header_value(&head, "content-length")
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
            }
        }
        if let Some(pos) = head_end {
            if buf.len() >= pos + 4 + body_len {
                break;
            }
        }
        if buf.len() > 64 * 1024 * 1024 {
            break;
        }
    }

    let Some(pos) = head_end else {
        return respond(&mut s, 400, "text/plain", "плохой запрос");
    };
    let head = String::from_utf8_lossy(&buf[..pos]).to_string();
    let body = if buf.len() > pos + 4 {
        buf[pos + 4..].to_vec()
    } else {
        Vec::new()
    };

    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");

    match (method, path) {
        ("GET", "/") | ("GET", "/index.html") | ("GET", "/kanban") => serve_html(&mut s, &ctx),
        ("GET", "/api/ping") => {
            let crm = path_of(&ctx.crm);
            let body = format!(
                "{{\"ok\":true,\"file\":{}}}",
                json_str(&crm.to_string_lossy())
            );
            respond(&mut s, 200, "application/json; charset=utf-8", &body)
        }
        ("GET", "/api/store") => serve_store(&mut s, &ctx),
        ("POST", "/api/store") | ("PUT", "/api/store") => save_store(&mut s, &ctx, &body),
        // Подтянуть задачи из Битрикс24. Только чтение из Б24, запись — в файл канбана.
        ("POST", "/api/b24/pull") => {
            let p = path_of(&ctx.crm);
            let payload = match crate::b24::pull(&p) {
                Ok(stats) => stats.to_json().to_string(),
                Err(e) => format!("{{\"ok\":false,\"error\":{}}}", json_str(&e)),
            };
            respond(&mut s, 200, "application/json; charset=utf-8", &payload)
        }
        // Списать часы месяца в Б24. По умолчанию разрешено только на моке.
        ("POST", "/api/b24/writeoff") => {
            let p = path_of(&ctx.crm);
            let period = chrono::Local::now().format("%Y-%m").to_string();
            let payload = match crate::b24::writeoff(&p, &period) {
                Ok(v) => v.to_string(),
                Err(e) => format!("{{\"ok\":false,\"error\":{}}}", json_str(&e)),
            };
            respond(&mut s, 200, "application/json; charset=utf-8", &payload)
        }
        ("OPTIONS", _) => respond(&mut s, 204, "text/plain", ""),
        _ => respond(&mut s, 404, "text/plain; charset=utf-8", "не найдено"),
    }
}

fn serve_html(s: &mut TcpStream, ctx: &Ctx) -> std::io::Result<()> {
    let p = path_of(&ctx.html);
    match std::fs::read(&p) {
        Ok(bytes) => {
            write_head(s, 200, "text/html; charset=utf-8", bytes.len())?;
            s.write_all(&bytes)
        }
        Err(e) => {
            let msg = format!(
                "<meta charset=utf-8><h3>Страница не найдена</h3><p>Искал: {}</p><p>{}</p>\
                 <p>Положите «Канбан клиентов.html» рядом с zadolbayka.exe или укажите путь в настройках.</p>",
                escape_html(&p.to_string_lossy()),
                escape_html(&e.to_string())
            );
            respond(s, 404, "text/html; charset=utf-8", &msg)
        }
    }
}

fn serve_store(s: &mut TcpStream, ctx: &Ctx) -> std::io::Result<()> {
    let p = path_of(&ctx.crm);
    let (rev, text) = match std::fs::read_to_string(&p) {
        Ok(t) if !t.trim().is_empty() => {
            let rev = mtime_ms(&p);
            // проверяем, что это разбираемый JSON; иначе отдаём пустую заготовку
            if serde_json::from_str::<serde_json::Value>(&t).is_ok() {
                (rev, t)
            } else {
                (rev, empty_store())
            }
        }
        _ => (0, empty_store()),
    };
    let body = format!("{{\"rev\":{rev},\"store\":{text}}}");
    respond(s, 200, "application/json; charset=utf-8", &body)
}

fn save_store(s: &mut TcpStream, ctx: &Ctx, body: &[u8]) -> std::io::Result<()> {
    let text = match std::str::from_utf8(body) {
        Ok(t) => t.trim(),
        Err(_) => return respond(s, 400, "application/json", "{\"ok\":false,\"error\":\"не utf-8\"}"),
    };
    if serde_json::from_str::<serde_json::Value>(text).is_err() {
        return respond(
            s,
            400,
            "application/json; charset=utf-8",
            "{\"ok\":false,\"error\":\"это не JSON\"}",
        );
    }
    let p = path_of(&ctx.crm);
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // пишем через временный файл: обрыв записи не портит основной файл
    let tmp = p.with_extension("json.tmp");
    if let Err(e) = std::fs::write(&tmp, text.as_bytes()) {
        return respond(
            s,
            500,
            "application/json; charset=utf-8",
            &format!("{{\"ok\":false,\"error\":{}}}", json_str(&e.to_string())),
        );
    }
    // резервная копия предыдущей версии — одна, рядом
    if p.exists() {
        let bak = p.with_extension("json.bak");
        let _ = std::fs::copy(&p, &bak);
    }
    if let Err(e) = std::fs::rename(&tmp, &p) {
        return respond(
            s,
            500,
            "application/json; charset=utf-8",
            &format!("{{\"ok\":false,\"error\":{}}}", json_str(&e.to_string())),
        );
    }
    let body = format!("{{\"ok\":true,\"rev\":{}}}", mtime_ms(&p));
    respond(s, 200, "application/json; charset=utf-8", &body)
}

fn empty_store() -> String {
    "{\"cards\":[],\"companies\":[],\"managers\":[],\"stages\":[]}".to_string()
}

fn path_of(m: &Arc<Mutex<PathBuf>>) -> PathBuf {
    m.lock().map(|g| g.clone()).unwrap_or_default()
}

fn mtime_ms(p: &Path) -> u128 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn respond(s: &mut TcpStream, code: u16, ctype: &str, body: &str) -> std::io::Result<()> {
    write_head(s, code, ctype, body.len())?;
    s.write_all(body.as_bytes())
}

fn write_head(s: &mut TcpStream, code: u16, ctype: &str, len: usize) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "OK",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {len}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n"
    );
    s.write_all(head.as_bytes())
}

fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn header_value(head: &str, name: &str) -> Option<String> {
    for line in head.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case(name) {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

/// JSON-строка в кавычках с экранированием.
fn json_str(v: &str) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "\"\"".to_string())
}

fn escape_html(v: &str) -> String {
    v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
