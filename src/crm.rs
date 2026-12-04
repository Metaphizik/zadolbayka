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
/// Создаёт задачу в канбане из записи без привязки.
/// Ищет месячную карточку клиента; если её нет — создаёт новую в первой стадии.
/// Возвращает (id карточки, id задачи) — их надо записать в саму запись,
/// иначе факт часов не найдёт задачу.
/// Месяц по-русски, в именительном падеже.
fn month_ru(m: u32) -> &'static str {
    match m {
        1 => "январь",
        2 => "февраль",
        3 => "март",
        4 => "апрель",
        5 => "май",
        6 => "июнь",
        7 => "июль",
        8 => "август",
        9 => "сентябрь",
        10 => "октябрь",
        11 => "ноябрь",
        _ => "декабрь",
    }
}

/// Имя месячной карточки: «Внутреннее — декабрь 2026».
pub fn card_title_for(client: &str, now: chrono::DateTime<chrono::Local>) -> String {
    format!(
        "{} — {} {}",
        client.trim(),
        month_ru(chrono::Datelike::month(&now)),
        chrono::Datelike::year(&now)
    )
}

/// Архивная стадия: в неё новые часы не пишем.
fn is_archive(stage: &str) -> bool {
    stage.trim().eq_ignore_ascii_case("Архив")
}

