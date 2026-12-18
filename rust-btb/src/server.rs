use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::response::Html;
use axum::routing::{get, post};
use axum::{Json, Router};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::bili::{merge_cookies, BiliClient, Endpoints};
use crate::buy::{run_buy, BuyEngine, BuyStatus, BuyTask};
use crate::notify::{build_http_client, send_test_notifications, NotifyResult};
use crate::ntp::{NtpSample, TimeEngine};
use crate::storage::{Account, LocalStore, StoreData};

const UI_HTML: &str = include_str!("ui.html");

#[derive(Clone)]
pub struct AppState {
    pub time: TimeEngine,
    pub store: Arc<LocalStore>,
    pub http: Client,
    pub bili: Arc<BiliClient>,
    pub buy: Arc<BuyEngine>,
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

    let state = AppState { time, store, http, bili, buy };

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
            Json(serde_json::json!({ "ok": true, "url": url, "qrcode_key": key, "svg": svg }))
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
