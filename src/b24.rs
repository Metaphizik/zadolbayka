//! Задачи Битрикс24 → файл канбана «Канбан клиентов».
//!
//! Только чтение из Б24. Слияние идёт по полю `item.b24`:
//! - задача уже на доске — обновляем `b24_status` и срок, больше ничего;
//! - задачи нет — заводим пункт в карточке клиента с пометкой `is_new`;
//! - месячная задача постоянника — ищем её по ключевому слову клиента и месяцу
//!   в названии (названия не единообразны), id кладём в `card.b24_month_task`.
//!
//! В Б24 ничего не пишем: там мастер.

use std::path::Path;

use serde_json::{json, Value};

use crate::settings::Settings;

/// Итог одного прогона — его показываем в браузере и пишем в лог.
#[derive(Default)]
pub struct Stats {
    pub total: usize,
    pub added: usize,
    pub updated: usize,
    pub monthly: usize,
}

impl Stats {
    pub fn to_json(&self) -> Value {
        json!({
            "ok": true,
            "total": self.total,
            "added": self.added,
            "updated": self.updated,
            "monthly": self.monthly,
        })
    }
}

/// Прочитать задачи из Б24 и влить в файл канбана.
pub fn pull(crm_path: &Path) -> Result<Stats, String> {
    let st = Settings::load();
    let base = if st.b24_mock {
        st.b24_mock_base.clone()
    } else {
        st.b24_base.clone()
    };
    if base.trim().is_empty() {
        return Err("не задан адрес Битрикса: b24_base в settings.json".into());
    }
    let tasks = fetch(&base, &st)?;
    // Файл мог только что записать браузер — ждём и пробуем ещё раз.
    let mut last = String::new();
    for _ in 0..3 {
        match merge(crm_path, &tasks, &st) {
            Ok(s) => return Ok(s),
            Err(e) => {
                if !e.contains("менялся") {
                    return Err(e);
                }
                last = e;
                std::thread::sleep(std::time::Duration::from_millis(1200));
            }
        }
    }
    Err(last)
}

// ---------------------------------------------------------------- REST

fn call(base: &str, method: &str, params: &Value) -> Result<Value, String> {
    let url = format!("{}{}.json", ensure_slash(base), method);
    let body = crate::http::post_json(&url, &params.to_string())?;
    let v: Value = serde_json::from_str(&body)
        .map_err(|e| format!("ответ Б24 не разобрался: {e}: {}", take(&body, 200)))?;
    if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
        let desc = v
            .get("error_description")
            .and_then(|d| d.as_str())
            .unwrap_or("");
        return Err(format!("Б24: {err} {desc}"));
    }
    Ok(v)
}

/// Все задачи по фильтру, страницами по 50 (итоговый total метод не отдаёт).
fn fetch(base: &str, st: &Settings) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut start = 0usize;
    loop {
        let params = json!({
            "filter": {
                "GROUP_ID": st.b24_group_id,
                "RESPONSIBLE_ID": st.b24_user_id,
                "STATUS": st.b24_statuses,
            },
            "select": [
                "ID", "TITLE", "DESCRIPTION", "STATUS", "DEADLINE",
                "CREATED_DATE", "GROUP_ID", "RESPONSIBLE_ID"
            ],
            "start": start,
        });
        let v = call(base, "tasks.task.list", &params)?;
        let batch = v
            .get("result")
            .and_then(|r| r.get("tasks"))
            .and_then(|t| t.as_array())
            .cloned()
            .unwrap_or_default();
        if batch.is_empty() {
            break;
        }
        let n = batch.len();
        out.extend(batch);
        start += n;
        if n < 50 {
            break;
        }
    }
    Ok(out)
}

fn ensure_slash(s: &str) -> String {
    if s.ends_with('/') {
        s.to_string()
    } else {
        format!("{s}/")
    }
}

fn take(s: &str, n: usize) -> String {
    s.chars()
        .take(n)
        .collect::<String>()
        .replace('\n', " ")
}

// ---------------------------------------------------------------- разбор имени

