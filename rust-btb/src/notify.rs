use std::time::Duration;

use reqwest::Client;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct NotifyResult {
    pub channel: String,
    pub ok: bool,
    pub detail: String,
}

pub fn build_http_client() -> Result<Client, String> {
    Client::builder()
        .tcp_nodelay(true)
        .pool_idle_timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("http client init failed: {e}"))
}

pub async fn send_test_notifications(
    client: &Client,
    bark_url: &str,
    serverchan_key: &str,
    pushplus_token: &str,
    title: &str,
    body: &str,
) -> Vec<NotifyResult> {
    let mut results = Vec::new();

    let bark = bark_url.trim();
    if !bark.is_empty() {
        let endpoint = format!("{}/", bark.trim_end_matches('/'));
        let payload = serde_json::json!({
            "title": title,
            "body": body,
        });
        match client.post(&endpoint).json(&payload).send().await {
            Ok(resp) => results.push(NotifyResult {
                channel: "Bark".to_string(),
                ok: resp.status().is_success(),
                detail: format!("HTTP {}", resp.status().as_u16()),
            }),
            Err(e) => results.push(NotifyResult {
                channel: "Bark".to_string(),
                ok: false,
                detail: e.to_string(),
            }),
        }
    }

    let sc = serverchan_key.trim();
    if !sc.is_empty() {
        let endpoint = format!("https://sctapi.ftqq.com/{sc}.send");
        let payload = serde_json::json!({
            "title": title,
            "desp": body,
        });
        match client.post(&endpoint).json(&payload).send().await {
            Ok(resp) => results.push(NotifyResult {
                channel: "ServerChan".to_string(),
                ok: resp.status().is_success(),
                detail: format!("HTTP {}", resp.status().as_u16()),
            }),
            Err(e) => results.push(NotifyResult {
                channel: "ServerChan".to_string(),
                ok: false,
                detail: e.to_string(),
            }),
        }
    }

    let pp = pushplus_token.trim();
    if !pp.is_empty() {
        let endpoint = "https://www.pushplus.plus/send";
        let payload = serde_json::json!({
            "token": pp,
            "title": title,
            "content": body,
        });
        match client.post(endpoint).json(&payload).send().await {
            Ok(resp) => results.push(NotifyResult {
                channel: "PushPlus".to_string(),
                ok: resp.status().is_success(),
                detail: format!("HTTP {}", resp.status().as_u16()),
            }),
            Err(e) => results.push(NotifyResult {
                channel: "PushPlus".to_string(),
                ok: false,
                detail: e.to_string(),
            }),
        }
    }

    results
}
