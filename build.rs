// Встраиваем иконку и сведения о файле в EXE через windres (MinGW).
// Если windres не найден — сборка не падает, просто остаётся без иконки.

use std::path::Path;
use std::process::Command;

/// MSYS-путь вида /f/Hermes/bin → F:/Hermes/bin
fn msys_to_win(p: &str) -> Option<String> {
    let b = p.as_bytes();
    if b.len() > 2 && b[0] == b'/' && b[2] == b'/' && b[1].is_ascii_alphabetic() {
        let drive = (b[1] as char).to_ascii_uppercase();
        return Some(format!("{drive}:{}", &p[2..]));
    }
    None
}

fn find_windres() -> Option<String> {
    if let Ok(dir) = std::env::var("MINGW_BIN") {
        let p = format!("{dir}\\windres.exe");
        if Path::new(&p).exists() {
            return Some(p);
        }
    }
    let path = std::env::var("PATH").unwrap_or_default();
    for raw in path.split([';', ':']) {
        if raw.trim().is_empty() {
            continue;
        }
        let mut candidates = vec![format!("{raw}\\windres.exe"), format!("{raw}/windres.exe")];
        if let Some(win) = msys_to_win(raw) {
            candidates.push(format!("{win}\\windres.exe"));
        }
        for c in candidates {
            if Path::new(&c).exists() {
                return Some(c);
            }
        }
    }
    if Command::new("windres").arg("--version").output().is_ok() {
        return Some("windres".to_string());
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.ico");

    let out_dir = std::env::var("OUT_DIR").unwrap_or_else(|_| ".".to_string());
    let obj = format!("{out_dir}/app_res.o");

    let Some(windres) = find_windres() else {
        println!("cargo:warning=windres не найден — EXE будет без иконки");
        return;
    };

    match Command::new(&windres)
        // app.rc сохранён в UTF-8: без этого русские строки в сведениях о файле
        // попадают в EXE как кракозябры (в диспетчере задач видно «Р—Р°РґРѕР»…»)
        .args(["--codepage=65001", "app.rc", "-O", "coff", "-o", &obj])
        .status()
    {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg={obj}"),
        Ok(s) => println!("cargo:warning=windres вернул {s} — EXE будет без иконки"),
        Err(e) => println!("cargo:warning=windres не запустился ({e}) — EXE будет без иконки"),
    }
}
