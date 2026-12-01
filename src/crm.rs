//! Чтение и запись файла мини-CRM «Канбан клиентов».
//!
//! Формат (проверено по исходнику HTML):
//! { cards: [{ id, name, items: [{id, task, hours, notes}], stage, deadline, ... }],
//!   companies: [{name, sticker}], managers: [...], stages: [...] }
//!
//! CRM пишет файл целиком из своей памяти. Поэтому:
//!  - читаем свободно (сердечно), любые лишние поля игнорируем;
//!  - пишем только факт работы: items[].fact (часы) и items[].log (список приходов),
//!    предварительно перечитав файл;
//!  - если файл менялся только что (браузер активен), запись откладываем.

use std::path::Path;

use serde_json::Value;

/// Карточка в том виде, в каком она нужна приложению.
#[derive(Clone, Debug)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub stage: String,
    pub deadline: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug)]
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
    /// Карточки указанного клиента.
    pub fn cards_of(&self, client: &str) -> Vec<&Card> {
        self.cards
            .iter()
            .filter(|c| c.name.eq_ignore_ascii_case(client))
            .collect()
    }

    /// Ближайший срок по клиенту, если он есть: (дата-строка, дней осталось).
    pub fn nearest_deadline(&self, client: &str) -> Option<(String, i64)> {
        let today = chrono::Local::now().date_naive();
        let mut best: Option<(String, i64)> = None;
        for c in self.cards_of(client) {
            let Some(d) = parse_deadline(&c.deadline) else {
                continue;
            };
            let days = (d - today).num_days();
            if best.as_ref().map(|b| days < b.1).unwrap_or(true) {
                best = Some((c.deadline.clone(), days));
            }
        }
        best
    }
}

fn parse_deadline(s: &str) -> Option<chrono::NaiveDate> {
    // Формат из CRM: "05.12.2026 18:00" либо ISO
    let head = s.split_whitespace().next()?;
    chrono::NaiveDate::parse_from_str(head, "%d.%m.%Y")
        .or_else(|_| chrono::NaiveDate::parse_from_str(head, "%Y-%m-%d"))
        .ok()
}

fn id_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

pub fn read(path: &Path) -> Result<Crm, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("файл CRM не читается: {e}"))?;
    let v: Value =
        serde_json::from_str(&text).map_err(|e| format!("файл CRM не разобрался: {e}"))?;

    let mut crm = Crm::default();

    if let Some(arr) = v.get("companies").and_then(|c| c.as_array()) {
        for c in arr {
            if let Some(n) = c.get("name").and_then(|n| n.as_str()) {
                let n = n.trim();
                if !n.is_empty() {
                    crm.companies.push(n.to_string());
                }
            }
        }
    }

    if let Some(arr) = v.get("cards").and_then(|c| c.as_array()) {
        for c in arr {
            let name = c
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if name.is_empty() {
                continue;
            }
            // клиента может не быть в companies — добавим, чтобы автодополнение работало
            if !crm.companies.iter().any(|x| x.eq_ignore_ascii_case(&name)) {
                crm.companies.push(name.clone());
            }
            let mut items = Vec::new();
            if let Some(its) = c.get("items").and_then(|i| i.as_array()) {
                for it in its {
                    items.push(Item {
                        id: it.get("id").map(id_str).unwrap_or_default(),
                        task: it
                            .get("task")
                            .and_then(|t| t.as_str())
                            .unwrap_or("")
                            .to_string(),
                        plan: it.get("hours").and_then(|h| h.as_f64()).unwrap_or(0.0),
                    });
                }
            }
            crm.cards.push(Card {
                id: c.get("id").map(id_str).unwrap_or_default(),
                name,
                stage: c
                    .get("stage")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string(),
                deadline: c
                    .get("deadline")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string(),
                items,
            });
        }
    }

    crm.companies.sort();
    crm.companies.dedup();
    Ok(crm)
}

/// Один приход работы по задаче карточки.
pub struct Fact {
    pub card_id: String,
    pub item_id: String,
    pub hours: f64,
    pub log: Vec<Value>,
}

/// Вливает факт в файл CRM. Возвращает число обновлённых задач.
///
/// Перед записью файл перечитывается: если его изменили меньше `guard_secs`
/// секунд назад — вероятно, в браузере идёт работа, и запись отменяется.
pub fn write_facts(path: &Path, facts: &[Fact], guard_secs: u64) -> Result<(usize, String), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("файл CRM не читается: {e}"))?;
    let mut v: Value =
        serde_json::from_str(&text).map_err(|e| format!("файл CRM не разобрался: {e}"))?;

    if guard_secs > 0 {
        if let Ok(meta) = std::fs::metadata(path) {
            if let Ok(modified) = meta.modified() {
                if let Ok(age) = modified.elapsed() {
                    if age.as_secs() < guard_secs {
                        return Err(format!(
                            "файл CRM менялся {} с назад — похоже, открыт в браузере. Повторим позже.",
                            age.as_secs()
                        ));
                    }
                }
            }
        }
    }

    let mut changed = 0usize;
    if let Some(cards) = v.get_mut("cards").and_then(|c| c.as_array_mut()) {
        for card in cards.iter_mut() {
            let cid = card.get("id").map(id_str).unwrap_or_default();
            let Some(items) = card.get_mut("items").and_then(|i| i.as_array_mut()) else {
                continue;
            };
            for item in items.iter_mut() {
                let iid = item.get("id").map(id_str).unwrap_or_default();
                let Some(f) = facts
                    .iter()
                    .find(|f| f.card_id == cid && f.item_id == iid)
                else {
                    continue;
                };
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("fact".into(), serde_json::json!(round2(f.hours)));
                    obj.insert("log".into(), Value::Array(f.log.clone()));
                    changed += 1;
                }
            }
        }
    }

    if changed == 0 {
        return Ok((0, "в CRM не нашлось подходящих задач".into()));
    }

    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string(&v).map_err(|e| e.to_string())?)
        .map_err(|e| format!("не записалось: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("не заменилось: {e}"))?;
    Ok((changed, format!("обновлено задач: {changed}")))
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn чтение_и_запись_факта() {
        let dir = std::env::temp_dir().join("crm_test");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("crm.json");
        let src = r#"{"cards":[{"id":123,"name":"Волга","stage":"в работе","deadline":"05.12.2026 18:00","items":[{"id":7,"task":"правка отчёта","hours":4,"notes":""}]}],"companies":[{"name":"Волга","sticker":""},{"name":"АСТЗ","sticker":""}],"managers":[],"stages":[]}"#;
        std::fs::write(&p, src).unwrap();

        let c = read(&p).unwrap();
        assert_eq!(c.companies.len(), 2);
        assert_eq!(c.cards.len(), 1);
        assert_eq!(c.cards[0].items[0].task, "правка отчёта");
        assert_eq!(c.cards[0].items[0].plan, 4.0);

        let dl = parse_deadline("05.12.2026 18:00").unwrap();
        assert_eq!(dl.to_string(), "2026-12-05");

        let f = vec![Fact {
            card_id: "123".into(),
            item_id: "7".into(),
            hours: 2.5,
            log: vec![serde_json::json!({"entry_id": 1, "hours": 2.5})],
        }];
        let (n, _) = write_facts(&p, &f, 0).unwrap();
        assert_eq!(n, 1);

        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let item = &v["cards"][0]["items"][0];
        assert_eq!(item["fact"].as_f64().unwrap(), 2.5);
        // план не тронут
        assert_eq!(item["hours"].as_f64().unwrap(), 4.0);
        assert_eq!(item["log"].as_array().unwrap().len(), 1);
    }
}
