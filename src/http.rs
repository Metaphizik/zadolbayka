//! Тонкий HTTP-клиент для Битрикс24.
//!
//! Одна функция: POST JSON, вернуть тело ответа строкой. HTTPS — через native-tls
//! (на Windows это Schannel), без OpenSSL и лишних DLL.

use std::time::Duration;

/// POST JSON. Возвращает тело ответа (как есть, разбор — у вызывающего).
pub fn post_json(url: &str, body: &str) -> Result<String, String> {
    // ureq по умолчанию берёт rustls, а он в сборку не включён (только native-tls),
    // поэтому провайдера задаём явно — иначе https падает с паникой.
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .tls_config(tls)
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
