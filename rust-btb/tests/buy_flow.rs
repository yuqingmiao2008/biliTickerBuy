use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::net::TcpListener;

use btb_core::bili::{merge_cookies, BiliClient, Endpoints};
use btb_core::buy::{run_buy, run_buy_for, BuyEngine, BuyTask};
use btb_core::ntp::TimeEngine;

struct MockState {
    creates: AtomicUsize,
    create_mode: &'static str,
}

async fn mock_nav() -> Json<Value> {
    Json(json!({ "code": 0, "data": { "isLogin": true, "uname": "tester", "mid": 42 } }))
}

async fn mock_qr_generate() -> Json<Value> {
    Json(json!({ "code": 0, "data": { "url": "https://passport.bilibili.com/h5/login?k=k1", "qrcode_key": "k1" } }))
}

async fn mock_qr_poll() -> impl IntoResponse {
    let mut headers = HeaderMap::new();
    headers.insert(
        "set-cookie",
        "SESSDATA=abc123; Path=/; HttpOnly".parse().unwrap(),
    );
    let body = Json(json!({ "code": 0, "data": { "code": 0, "message": "ok" } }));
    (headers, body)
}

async fn mock_project() -> Json<Value> {
    Json(json!({
        "errno": 0,
        "data": { "id": 1001, "name": "测试演出", "screen_list": [ { "id": 5, "name": "周五场" } ] }
    }))
}

async fn mock_buyers() -> Json<Value> {
    Json(json!({ "errno": 0, "data": { "list": [ { "id": 11, "name": "张三" } ] } }))
}

async fn mock_prepare(Json(body): Json<Value>) -> Json<Value> {
    // prepare 的 token 现在应是 ctoken（44 字节 base64，解码 32 字节）
    let tok = body.get("token").and_then(|v| v.as_str()).unwrap_or("");
    assert_eq!(btb_core::ctoken::base64_decode(tok).len(), 32, "prepare token 应是 ctoken: {tok}");
    Json(json!({ "errno": 0, "data": { "token": "ordertoken", "ptoken": "abc==" } }))
}

