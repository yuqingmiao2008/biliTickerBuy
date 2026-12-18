use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::response::Html;
use axum::routing::{get, post};
use axum::{Json, Router};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::bili::{merge_cookies, BiliClient, Endpoints};
use crate::buy::{run_buy, BuyEngine, BuyStatus, BuyTask};
use crate::notify::{build_http_client, send_test_notifications, NotifyResult};
use crate::ntp::{NtpSample, TimeEngine};
use crate::ctoken::{CTokenRuntime, WindowState};
use crate::site::{build_config, build_context, parse_local_time_ms, MonitorState};
use crate::storage::{Account, LocalStore, StoreData};
use std::sync::atomic::Ordering;
use std::time::Duration;

const UI_HTML: &str = include_str!("ui.html");

#[derive(Clone)]
pub struct AppState {
    pub time: TimeEngine,
    pub store: Arc<LocalStore>,
    pub http: Client,
    pub bili: Arc<BiliClient>,
    pub buy: Arc<BuyEngine>,
    pub monitor: Arc<MonitorState>,
    pub data_dir: PathBuf,
}

#[derive(Serialize)]
struct HealthResponse {
    ok: bool,
    version: &'static str,
    now_ms: i64,
}

#[derive(Deserialize)]
struct NotifyConfigPayload {
    bark_url: String,
    serverchan_key: String,
    pushplus_token: String,
}

#[derive(Deserialize)]
struct QrPollQuery {
    key: String,
}

#[derive(Deserialize)]
struct ProjectPayload {
    project_id: u64,
}

#[derive(Deserialize)]
struct BuyersQuery {
    project_id: u64,
}

pub struct ServerHandle {
    pub addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl ServerHandle {
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn stop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

pub async fn start_local_server(
    data_dir: PathBuf,
    bind_addr: &str,
) -> Result<ServerHandle, String> {
    let time = TimeEngine::new();
    let store = Arc::new(LocalStore::open(&data_dir));
    let http = build_http_client()?;

    // 默认使用当前激活账号的 cookie
    let snap = store.snapshot();
    let cookie = snap
        .accounts
        .iter()
        .find(|a| Some(&a.uid) == snap.active_uid.as_ref())
        .map(|a| a.cookie_str.clone())
        .unwrap_or_default();
    let bili = Arc::new(BiliClient::new(Endpoints::from_env(), cookie));
    let buy = Arc::new(BuyEngine::new());

    // Kick off non-blocking Mainland China NTP sync in background.
    let time_bg = time.clone();
    tokio::spawn(async move {
        let _ = time_bg.sync_mainland().await;
    });

    let state = AppState {
        time,
        store,
        http,
        bili,
        buy,
        monitor: Arc::new(MonitorState::new()),
        data_dir: data_dir.clone(),
    };

    let app = Router::new()
        .route("/", get(serve_ui))
        .route("/api/health", get(api_health))
        .route("/api/ntp/status", get(api_ntp_status))
        .route("/api/ntp/sync", post(api_ntp_sync))
        .route("/api/config", get(api_get_config))
        .route("/api/config/notify", post(api_save_notify))
        .route("/api/notify/test", post(api_test_notify))
        .route("/api/login/status", get(api_login_status))
        .route("/api/login/qr", post(api_login_qr))
        .route("/api/login/qr/poll", get(api_login_qr_poll))
        .route("/api/project/detail", post(api_project_detail))
        .route("/api/buyers", get(api_buyers))
        .route("/api/buy/start", post(api_buy_start))
        .route("/api/buy/stop", post(api_buy_stop))
        .route("/api/buy/status", get(api_buy_status))
        .route("/api/status", get(api_status))
        .route("/api/logs", get(api_logs))
        .route("/api/login/poll", post(api_login_poll))
        .route("/api/fingerprint", post(api_fingerprint))
        .route("/api/project", post(api_project))
        .route("/api/search", post(api_search))
        .route("/api/build", post(api_build))
        .route("/api/start", post(api_start))
        .route("/api/stop", post(api_stop))
        .route("/api/monitor/start", post(api_monitor_start))
        .route("/api/monitor/stop", post(api_monitor_stop))
        .route("/api/presets", get(api_presets))
        .route("/api/presets/save", post(api_preset_save))
        .route("/api/presets/load", post(api_preset_load))
        .route("/api/presets/delete", post(api_preset_delete))
        .with_state(state);

    let listener = TcpListener::bind(bind_addr)
        .await
        .map_err(|e| format!("failed to bind {bind_addr}: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("failed to read local addr: {e}"))?;

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
    });

    Ok(ServerHandle {
        addr,
        shutdown_tx: Some(shutdown_tx),
    })
}

async fn serve_ui() -> Html<&'static str> {
    Html(UI_HTML)
}

async fn api_health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        ok: true,
        version: env!("CARGO_PKG_VERSION"),
        now_ms: state.time.now_ms_i64(),
    })
}

