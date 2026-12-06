//! Тонкий HTTP-клиент для Битрикс24.
//!
//! Одна функция: POST JSON, вернуть тело ответа строкой. HTTPS — через rustls,
//! без OpenSSL и системных DLL.

use std::time::Duration;

/// POST JSON. Возвращает тело ответа (как есть, разбор — у вызывающего).
pub fn post_json(url: &str, body: &str) -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();

    let mut res = agent
        .post(url)
        .header("Content-Type", "application/json")
        .send(body)
        .map_err(|e| format!("сеть: {e}"))?;

    let code = res.status().as_u16();
    let text = res
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("ответ не прочитался: {e}"))?;

    if !(200..300).contains(&code) {
        return Err(format!("HTTP {code}: {}", short(&text)));
    }
    Ok(text)
}

fn short(s: &str) -> String {
    let t: String = s.chars().take(300).collect();
    t.replace('\n', " ")
}
