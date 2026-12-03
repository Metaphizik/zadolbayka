//! Заглушка вместо `crm.rs` для сборки без канбана (feature `kanban` выключен).
//!
//! Повторяет публичный интерфейс настоящего модуля, но ничего не читает и не пишет.
//! Так одна и та же программа собирается в двух видах: с мини-канбаном и без него.

#![allow(dead_code)]
use std::path::Path;

use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub stage: String,
    pub deadline: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub id: String,
    pub task: String,
    pub plan: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Crm {
    pub companies: Vec<String>,
    pub cards: Vec<Card>,
}

impl Crm {
    pub fn cards_of(&self, _client: &str) -> Vec<&Card> {
        Vec::new()
    }

    pub fn nearest_deadline(&self, _client: &str) -> Option<(String, i64)> {
        None
    }
}

pub struct Fact {
    pub card_id: String,
    pub item_id: String,
    pub hours: f64,
    pub log: Vec<Value>,
}

pub fn read(_path: &Path) -> Result<Crm, String> {
    Ok(Crm::default())
}

pub fn auto_task(
    _path: &Path,
    _client: &str,
    _what: &str,
    _icon: &str,
) -> Result<(String, String), String> {
    Err("канбан в этой сборке отключён".into())
}

pub fn write_facts(_path: &Path, _facts: &[Fact], _guard_secs: u64) -> Result<(usize, String), String> {
    Err("канбан в этой сборке отключён".into())
}