pub fn auto_task(path: &Path, client: &str, what: &str, icon: &str) -> Result<(String, String), String> {
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("файл канбана не читается: {e}"))?;
    let mut v: Value =
        serde_json::from_str(&text).map_err(|e| format!("файл канбана не разобрался: {e}"))?;

    let client = client.trim();
    if client.is_empty() {
        return Err("пустой клиент".into());
    }

    let title: String = {
        let w = what.trim();
        if w.is_empty() {
            client.to_string()
        } else {
            w.chars().take(80).collect()
        }
    };
    let date = chrono::Local::now().format("%d.%m.%Y").to_string();
    let task_title = format!("{} {} {}", icon.trim(), title, date)
        .trim()
        .to_string();

    // первая стадия — сюда попадут новые одноразовые карточки
    let first_stage = v
        .get("stages")
        .and_then(|s| s.as_array())
        .and_then(|a| a.first())
        .and_then(|s| s.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("в работе")
        .to_string();

    let cards = v
        .get_mut("cards")
        .and_then(|c| c.as_array_mut())
        .ok_or("в файле канбана нет списка cards")?;

    // Месячная карточка зовётся «Тег — декабрь 2026». Ищем её среди неархивных.
    // Старое правило (monthly + точное имя) оставлено для клиентских карточек.
    let now = chrono::Local::now();
    let month_card = card_title_for(client, now);

    let mut found: Option<usize> = None;
    for (i, c) in cards.iter().enumerate() {
        let name = c.get("name").and_then(|x| x.as_str()).unwrap_or("").trim();
        let monthly = c.get("monthly").and_then(|x| x.as_bool()).unwrap_or(false);
        let stage = c.get("stage").and_then(|x| x.as_str()).unwrap_or("");
        if is_archive(stage) {
            continue;
        }
        if name.eq_ignore_ascii_case(&month_card) || (monthly && name.eq_ignore_ascii_case(client)) {
            found = Some(i);
            break;
        }
    }

    let item_id = format!("it{}", chrono::Local::now().timestamp_millis());

    let card_id = if let Some(i) = found {
        let c = &mut cards[i];
        let items = c
            .get_mut("items")
            .and_then(|x| x.as_array_mut())
            .ok_or("у карточки нет списка items")?;
        items.push(serde_json::json!({
            "id": item_id,
            "task": task_title,
            "notes": "",
            "hours": 0
        }));
        match c.get("id") {
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        }
    } else {
        let id_num = chrono::Local::now().timestamp_millis();
        cards.push(serde_json::json!({
            "id": id_num,
            "name": month_card,
            "stage": first_stage,
            "deadline": "",
            "items": [{"id": item_id, "task": task_title, "notes": "", "hours": 0}],
            "x": 40,
            "y": 40,
            "monthly": true
        }));
        id_num.to_string()
    };

    let tmp = path.with_extension("json.tmp");
    let out = serde_json::to_string(&v).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, out).map_err(|e| format!("не записалось: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("не переименовалось: {e}"))?;

    Ok((card_id, item_id))
}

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
    fn авто_задача_в_месячную_карточку() {
        let dir = std::env::temp_dir().join("zdb_auto");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("kanban.json");
        let store = serde_json::json!({
            "cards": [
                {"id": 111, "name": "Коннект", "monthly": true, "stage": "в работе", "items": []},
                {"id": 222, "name": "Промторг", "monthly": false, "stage": "в работе", "items": []}
            ],
            "stages": [{"name": "позвонить"}, {"name": "в работе"}]
        });
        std::fs::write(&p, serde_json::to_string(&store).unwrap()).unwrap();

        // клиент с месячной карточкой — задача добавляется внутрь неё
        let (card, item) = auto_task(&p, "Коннект", "правка отчёта", "🕳️").unwrap();
        assert_eq!(card, "111");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let items = v["cards"][0]["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0]["task"].as_str().unwrap().contains("правка отчёта"));
        assert!(items[0]["task"].as_str().unwrap().contains("🕳️"));
        assert_eq!(items[0]["id"].as_str().unwrap(), item);

        // клиента нет — создаётся месячная карточка в первой стадии
        let (card2, _) = auto_task(&p, "Новый", "звонок", "🕳️").unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let last = v["cards"].as_array().unwrap().last().unwrap();
        let want = card_title_for("Новый", chrono::Local::now());
        assert_eq!(last["name"].as_str().unwrap(), want);
        assert_eq!(last["stage"].as_str().unwrap(), "позвонить");
        assert_eq!(last["monthly"].as_bool().unwrap(), true);
        assert_eq!(last["id"].to_string(), card2);
    }

    /// Прогон на копии боевого файла: ZDB_CANBAN=<путь> cargo test живой_файл -- --nocapture
    #[test]
    fn живой_файл_если_задан() {
        let Some(src) = std::env::var_os("ZDB_CANBAN") else {
            return;
        };
        let dir = std::env::temp_dir().join("zdb_live");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("kanban.json");
        std::fs::copy(&src, &p).unwrap();

        let before: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let before_cards = before["cards"].as_array().unwrap().len();

        let (c1, _) = auto_task(&p, "Внутреннее", "прогон 1", "🕳️").unwrap();
        let (c2, _) = auto_task(&p, "Внутреннее", "прогон 2", "🕳️").unwrap();
        assert_eq!(c1, c2, "две записи должны лечь в одну карточку");

        let after: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let cards = after["cards"].as_array().unwrap();
        println!("карточек было {} стало {}", before_cards, cards.len());
        let want = card_title_for("Внутреннее", chrono::Local::now());
        for c in cards {
            if c["name"].as_str().unwrap_or("").contains("Внутреннее") {
                println!(
                    "  {} | стадия {} | задач {}",
                    c["name"].as_str().unwrap(),
                    c["stage"].as_str().unwrap_or(""),
                    c["items"].as_array().map(|a| a.len()).unwrap_or(0)
                );
            }
        }
        let mine: Vec<&Value> = cards.iter().filter(|c| c["name"] == want).collect();
        assert_eq!(mine.len(), 1, "месячная карточка должна быть одна");
        assert_eq!(cards.len(), before_cards, "новых карточек быть не должно");
        let tasks: Vec<String> = mine[0]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["task"].as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(
            tasks.iter().filter(|t| t.contains("прогон")).count(),
            2,
            "должны появиться обе новые задачи"
        );
    }

    #[test]
    fn внутренние_часы_в_одну_месячную_карточку() {
        let dir = std::env::temp_dir().join("zdb_internal");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("kanban.json");
        let store = serde_json::json!({
            "cards": [
                {"id": 1, "name": "Внутреннее", "monthly": false, "stage": "В оценке", "items": []},
                {"id": 2, "name": "Внутреннее — ноябрь 2026", "monthly": true, "stage": "Архив", "items": []}
            ],
            "stages": [{"name": "В оценке"}, {"name": "В работе"}, {"name": "Архив"}]
        });
        std::fs::write(&p, serde_json::to_string(&store).unwrap()).unwrap();

        let (c1, _) = auto_task(&p, "Внутреннее", "первая", "🕳️").unwrap();
        let (c2, _) = auto_task(&p, "Внутреннее", "вторая", "🕳️").unwrap();
        assert_eq!(c1, c2, "обе записи должны лечь в одну карточку");

        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let cards = v["cards"].as_array().unwrap();
        let now = chrono::Local::now();

        // старая безымянная (без месяца) не переиспользуется, архивная тоже
        let mine: Vec<&Value> = cards
            .iter()
            .filter(|c| c["name"].as_str().unwrap() == card_title_for("Внутреннее", now))
            .collect();
        assert_eq!(mine.len(), 1, "должна быть ровно одна месячная карточка");
        assert_eq!(mine[0]["items"].as_array().unwrap().len(), 2);
        assert_eq!(mine[0]["stage"].as_str().unwrap(), "В оценке");
        assert_ne!(mine[0]["id"].to_string(), "2", "в архивную писать нельзя");
        assert_eq!(cards.iter().filter(|c| c["name"] == "Внутреннее").count(), 1);
    }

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