async fn api_ntp_status(State(state): State<AppState>) -> Json<NtpSample> {
    Json(state.time.status())
}

async fn api_ntp_sync(State(state): State<AppState>) -> Json<NtpSample> {
    if let Some(sample) = state.time.sync_mainland().await {
        Json(sample)
    } else {
        Json(state.time.status())
    }
}

async fn api_get_config(State(state): State<AppState>) -> Json<StoreData> {
    Json(state.store.snapshot())
}

async fn api_save_notify(
    State(state): State<AppState>,
    Json(payload): Json<NotifyConfigPayload>,
) -> Json<serde_json::Value> {
    state.store.update_notify(
        payload.bark_url,
        payload.serverchan_key,
        payload.pushplus_token,
    );
    Json(serde_json::json!({ "ok": true }))
}

async fn api_test_notify(State(state): State<AppState>) -> Json<Vec<NotifyResult>> {
    let snap = state.store.snapshot();
    let results = send_test_notifications(
        &state.http,
        &snap.bark_url,
        &snap.serverchan_key,
        &snap.pushplus_token,
        "BTB Rust Core 测试通知",
        "Rust 原生内核运行正常，国内推送通道连通。",
    )
    .await;
    Json(results)
}

// ---------------- 登录 ----------------

async fn api_login_status(State(state): State<AppState>) -> Json<serde_json::Value> {
    let has_cookie = !state.bili.cookie().is_empty();
    match state.bili.nav().await {
        Ok(nav) => Json(serde_json::json!({
            "ok": true, "logged_in": nav.logged_in, "uname": nav.uname, "mid": nav.mid, "has_cookie": has_cookie,
        })),
        Err(e) => Json(serde_json::json!({
            "ok": false, "logged_in": false, "error": e, "has_cookie": has_cookie,
        })),
    }
}

