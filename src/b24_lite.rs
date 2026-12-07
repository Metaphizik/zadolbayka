//! Лёгкая сборка: обмена с Битрикс24 нет.
//! Имена и типы те же, что в полной (`b24.rs`), чтобы `main.rs` собирался
//! без `cfg` вокруг служебных режимов `--b24-pull` и `--b24-writeoff`.

pub struct Stats {
    pub total: usize,
    pub added: usize,
    pub updated: usize,
    pub monthly: usize,
}

pub fn pull(_crm_path: &std::path::Path) -> Result<Stats, String> {
    Err("в лёгкой сборке обмена с Битрикс24 нет".to_string())
}

pub fn writeoff(
    _crm_path: &std::path::Path,
    _period: &str,
) -> Result<serde_json::Value, String> {
    Err("в лёгкой сборке обмена с Битрикс24 нет".to_string())
}
