use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::State;
use axum::response::Html;
use axum::routing::{get, post};
use axum::{Json, Router};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::notify::{build_http_client, send_test_notifications, NotifyResult};
use crate::ntp::{NtpSample, TimeEngine};
use crate::storage::{LocalStore, StoreData};

const UI_HTML: &str = include_str!("ui.html");

#[derive(Clone)]
pub struct AppState {
    pub time: TimeEngine,
    pub store: Arc<LocalStore>,
    pub http: Client,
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

    // Kick off non-blocking Mainland China NTP sync in background.
    let time_bg = time.clone();
    tokio::spawn(async move {
        let _ = time_bg.sync_mainland().await;
    });

    let state = AppState { time, store, http };

    let app = Router::new()
        .route("/", get(serve_ui))
        .route("/api/health", get(api_health))
        .route("/api/ntp/status", get(api_ntp_status))
        .route("/api/ntp/sync", post(api_ntp_sync))
        .route("/api/config", get(api_get_config))
        .route("/api/config/notify", post(api_save_notify))
        .route("/api/notify/test", post(api_test_notify))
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
