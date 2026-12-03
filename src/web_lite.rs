//! Заглушка вместо `web.rs` для сборки без канбана (feature `kanban` выключен).
//!
//! Порт не занимается вообще: сервер не нужен, страница канбана не отдаётся.

#![allow(dead_code)]
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Ctx {
    pub crm: Arc<Mutex<PathBuf>>,
    pub html: Arc<Mutex<PathBuf>>,
}

pub fn start(_ctx: Ctx) -> std::io::Result<u16> {
    Ok(0)
}