async fn mock_create(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> Json<Value> {
    // 校验 createV2 的必要字段确实被带上
    assert_eq!(body.get("project_id").and_then(|v| v.as_u64()), Some(1001));
    assert_eq!(body.get("token").and_then(|v| v.as_str()), Some("ordertoken"));
    assert_eq!(body.get("ptoken").and_then(|v| v.as_str()), Some("abc"));
    assert!(body.get("buyer_info").and_then(|v| v.as_str()).unwrap_or("").contains("张三"));
    assert_eq!(body.get("buyer").and_then(|v| v.as_str()), Some("张三"), "createV2 必须带联系人姓名");
    assert_eq!(body.get("tel").and_then(|v| v.as_str()), Some("13800000000"), "createV2 必须带手机号");
    assert!(body.get("detail").is_none(), "detail 不应透传");
    let ct = body.get("ctoken").and_then(|v| v.as_str()).unwrap_or("");
    assert_eq!(btb_core::ctoken::base64_decode(ct).len(), 32, "createV2 应带 ctoken: {ct}");
    let n = st.creates.fetch_add(1, Ordering::SeqCst);
    if st.create_mode == "terminal" {
        return Json(json!({ "errno": 100048, "msg": "有尚未完成订单" }));
    }
    if n == 0 {
        Json(json!({ "errno": 100034, "msg": "活动太火爆，请稍后再试" }))
    } else {
        Json(json!({ "errno": 0, "msg": "ok", "data": { "orderId": 987654 } }))
    }
}

async fn spawn_mock(mode: &'static str) -> (String, Arc<MockState>) {
    let st = Arc::new(MockState {
        creates: AtomicUsize::new(0),
        create_mode: mode,
    });
    let app = Router::new()
        .route("/x/web-interface/nav", get(mock_nav))
        .route("/x/passport-login/web/qrcode/generate", get(mock_qr_generate))
        .route("/x/passport-login/web/qrcode/poll", get(mock_qr_poll))
        .route("/api/ticket/project/getV2", get(mock_project))
        .route("/api/ticket/buyer/list", get(mock_buyers))
        .route("/api/ticket/addr/list", get(|| async { Json(json!({"errno":0,"data":{"addr_list":[]}})) }))
        .route("/api/ticket/order/prepare", post(mock_prepare))
        .route("/api/ticket/order/createV2", post(mock_create))
        .with_state(st.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{}", addr), st)
}

fn client_for(base: &str) -> BiliClient {
    BiliClient::new(
        Endpoints {
            passport: base.to_string(),
            api: base.to_string(),
            show: base.to_string(),
        },
        String::new(),
    )
}

fn task_for() -> BuyTask {
    BuyTask {
        project_id: 1001,
        screen_id: 5,
        sku_id: 7,
        count: 1,
        order_type: 1,
        pay_money: 68000,
        buyer_info: json!([{ "id": 11, "name": "张三" }]),
        deliver_info: json!({}),
        start_at_ms: 0,
        retry_limit: 5,
        interval_ms: 10,
        browser_state: None,
        touchend: 0,
        visibilitychange: 0,
        device_pixel_ratio: 1.0,
        history_length: 2,
        user_agent_length: None,
        extra: {
            let mut m = serde_json::Map::new();
            m.insert("buyer".into(), json!("张三"));
            m.insert("tel".into(), json!("13800000000"));
            m.insert("phone".into(), json!("13800000000"));
            m.insert("detail".into(), json!("should-not-pass"));
            m
        },
    }
}

#[tokio::test]
async fn login_qr_and_project_flow() {
    let (base, _st) = spawn_mock("ok").await;
    let c = client_for(&base);

    let nav = c.nav().await.unwrap();
    assert!(nav.logged_in);
    assert_eq!(nav.uname, "tester");

    let (url, key) = c.qr_generate().await.unwrap();
    assert!(url.contains("k=k1"));
    assert_eq!(key, "k1");

    let poll = c.qr_poll("k1").await.unwrap();
    assert_eq!(poll.code, 0);
    assert_eq!(poll.state, 0);
    let merged = merge_cookies(&c.cookie(), &poll.cookies);
    assert!(merged.contains("SESSDATA=abc123"));
    c.set_cookie(merged);

    let detail = c.project_detail(1001).await.unwrap();
    assert_eq!(detail["data"]["name"], "测试演出");
    assert_eq!(c.buyer_list(1001).await.unwrap().len(), 1);
}

#[tokio::test]
async fn buy_retries_then_succeeds() {
    let (base, st) = spawn_mock("ok").await;
    let c = Arc::new(client_for(&base));
    let time = TimeEngine::new();
    let engine = Arc::new(BuyEngine::new());
    engine.reset();

    let out = run_buy(c.clone(), time, task_for(), engine.clone()).await;
    assert!(out.ok, "应最终成功: {:?}", out);
    assert_eq!(out.order_id.as_deref(), Some("987654"));
    assert_eq!(out.attempts, 2);
    assert_eq!(st.creates.load(Ordering::SeqCst), 2);
    let s = engine.snapshot();
    assert_eq!(s.stage, "success");
    assert_eq!(s.order_id.as_deref(), Some("987654"));
}

#[tokio::test]
async fn buy_terminal_error_stops_immediately() {
    let (base, st) = spawn_mock("terminal").await;
    let c = Arc::new(client_for(&base));
    let time = TimeEngine::new();
    let engine = Arc::new(BuyEngine::new());
    engine.reset();

    let out = run_buy(c, time, task_for(), engine.clone()).await;
    assert_eq!(out.errno, 100048);
    assert_eq!(out.attempts, 1);
    assert_eq!(st.creates.load(Ordering::SeqCst), 1);
    assert_eq!(engine.snapshot().stage, "success");
}

#[tokio::test]
async fn buy_respects_start_time() {
    let (base, _st) = spawn_mock("ok").await;
    let c = Arc::new(client_for(&base));
    let time = TimeEngine::new();
    let engine = Arc::new(BuyEngine::new());
    engine.reset();
    let mut task = task_for();
    task.start_at_ms = (btb_core::ntp::system_now_ms() + 300.0) as i64;

    let t0 = std::time::Instant::now();
    let out = run_buy(c, time, task, engine.clone()).await;
    assert!(out.ok);
    assert!(t0.elapsed().as_millis() >= 280, "应等到开抢时刻");
}


#[tokio::test]
async fn multi_account_runs_concurrently() {
    let (base, st) = spawn_mock("ok").await;
    let time = TimeEngine::new();
    let engine = Arc::new(BuyEngine::new());
    engine.reset();
    engine.start_run("u1", "账号A");
    engine.start_run("u2", "账号B");

    let c1 = Arc::new(client_for(&base));
    let c2 = Arc::new(client_for(&base));
    let (r1, r2) = tokio::join!(
        run_buy_for(c1, time.clone(), task_for(), engine.clone(), "u1"),
        run_buy_for(c2, time.clone(), task_for(), engine.clone(), "u2"),
    );
    assert!(r1.ok && r2.ok);
    let runs = engine.runs_snapshot();
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().all(|(_, s)| s.stage == "success"));
    // 全局第一次 create 失败一次，之后都成功：2 个账号共 3 次
    assert_eq!(st.creates.load(Ordering::SeqCst), 3);
    let agg = engine.snapshot();
    assert_eq!(agg.stage, "success");
    assert!(agg.order_id.is_some());
}