/// Месяцы, упомянутые в названии задачи. Русские корни и числовые формы.
pub fn months_of(title: &str) -> Vec<u32> {
    let t = title.to_lowercase();
    let mut out: Vec<u32> = Vec::new();
    let stems: [&str; 12] = [
        "янв", "фев", "мар", "апр", "май", "июн", "июл", "авг", "сен", "окт", "ноя", "дек",
    ];
    for (i, s) in stems.iter().enumerate() {
        if t.contains(s) {
            out.push(i as u32 + 1);
        }
    }
    // «мая», «мае» — без «май»
    if t.contains("мая") || t.contains("мае") {
        if !out.contains(&5) {
            out.push(5);
        }
    }
    let year = chrono::Datelike::year(&chrono::Local::now());
    for m in 1..=12u32 {
        let forms = [
            format!("{:02}.{}", m, year),
            format!("{}.{}", m, year),
            format!("{:02}.{:02}", m, year % 100),
            format!("{}.{:02}", m, year % 100),
            format!("{}-{:02}", year, m),
        ];
        if forms.iter().any(|f| t.contains(f)) && !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

/// Постоянный клиент по названию задачи: первые 4 буквы имени, как в старом
/// скрипте b24_sync.py (ВОЛГ, НИКО, КОНН, АСТЗ).
pub fn client_of(title: &str, clients: &[String]) -> Option<String> {
    let up = title.to_uppercase();
    for c in clients {
        let key: String = c.chars().take(4).collect::<String>().to_uppercase();
        if !key.is_empty() && up.contains(&key) {
            return Some(c.clone());
        }
    }
    None
}

fn current_month() -> u32 {
    chrono::Datelike::month(&chrono::Local::now())
}

/// Месячная задача постоянника за текущий месяц.
///
/// За прошлый месяц не берём: она уже закрыта и на доске только мешает.
/// Название не по шаблону, поэтому месяц ищем словом или числом.
fn is_monthly(title: &str, clients: &[String]) -> Option<String> {
    let client = client_of(title, clients)?;
    let ms = months_of(title);
    if ms.contains(&current_month()) {
        Some(client)
    } else {
        None
    }
}

// ---------------------------------------------------------------- слияние

fn merge(path: &Path, tasks: &[Value], st: &Settings) -> Result<Stats, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("файл канбана не читается: {e}"))?;
    let mut v: Value =
        serde_json::from_str(&text).map_err(|e| format!("файл канбана не разобрался: {e}"))?;

    // Браузер пишет файл целиком; если он только что писал — не лезем.
    if let Ok(meta) = std::fs::metadata(path) {
        if let Ok(modified) = meta.modified() {
            if let Ok(age) = modified.elapsed() {
                if age.as_secs() < 2 {
                    return Err(format!(
                        "файл канбана менялся {} с назад — повторите через пару секунд",
                        age.as_secs()
                    ));
                }
            }
        }
    }

    let first_stage = v
        .get("stages")
        .and_then(|s| s.as_array())
        .and_then(|a| a.first())
        .and_then(|s| s.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("В работе")
        .to_string();

    let mut stats = Stats::default();

    let cards = v
        .get_mut("cards")
        .and_then(|c| c.as_array_mut())
        .ok_or("в файле канбана нет списка cards")?;

    for t in tasks {
        let id = match t.get("id") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => continue,
        };
        let title = t.get("title").and_then(|x| x.as_str()).unwrap_or("");
        let status = t.get("status").cloned().unwrap_or(Value::Null);
        let deadline = t.get("deadline").and_then(|x| x.as_str()).unwrap_or("");
        stats.total += 1;

        // Месячная задача чужого месяца (прошлый/будущий) — на доску не тащим.
        let months = months_of(title);
        let known_client = client_of(title, &st.b24_clients);
        if known_client.is_some() && !months.is_empty() && !months.contains(&current_month()) {
            continue;
        }

        // уже на доске?
        let mut found = false;
        for c in cards.iter_mut() {
            if let Some(items) = c.get_mut("items").and_then(|i| i.as_array_mut()) {
                for it in items.iter_mut() {
                    if it.get("b24").and_then(|x| x.as_str()) == Some(id.as_str()) {
                        it["b24_status"] = status.clone();
                        if !deadline.is_empty() {
                            it["b24_deadline"] = json!(deadline);
                        }
                        found = true;
                        break;
                    }
                }
            }
            if found {
                break;
            }
        }
        if found {
            stats.updated += 1;
            continue;
        }

        // новая: куда положить. Месячную кладём в карточку клиента, отдельную
        // карточку заводим только если клиента на доске ещё нет.
        let monthly_client = is_monthly(title, &st.b24_clients);
        let (card_idx, card_name, monthly) = match &monthly_client {
            Some(client) => (find_card(cards, client, true), client.clone(), true),
            None => {
                let client = client_of(title, &st.b24_clients)
                    .unwrap_or_else(|| "Без клиента".to_string());
                (find_card(cards, &client, false), client, false)
            }
        };

        let idx = match card_idx {
            Some(i) => i,
            None => {
                let id_num = chrono::Local::now().timestamp_millis();
                cards.push(json!({
                    "id": id_num,
                    "name": card_name,
                    "stage": first_stage,
                    "deadline": "",
                    "items": [],
                    "x": 40,
                    "y": 40,
                    "monthly": monthly,
                }));
                cards.len() - 1
            }
        };

        let card = &mut cards[idx];
        if monthly {
            // Составной флаг не переключаем: карточка клиента могла быть обычной.
            card["b24_month_task"] = json!(id);
            stats.monthly += 1;
        }
        let item = json!({
            "id": format!("b24{id}"),
            "task": title,
            "notes": "",
            "hours": 0,
            "b24": id,
            "b24_status": status,
            "b24_deadline": deadline,
            "is_new": true,
        });
        match card.get_mut("items").and_then(|i| i.as_array_mut()) {
            Some(items) => items.push(item),
            None => card["items"] = json!([item]),
        }
        stats.added += 1;
    }

    if stats.added == 0 && stats.updated == 0 {
        return Ok(stats);
    }

    // бэкап и атомарная запись
    let bak = path.with_extension("json.bak");
    let _ = std::fs::copy(path, bak);
    let tmp = path.with_extension("json.tmp");
    let out = serde_json::to_string(&v).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, out).map_err(|e| format!("не записалось: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("не переименовалось: {e}"))?;

    Ok(stats)
}

/// Индекс карточки клиента. Для месячной сначала ищем карточку с monthly=true.
fn find_card(cards: &[Value], name: &str, monthly: bool) -> Option<usize> {
    let want = name.trim().to_lowercase();
    if monthly {
        for (i, c) in cards.iter().enumerate() {
            let is_m = c.get("monthly").and_then(|m| m.as_bool()).unwrap_or(false);
            let n = c.get("name").and_then(|x| x.as_str()).unwrap_or("").trim().to_lowercase();
            if is_m && (n == want || n.contains(&want)) {
                return Some(i);
            }
        }
    }
    for (i, c) in cards.iter().enumerate() {
        let n = c.get("name").and_then(|x| x.as_str()).unwrap_or("").trim().to_lowercase();
        if n == want || n.contains(&want) {
            return Some(i);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clients() -> Vec<String> {
        vec![
            "Волгаполимер".into(),
            "Никон".into(),
            "Коннект".into(),
            "АСТЗ".into(),
        ]
    }

    #[test]
    fn месяцы_русскими_словами() {
        assert!(months_of("Работы по НИКОН за Декабрь").contains(&12));
        assert!(months_of("ЗАДАЧИ_АСТЗ_Август").contains(&8));
        assert!(months_of("Волгаполимер июль").contains(&7));
        assert!(months_of("Коннект_Задачи_Сентябрь").contains(&9));
    }

    #[test]
    fn месяцы_цифрами() {
        let y = chrono::Datelike::year(&chrono::Local::now());
        assert!(months_of(&format!("Работы 12.{y}")).contains(&12));
        assert!(months_of(&format!("{y}-03 работы")).contains(&3));
    }

    #[test]
    fn клиент_по_первым_буквам() {
        let c = clients();
        assert_eq!(client_of("Работы по ВОЛГАПОЛИМЕР", &c).as_deref(), Some("Волгаполимер"));
        assert_eq!(client_of("ЗАДАЧИ_АСТЗ_Август", &c).as_deref(), Some("АСТЗ"));
        assert_eq!(client_of("что-то про ремонт", &c), None);
    }

    #[test]
    fn месячная_только_для_постоянников() {
        let c = clients();
        let m = chrono::Datelike::month(&chrono::Local::now());
        let title = format!("Работы по НИКОН за {}", month_ru(m));
        assert!(is_monthly(&title, &c).is_some());
        assert!(is_monthly("Позвонить клиенту", &c).is_none());
    }

    fn month_ru(m: u32) -> &'static str {
        ["январь","февраль","март","апрель","май","июнь","июль","август","сентябрь","октябрь","ноябрь","декабрь"]
            [(m - 1) as usize]
    }
}
