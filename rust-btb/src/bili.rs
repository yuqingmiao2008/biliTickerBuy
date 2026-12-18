use std::time::Duration;

use parking_lot::RwLock;
use reqwest::header::{HeaderMap, HeaderValue, COOKIE, SET_COOKIE, USER_AGENT};
use reqwest::{Client, Method, RequestBuilder};
use serde_json::{json, Value};

pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Clone, Debug)]
pub struct Endpoints {
    pub passport: String,
    pub api: String,
    pub show: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            passport: "https://passport.bilibili.com".into(),
            api: "https://api.bilibili.com".into(),
            show: "https://show.bilibili.com".into(),
        }
    }
}

impl Endpoints {
    pub fn from_env() -> Self {
        let mut e = Self::default();
        if let Ok(v) = std::env::var("BTB_PASSPORT_BASE") {
            if !v.is_empty() {
                e.passport = v;
            }
        }
        if let Ok(v) = std::env::var("BTB_API_BASE") {
            if !v.is_empty() {
                e.api = v;
            }
        }
        if let Ok(v) = std::env::var("BTB_SHOW_BASE") {
            if !v.is_empty() {
                e.show = v;
            }
        }
        e
    }
}

pub struct BiliClient {
    http: Client,
    cookie: RwLock<String>,
    pub endpoints: Endpoints,
}

#[derive(Debug, Clone, Default)]
pub struct NavInfo {
    pub logged_in: bool,
    pub uname: String,
    pub mid: i64,
}

#[derive(Debug, Clone, Default)]
pub struct QrPoll {
    /// 外层 code：0 表示请求成功
    pub code: i64,
    /// data.code：0 已登录，86101 未扫码，86090 已扫码待确认，86038 二维码失效
    pub state: i64,
    pub message: String,
    pub cookies: Vec<String>,
}

fn parse_set_cookie(headers: &HeaderMap) -> Vec<String> {
    let mut out = Vec::new();
    for v in headers.get_all(SET_COOKIE).iter() {
        if let Ok(s) = v.to_str() {
            if let Some(pair) = s.split(';').next() {
                let pair = pair.trim();
                if !pair.is_empty() && pair.contains('=') {
                    out.push(pair.to_string());
                }
            }
        }
    }
    out
}

/// 把 Set-Cookie 列表合并进已有 cookie（同名覆盖）
pub fn merge_cookies(existing: &str, new_pairs: &[String]) -> String {
    let mut order: Vec<String> = Vec::new();
    let mut map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for part in existing.split(';').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if let Some((k, v)) = part.split_once('=') {
            if !map.contains_key(k) {
                order.push(k.to_string());
            }
            map.insert(k.to_string(), v.to_string());
        }
    }
    for part in new_pairs {
        if let Some((k, v)) = part.split_once('=') {
            if !map.contains_key(k) {
                order.push(k.to_string());
            }
            map.insert(k.to_string(), v.to_string());
        }
    }
    order
        .iter()
        .filter_map(|k| map.get(k).map(|v| format!("{k}={v}")))
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn cookie_value(cookie: &str, key: &str) -> Option<String> {
    cookie.split(';').find_map(|p| {
        let p = p.trim();
        p.split_once('=')
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v.to_string())
    })
}