async fn api_login_qr(State(state): State<AppState>) -> Json<serde_json::Value> {
    match state.bili.qr_generate().await {
        Ok((url, key)) => {
            let svg = qrcode::QrCode::new(url.as_bytes())
                .map(|c| {
                    c.render::<qrcode::render::svg::Color>()
                        .min_dimensions(240, 240)
                        .quiet_zone(true)
                        .build()
                })
                .unwrap_or_default();
            Json(serde_json::json!({ "ok": true, "key": key, "url": url, "qrcode_key": key, "svg": svg }))
        }
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

async fn api_login_qr_poll(
    State(state): State<AppState>,
    Query(q): Query<QrPollQuery>,
) -> Json<serde_json::Value> {
    match state.bili.qr_poll(&q.key).await {
        Ok(poll) => {
            if poll.code == 0 && poll.state == 0 {
                let merged = merge_cookies(&state.bili.cookie(), &poll.cookies);
                state.bili.set_cookie(merged.clone());
                let uid = state
                    .bili
                    .cookie_of("DedeUserID")
                    .unwrap_or_else(|| "0".to_string());
                let uname = state.bili.nav().await.map(|n| n.uname).unwrap_or_default();
                state.store.upsert_account(Account {
                    uid: uid.clone(),
                    name: if uname.is_empty() { format!("uid {uid}") } else { uname.clone() },
                    cookie_str: merged,
                    level: 0,
                });
                state.store.set_active_uid(uid.clone());
                Json(serde_json::json!({
                    "ok": true, "state": 0, "message": "登录成功", "logged_in": true, "uname": uname, "uid": uid,
                }))
            } else {
                Json(serde_json::json!({
                    "ok": true, "state": poll.state, "message": poll.message, "logged_in": false,
                }))
            }
        }
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

// ---------------- 项目 / 购票 ----------------

async fn api_project_detail(
    State(state): State<AppState>,
    Json(payload): Json<ProjectPayload>,
) -> Json<serde_json::Value> {
    match state.bili.project_detail(payload.project_id).await {
        Ok(v) => Json(serde_json::json!({ "ok": true, "data": v.get("data").cloned().unwrap_or(v) })),
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

async fn api_buyers(
    State(state): State<AppState>,
    Query(q): Query<BuyersQuery>,
) -> Json<serde_json::Value> {
    match state.bili.buyer_list(q.project_id).await {
        Ok(list) => Json(serde_json::json!({ "ok": true, "buyers": list })),
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

async fn api_buy_start(
    State(state): State<AppState>,
    Json(task): Json<BuyTask>,
) -> Json<serde_json::Value> {
    if task.project_id == 0 || task.sku_id == 0 {
        return Json(serde_json::json!({ "ok": false, "error": "project_id / sku_id 必填" }));
    }
    if state.bili.cookie().is_empty() {
        return Json(serde_json::json!({ "ok": false, "error": "尚未登录，请先扫码登录" }));
    }
    if state.buy.snapshot().running {
        return Json(serde_json::json!({ "ok": false, "error": "已有一个抢票任务在运行" }));
    }
    state.buy.reset();
    let client = state.bili.clone();
    let time = state.time.clone();
    let engine = state.buy.clone();
    tokio::spawn(async move {
        let _ = run_buy(client, time, task, engine).await;
    });
    Json(serde_json::json!({ "ok": true, "started": true }))
}

async fn api_buy_stop(State(state): State<AppState>) -> Json<serde_json::Value> {
    state.buy.stop();
    Json(serde_json::json!({ "ok": true }))
}

async fn api_buy_status(State(state): State<AppState>) -> Json<BuyStatus> {
    Json(state.buy.snapshot())
}

// ---------------- 独立版 UI 兼容层 ----------------

#[derive(Deserialize)]
struct LogsQuery {
    after: Option<u32>,
}

#[derive(Deserialize)]
struct PollPayload {
    key: String,
}

fn resolve_project_input(text: &str) -> Result<(u64, String), String> {
    let t = text.trim();
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
        let id: u64 = t.parse().map_err(|_| "项目 ID 不合法".to_string())?;
        return Ok((id, t.to_string()));
    }
    // 链接：优先取 id= / projectId= 等参数
    for key in ["id=", "projectId=", "project_id=", "itemsId=", "itemId="] {
        if let Some(pos) = t.find(key) {
            let rest = &t[pos + key.len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                if let Ok(id) = digits.parse::<u64>() {
                    return Ok((id, t.to_string()));
                }
            }
        }
    }
    // 兜底：找最长的一段 5 位以上数字
    let mut best = String::new();
    let mut cur = String::new();
    for c in t.chars() {
        if c.is_ascii_digit() {
            cur.push(c);
        } else {
            if cur.len() >= 5 && cur.len() > best.len() {
                best = cur.clone();
            }
            cur.clear();
        }
    }
    if cur.len() >= 5 && cur.len() > best.len() {
        best = cur;
    }
    let id: u64 = best.parse().map_err(|_| format!("没从链接里解析出项目 ID：{t}"))?;
    Ok((id, t.to_string()))
}

fn task_from_config(cfg: &Value, interval_ms: u64, start_at_ms: i64) -> Result<BuyTask, String> {
    let mut extra = serde_json::Map::new();
    if let Some(obj) = cfg.as_object() {
        for (k, v) in obj {
            if matches!(
                k.as_str(),
                "project_id" | "screen_id" | "sku_id" | "count" | "order_type" | "pay_money"
                    | "buyer_info" | "deliver_info" | "start_at_ms" | "retry_limit" | "interval_ms"
                    | "browser_state" | "touchend" | "visibilitychange" | "device_pixel_ratio"
                    | "history_length" | "user_agent_length"
            ) {
                continue;
            }
            extra.insert(k.clone(), v.clone());
        }
    }
    let project_id = cfg.get("project_id").and_then(|v| v.as_u64()).ok_or("配置缺少 project_id")?;
    let screen_id = cfg.get("screen_id").and_then(|v| v.as_u64()).ok_or("配置缺少 screen_id")?;
    let sku_id = cfg.get("sku_id").and_then(|v| v.as_u64()).ok_or("配置缺少 sku_id")?;
    Ok(BuyTask {
        project_id,
        screen_id,
        sku_id,
        count: cfg.get("count").and_then(|v| v.as_u64()).unwrap_or(1) as u32,
        order_type: cfg.get("order_type").and_then(|v| v.as_u64()).unwrap_or(1) as u32,
        pay_money: cfg.get("pay_money").and_then(|v| v.as_i64()).unwrap_or(0),
        buyer_info: cfg.get("buyer_info").cloned().unwrap_or(serde_json::json!([])),
        deliver_info: cfg.get("deliver_info").cloned().unwrap_or(serde_json::json!({})),
        start_at_ms,
        retry_limit: 200,
        interval_ms: interval_ms.max(10),
        browser_state: None,
        touchend: 0,
        visibilitychange: 0,
        device_pixel_ratio: 1.0,
        history_length: 2,
        user_agent_length: None,
        extra,
    })
}

async fn api_status(State(state): State<AppState>) -> Json<Value> {
    let nav = state.bili.nav().await.ok();
    let s = state.buy.snapshot();
    let snap = state.store.snapshot();
    let finished = if !s.running && s.stage != "idle" && !s.stage.is_empty() {
        s.message.clone()
    } else {
        String::new()
    };
    Json(serde_json::json!({
        "login": {
            "logged_in": nav.as_ref().map(|n| n.logged_in).unwrap_or(false),
            "username": nav.as_ref().map(|n| n.uname.clone()).unwrap_or_default(),
        },
        "accounts": snap.accounts.iter().map(|a| serde_json::json!({"name": a.name, "uid": a.uid})).collect::<Vec<_>>(),
        "phone": "",
        "running": s.running,
        "stage": match s.stage.as_str() {
            "idle" => "空闲", "waiting" => "等待开抢", "prepare" => "订单准备", "create" => "创建订单",
            "success" => "已完成", "failed" => "失败", "stopped" => "已停止", other => other,
        },
        "order_id": s.order_id,
        "finished": finished,
        "payment_url": s.payment_url,
        "monitor": {
            "running": state.monitor.running.load(Ordering::SeqCst),
            "hits": state.monitor.hits.load(Ordering::SeqCst),
            "last": state.monitor.last.read().clone(),
        },
        "runs": state.buy.runs_snapshot().iter().map(|(uid, r)| {
            let name = snap.accounts.iter().find(|a| &a.uid == uid).map(|a| a.name.clone()).unwrap_or_else(|| uid.clone());
            serde_json::json!({
                "uid": uid, "name": name, "stage": r.stage, "message": r.message,
                "attempts": r.attempts, "order_id": r.order_id, "running": r.running,
            })
        }).collect::<Vec<_>>(),
    }))
}

async fn api_logs(State(state): State<AppState>, Query(q): Query<LogsQuery>) -> Json<Value> {
    let (lines, next) = state.buy.logs().since(q.after.unwrap_or(0));
    Json(serde_json::json!({ "lines": lines, "next": next }))
}

async fn api_login_poll(State(state): State<AppState>, Json(p): Json<PollPayload>) -> Json<Value> {
    match state.bili.qr_poll(&p.key).await {
        Ok(poll) => {
            if poll.code == 0 && poll.state == 0 {
                let merged = merge_cookies(&state.bili.cookie(), &poll.cookies);
                state.bili.set_cookie(merged.clone());
                let uid = state.bili.cookie_of("DedeUserID").unwrap_or_else(|| "0".to_string());
                let uname = state.bili.nav().await.map(|n| n.uname).unwrap_or_default();
                state.store.upsert_account(Account {
                    uid: uid.clone(),
                    name: if uname.is_empty() { format!("uid {uid}") } else { uname.clone() },
                    cookie_str: merged,
                    level: 0,
                });
                state.store.set_active_uid(uid);
                Json(serde_json::json!({ "ok": true, "status": "confirmed", "message": "登录成功", "username": uname }))
            } else if poll.code == 0 && poll.state == 86038 {
                Json(serde_json::json!({ "ok": false, "status": "failed", "message": "二维码已失效" }))
            } else {
                Json(serde_json::json!({ "ok": true, "status": "timeout", "message": poll.message }))
            }
        }
        Err(e) => Json(serde_json::json!({ "ok": false, "status": "failed", "message": e })),
    }
}

fn apply_browser(task: &mut BuyTask, browser: Option<&Value>) {
    if let Some(b) = browser {
        if let Some(ws) = b.get("state") {
            if let Ok(w) = serde_json::from_value::<WindowState>(ws.clone()) {
                task.browser_state = Some(w);
            }
        }
        task.touchend = b.get("touchend").and_then(|v| v.as_i64()).unwrap_or(0);
        task.visibilitychange = b.get("visibilitychange").and_then(|v| v.as_i64()).unwrap_or(0);
        task.device_pixel_ratio = b.get("device_pixel_ratio").and_then(|v| v.as_f64()).unwrap_or(1.0);
        task.history_length = b.get("history_length").and_then(|v| v.as_i64()).unwrap_or(2);
        task.user_agent_length = b.get("user_agent_length").and_then(|v| v.as_i64());
    }
}

async fn api_fingerprint(Json(b): Json<Value>) -> Json<Value> {
    let state = b.get("state").cloned().unwrap_or(Value::Null);
    let ws: WindowState = match serde_json::from_value(state.clone()) {
        Ok(w) => w,
        Err(e) => return Json(serde_json::json!({ "ok": false, "error": format!("浏览器指纹字段不完整：{e}") })),
    };
    let now = crate::ntp::system_now_ms() as i64;
    let rt = CTokenRuntime::init(
        &ws,
        b.get("history_length").and_then(|v| v.as_i64()).unwrap_or(2),
        b.get("user_agent_length").and_then(|v| v.as_i64()).unwrap_or(140),
        b.get("href_length").and_then(|v| v.as_i64()).unwrap_or(76),
        b.get("device_pixel_ratio").and_then(|v| v.as_f64()).unwrap_or(1.0),
        now,
        b.get("touchend").and_then(|v| v.as_i64()).unwrap_or(0),
        b.get("visibilitychange").and_then(|v| v.as_i64()).unwrap_or(0),
        now,
    );
    let ctoken = rt.prepare_ctoken(now);
    Json(serde_json::json!({ "ok": true, "ctoken": ctoken, "length": ctoken.len(), "state": state }))
}

async fn api_project(State(state): State<AppState>, Json(body): Json<Value>) -> Json<Value> {
    let text = body.get("project").and_then(|v| v.as_str()).unwrap_or("");
    let (pid, resolved) = match resolve_project_input(text) {
        Ok(v) => v,
        Err(e) => return Json(serde_json::json!({ "ok": false, "error": e })),
    };
    let detail = match state.bili.project_detail(pid).await {
        Ok(v) => v,
        Err(e) => return Json(serde_json::json!({ "ok": false, "error": e })),
    };
    let uname = state.bili.nav().await.map(|n| n.uname).unwrap_or_default();
    let mut ctx = build_context(&detail, pid, &uname, &resolved);
    if let Ok(buyers) = state.bili.buyer_list(pid).await {
        ctx["buyers"] = Value::Array(buyers);
    }
    if let Ok(addrs) = state.bili.addr_list().await {
        ctx["addresses"] = Value::Array(addrs);
    }
    Json(serde_json::json!({ "ok": true, "project_id": pid, "context": ctx }))
}

async fn api_search(State(state): State<AppState>, Json(body): Json<Value>) -> Json<Value> {
    let kw = body.get("keyword").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if kw.is_empty() {
        return Json(serde_json::json!({ "ok": false, "error": "搜索关键词为空" }));
    }
    match state.bili.search(&kw, 1, 20).await {
        Ok(v) => {
            let list = v
                .pointer("/data/result")
                .or_else(|| v.pointer("/data/list"))
                .and_then(|a| a.as_array())
                .cloned()
                .unwrap_or_default();
            let items: Vec<Value> = list
                .iter()
                .take(20)
                .map(|it| {
                    serde_json::json!({
                        "id": it.get("id").or_else(|| it.get("ticket_id")).map(|x| x.to_string().trim_matches('"').to_string()).unwrap_or_default(),
                        "title": it.get("project_name").or_else(|| it.get("title")).and_then(|x| x.as_str()).unwrap_or("未知活动"),
                        "city": it.get("city").and_then(|x| x.as_str()).unwrap_or(""),
                        "venue": it.get("venue_name").and_then(|x| x.as_str()).unwrap_or(""),
                        "time": it.get("tlabel").or_else(|| it.get("start_time")).and_then(|x| x.as_str()).unwrap_or(""),
                    })
                })
                .collect();
            Json(serde_json::json!({ "ok": true, "keyword": kw, "items": items }))
        }
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

async fn api_build(Json(body): Json<Value>) -> Json<Value> {
    let ctx = body.get("context").cloned().unwrap_or(Value::Null);
    let sel = body.get("selection").cloned().unwrap_or(Value::Null);
    let phone_raw = body
        .get("phone")
        .and_then(|v| v.as_str())
        .or_else(|| sel.get("phone").and_then(|v| v.as_str()))
        .unwrap_or("");
    let phone: String = phone_raw.chars().filter(|c| c.is_ascii_digit()).collect();
    match build_config(&ctx, &sel, &phone) {
        Ok(cfg) => Json(serde_json::json!({ "ok": true, "config": cfg })),
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

async fn api_start(State(state): State<AppState>, Json(body): Json<Value>) -> Json<Value> {
    let text = body.get("config_text").and_then(|v| v.as_str()).unwrap_or("");
    let cfg: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return Json(serde_json::json!({ "ok": false, "error": format!("配置不是合法 JSON：{e}") })),
    };
    if state.bili.cookie().is_empty() {
        return Json(serde_json::json!({ "ok": false, "error": "尚未登录，请先扫码登录" }));
    }
    if state.buy.snapshot().running {
        return Json(serde_json::json!({ "ok": false, "error": "已有一个抢票任务在运行" }));
    }
    let interval = body.get("interval").and_then(|v| v.as_u64()).unwrap_or(500);
    let start_at = body
        .get("time_start")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .and_then(parse_local_time_ms)
        .unwrap_or(0);
    let mut task = match task_from_config(&cfg, interval, start_at) {
        Ok(t) => t,
        Err(e) => return Json(serde_json::json!({ "ok": false, "error": e })),
    };
    apply_browser(&mut task, body.get("browser"));
    let multi = body.get("multi_account").and_then(|v| v.as_bool()).unwrap_or(false);
    let accounts = state.store.snapshot().accounts;
    if multi && accounts.len() > 1 {
        state.buy.reset();
        let mut names = Vec::new();
        for a in accounts {
            let client = Arc::new(BiliClient::new(Endpoints::from_env(), a.cookie_str.clone()));
            state.buy.start_run(&a.uid, &a.name);
            names.push(a.name.clone());
            let task2 = task.clone();
            let eng = state.buy.clone();
            let tm = state.time.clone();
            let key = a.uid.clone();
            tokio::spawn(async move {
                let _ = crate::buy::run_buy_for(client, tm, task2, eng, &key).await;
            });
        }
        return Json(serde_json::json!({ "ok": true, "tasks": names, "multi": true }));
    }
    state.buy.reset();
    let client = state.bili.clone();
    let time = state.time.clone();
    let engine = state.buy.clone();
    tokio::spawn(async move {
        let _ = run_buy(client, time, task, engine).await;
    });
    Json(serde_json::json!({ "ok": true }))
}

async fn api_stop(State(state): State<AppState>) -> Json<Value> {
    state.buy.stop();
    Json(serde_json::json!({ "ok": true }))
}

fn ticket_available(detail: &Value, sku_id: u64) -> Option<(bool, String)> {
    let screens = detail.pointer("/data/screen_list").and_then(|v| v.as_array())?;
    for s in screens {
        let tickets = match s.get("ticket_list").and_then(|v| v.as_array()) {
            Some(t) => t,
            None => continue,
        };
        for t in tickets {
            if t.get("id").and_then(|v| v.as_u64()) == Some(sku_id) {
                let status = t.pointer("/sale_flag/display_name").and_then(|v| v.as_str()).unwrap_or("");
                let flag = t.pointer("/sale_flag/number").and_then(|v| v.as_i64()).unwrap_or(0);
                let blocked = matches!(status, "售罄" | "暂时售罄" | "不可售" | "停售" | "不可用" | "未开始" | "已结束" | "未完成" | "下架" | "已取消" | "不在白名单");
                let ok = !blocked && !matches!(flag, 1 | 3 | 4 | 5 | 8 | 9 | 101 | 102 | 103 | 105 | 106);
                return Some((ok, format!("{} (flag {})", status, flag)));
            }
        }
    }
    None
}

async fn api_monitor_start(State(state): State<AppState>, Json(body): Json<Value>) -> Json<Value> {
    let text = body.get("config_text").and_then(|v| v.as_str()).unwrap_or("");
    let cfg: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return Json(serde_json::json!({ "ok": false, "error": format!("配置不是合法 JSON：{e}") })),
    };
    let pid = cfg.get("project_id").and_then(|v| v.as_u64()).unwrap_or(0);
    let sku = cfg.get("sku_id").and_then(|v| v.as_u64()).unwrap_or(0);
    if pid == 0 || sku == 0 {
        return Json(serde_json::json!({ "ok": false, "error": "配置缺少 project_id / sku_id" }));
    }
    let interval = body.get("interval").and_then(|v| v.as_u64()).unwrap_or(3000).clamp(1000, 10000);
    let auto_buy = body.get("auto_buy").and_then(|v| v.as_bool()).unwrap_or(true);
    state.monitor.stop();
    state.monitor.running.store(true, Ordering::SeqCst);
    state.monitor.hits.store(0, Ordering::SeqCst);
    state.monitor.cancel.store(false, Ordering::SeqCst);

    let st2 = state.clone();
    tokio::spawn(async move {
        loop {
            if st2.monitor.cancel.load(Ordering::SeqCst) {
                break;
            }
            match st2.bili.project_detail(pid).await {
                Ok(v) => match ticket_available(&v, sku) {
                    Some((ok, status)) => {
                        *st2.monitor.last.write() = format!("sku {} · {}", sku, status);
                        if ok {
                            st2.monitor.hits.fetch_add(1, Ordering::SeqCst);
                            if auto_buy && !st2.buy.snapshot().running {
                                if let Ok(task) = task_from_config(&cfg, 200, 0) {
                                    st2.buy.reset();
                                    let c = st2.bili.clone();
                                    let t = st2.time.clone();
                                    let e = st2.buy.clone();
                                    tokio::spawn(async move {
                                        let _ = run_buy(c, t, task, e).await;
                                    });
                                }
                            }
                        }
                    }
                    None => *st2.monitor.last.write() = "未找到目标 SKU".into(),
                },
                Err(e) => *st2.monitor.last.write() = format!("查询失败：{e}"),
            }
            tokio::time::sleep(Duration::from_millis(interval)).await;
        }
        st2.monitor.running.store(false, Ordering::SeqCst);
    });
    Json(serde_json::json!({ "ok": true }))
}

async fn api_monitor_stop(State(state): State<AppState>) -> Json<Value> {
    state.monitor.stop();
    Json(serde_json::json!({ "ok": true }))
}

fn preset_dir(state: &AppState) -> PathBuf {
    let dir = state.data_dir.join("presets");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn preset_path(state: &AppState, name: &str) -> Option<PathBuf> {
    let safe: String = name
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' || (c as u32) >= 0x4e00 { c } else { '_' })
        .take(40)
        .collect();
    if safe.is_empty() {
        None
    } else {
        Some(preset_dir(state).join(format!("{safe}.json")))
    }
}

async fn api_presets(State(state): State<AppState>) -> Json<Value> {
    let dir = preset_dir(&state);
    let mut items: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.ends_with(".json"))
                .map(|n| n.trim_end_matches(".json").to_string())
                .collect()
        })
        .unwrap_or_default();
    items.sort();
    Json(serde_json::json!({ "ok": true, "items": items }))
}

async fn api_preset_save(State(state): State<AppState>, Json(body): Json<Value>) -> Json<Value> {
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let p = match preset_path(&state, &name) {
        Some(p) => p,
        None => return Json(serde_json::json!({ "ok": false, "error": "方案名不能为空" })),
    };
    let payload = serde_json::json!({
        "name": name,
        "config_text": body.get("config_text").and_then(|v| v.as_str()).unwrap_or(""),
        "time_start": body.get("time_start").and_then(|v| v.as_str()).unwrap_or(""),
        "interval": body.get("interval").and_then(|v| v.as_u64()).unwrap_or(500),
        "project_id": body.get("project_id").cloned().unwrap_or(Value::Null),
        "project_name": body.get("project_name").and_then(|v| v.as_str()).unwrap_or(""),
    });
    let ok = std::fs::write(&p, serde_json::to_string_pretty(&payload).unwrap_or_default()).is_ok();
    Json(serde_json::json!({ "ok": ok, "name": name, "error": if ok { Value::Null } else { json!("写入失败") } }))
}

async fn api_preset_load(State(state): State<AppState>, Json(body): Json<Value>) -> Json<Value> {
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let p = match preset_path(&state, name) {
        Some(p) if p.exists() => p,
        _ => return Json(serde_json::json!({ "ok": false, "error": "方案不存在" })),
    };
    match std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
        Some(v) => Json(serde_json::json!({ "ok": true, "preset": v })),
        None => Json(serde_json::json!({ "ok": false, "error": "方案读取失败" })),
    }
}

async fn api_preset_delete(State(state): State<AppState>, Json(body): Json<Value>) -> Json<Value> {
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
    match preset_path(&state, name) {
        Some(p) if p.exists() && std::fs::remove_file(p.clone()).is_ok() => Json(serde_json::json!({ "ok": true })),
        _ => Json(serde_json::json!({ "ok": false, "error": "方案不存在" })),
    }
}