impl BiliClient {
    pub fn new(endpoints: Endpoints, cookie: String) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(12))
            .pool_max_idle_per_host(4)
            .build()
            .expect("build bili http client");
        Self {
            http,
            cookie: RwLock::new(cookie),
            endpoints,
        }
    }

    pub fn cookie(&self) -> String {
        self.cookie.read().clone()
    }

    pub fn set_cookie(&self, c: String) {
        *self.cookie.write() = c;
    }

    pub fn cookie_of(&self, key: &str) -> Option<String> {
        cookie_value(&self.cookie.read(), key)
    }

    fn build(&self, method: Method, url: &str) -> RequestBuilder {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(UA));
        headers.insert("referer", HeaderValue::from_static("https://show.bilibili.com/"));
        headers.insert("origin", HeaderValue::from_static("https://show.bilibili.com"));
        let c = self.cookie.read();
        if !c.is_empty() {
            if let Ok(v) = HeaderValue::from_str(&c) {
                headers.insert(COOKIE, v);
            }
        }
        self.http.request(method, url).headers(headers)
    }

    async fn send_json(&self, rb: RequestBuilder) -> Result<Value, String> {
        let res = rb.send().await.map_err(|e| format!("网络错误: {e}"))?;
        let status = res.status();
        let text = res.text().await.map_err(|e| format!("读取响应失败: {e}"))?;
        if !status.is_success() {
            return Err(format!("HTTP {}: {}", status.as_u16(), text.chars().take(120).collect::<String>()));
        }
        serde_json::from_str::<Value>(&text).map_err(|e| format!("响应不是 JSON: {e}"))
    }

    pub async fn nav(&self) -> Result<NavInfo, String> {
        let url = format!("{}/x/web-interface/nav", self.endpoints.api);
        let v = self.send_json(self.build(Method::GET, &url)).await?;
        let data = v.get("data").cloned().unwrap_or(Value::Null);
        Ok(NavInfo {
            logged_in: data.get("isLogin").and_then(|b| b.as_bool()).unwrap_or(false),
            uname: data.get("uname").and_then(|s| s.as_str()).unwrap_or("").to_string(),
            mid: data.get("mid").and_then(|n| n.as_i64()).unwrap_or(0),
        })
    }

    pub async fn qr_generate(&self) -> Result<(String, String), String> {
        let url = format!(
            "{}/x/passport-login/web/qrcode/generate",
            self.endpoints.passport
        );
        let v = self.send_json(self.build(Method::GET, &url)).await?;
        if v.get("code").and_then(|c| c.as_i64()) != Some(0) {
            return Err(format!(
                "生成二维码失败: {}",
                v.get("message").and_then(|m| m.as_str()).unwrap_or("unknown")
            ));
        }
        let data = v.get("data").cloned().unwrap_or(Value::Null);
        let url = data.get("url").and_then(|s| s.as_str()).unwrap_or("").to_string();
        let key = data
            .get("qrcode_key")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string();
        if url.is_empty() || key.is_empty() {
            return Err("二维码响应缺少 url/qrcode_key".into());
        }
        Ok((url, key))
    }

    pub async fn qr_poll(&self, qrcode_key: &str) -> Result<QrPoll, String> {
        let url = format!(
            "{}/x/passport-login/web/qrcode/poll?qrcode_key={}",
            self.endpoints.passport,
            urlencode(qrcode_key)
        );
        let rb = self.build(Method::GET, &url);
        let res = rb.send().await.map_err(|e| format!("网络错误: {e}"))?;
        let cookies = parse_set_cookie(res.headers());
        let text = res.text().await.map_err(|e| format!("读取响应失败: {e}"))?;
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("响应不是 JSON: {e}"))?;
        let code = v.get("code").and_then(|c| c.as_i64()).unwrap_or(-1);
        let data = v.get("data").cloned().unwrap_or(Value::Null);
        Ok(QrPoll {
            code,
            state: data.get("code").and_then(|c| c.as_i64()).unwrap_or(-1),
            message: data
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("等待扫码")
                .to_string(),
            cookies,
        })
    }

    pub async fn project_detail(&self, project_id: u64) -> Result<Value, String> {
        let url = format!(
            "{}/api/ticket/project/getV2?version=134&id={}&project_id={}",
            self.endpoints.show, project_id, project_id
        );
        self.send_json(self.build(Method::GET, &url)).await
    }

    pub async fn search(&self, keyword: &str, page: u32, pagesize: u32) -> Result<Value, String> {
        let url = format!(
            "{}/api/ticket/search/list?keyword={}&page={}&pagesize={}",
            self.endpoints.show,
            urlencode(keyword),
            page,
            pagesize
        );
        self.send_json(self.build(Method::GET, &url)).await
    }

    pub async fn buyer_list(&self, project_id: u64) -> Result<Vec<Value>, String> {
        let url = format!(
            "{}/api/ticket/buyer/list?is_default&projectId={}",
            self.endpoints.show, project_id
        );
        let v = self.send_json(self.build(Method::GET, &url)).await?;
        Ok(v.pointer("/data/list")
            .and_then(|l| l.as_array())
            .cloned()
            .unwrap_or_default())
    }

    pub async fn addr_list(&self) -> Result<Vec<Value>, String> {
        let url = format!("{}/api/ticket/addr/list", self.endpoints.show);
        let v = self.send_json(self.build(Method::GET, &url)).await?;
        Ok(v.pointer("/data/addr_list")
            .and_then(|l| l.as_array())
            .cloned()
            .unwrap_or_default())
    }

    pub async fn prepare(&self, project_id: u64, payload: &Value) -> Result<Value, String> {
        let url = format!(
            "{}/api/ticket/order/prepare?project_id={}",
            self.endpoints.show, project_id
        );
        self.send_json(self.build(Method::POST, &url).json(payload)).await
    }

    pub async fn create_order(
        &self,
        project_id: u64,
        ptoken: &str,
        payload: &Value,
    ) -> Result<Value, String> {
        let url = format!(
            "{}/api/ticket/order/createV2?project_id={}&ptoken={}",
            self.endpoints.show,
            project_id,
            urlencode(ptoken)
        );
        self.send_json(self.build(Method::POST, &url).json(payload)).await
    }

    pub async fn pay_param(&self, order_id: &str) -> Result<Value, String> {
        let url = format!(
            "{}/api/ticket/order/getPayParam?order_id={}",
            self.endpoints.show,
            urlencode(order_id)
        );
        self.send_json(self.build(Method::GET, &url)).await
    }
}

pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// 解析 `errno`（老接口）或 `code`（新接口）
pub fn errno_of(v: &Value) -> i64 {
    v.get("errno")
        .and_then(|x| x.as_i64())
        .or_else(|| v.get("code").and_then(|x| x.as_i64()))
        .unwrap_or(-1)
}

pub fn msg_of(v: &Value) -> String {
    v.get("msg")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("message").and_then(|x| x.as_str()))
        .unwrap_or("")
        .to_string()
}

pub fn sample_task_json(project_id: u64) -> Value {
    json!({
        "project_id": project_id,
        "screen_id": 0,
        "sku_id": 0,
        "count": 1,
        "pay_money": 0,
        "buyer_info": [],
        "deliver_info": {},
    })
}
