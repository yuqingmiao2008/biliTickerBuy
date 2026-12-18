use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bili::{errno_of, msg_of, BiliClient};
use crate::ctoken::{generate_browser_window_state, CTokenRuntime, WindowState};
use crate::site::LogBuffer;
use crate::ntp::TimeEngine;

fn default_count() -> u32 {
    1
}
fn default_retry() -> u32 {
    200
}
fn default_interval() -> u64 {
    120
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BuyTask {
    pub project_id: u64,
    pub screen_id: u64,
    pub sku_id: u64,
    #[serde(default = "default_count")]
    pub count: u32,
    #[serde(default)]
    pub order_type: u32,
    #[serde(default)]
    pub pay_money: i64,
    #[serde(default)]
    pub buyer_info: Value,
    #[serde(default)]
    pub deliver_info: Value,
    /// 开抢的 Unix 毫秒时间；0 表示立即开始
    #[serde(default)]
    pub start_at_ms: i64,
    #[serde(default = "default_retry")]
    pub retry_limit: u32,
    #[serde(default = "default_interval")]
    pub interval_ms: u64,
    /// WebView 真实窗口指纹与触摸/可见性计数（ctoken 用）
    #[serde(default)]
    pub browser_state: Option<WindowState>,
    #[serde(default)]
    pub touchend: i64,
    #[serde(default)]
    pub visibilitychange: i64,
    #[serde(default = "default_dpr")]
    pub device_pixel_ratio: f64,
    #[serde(default)]
    pub history_length: i64,
    #[serde(default)]
    pub user_agent_length: Option<i64>,
    /// 配置里的其余字段（buyer / tel / phone / is_hot_project / cookies …）原样透传给 createV2
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

fn default_dpr() -> f64 {
    1.0
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct BuyStatus {
    pub running: bool,
    /// idle | waiting | prepare | create | success | failed | stopped
    pub stage: String,
    pub message: String,
    pub attempts: u32,
    pub errno: Option<i64>,
    pub order_id: Option<String>,
    pub ptoken: Option<String>,
    #[serde(default)]
    pub payment_url: Option<String>,
    pub updated_ms: i64,
}

pub struct BuyEngine {
    status: RwLock<BuyStatus>,
    runs: RwLock<HashMap<String, BuyStatus>>,
    cancel: Arc<AtomicBool>,
    logs: Arc<LogBuffer>,
}

impl BuyEngine {
    pub fn new() -> Self {
        Self {
            status: RwLock::new(BuyStatus {
                stage: "idle".into(),
                ..Default::default()
            }),
            runs: RwLock::new(HashMap::new()),
            cancel: Arc::new(AtomicBool::new(false)),
            logs: Arc::new(LogBuffer::new()),
        }
    }

    pub fn snapshot(&self) -> BuyStatus {
        self.status.read().clone()
    }

    pub fn logs(&self) -> Arc<LogBuffer> {
        self.logs.clone()
    }

    pub fn reset(&self) {
        self.cancel.store(false, Ordering::SeqCst);
        self.runs.write().clear();
        *self.status.write() = BuyStatus {
            running: true,
            stage: "waiting".into(),
            message: "准备启动".into(),
            ..Default::default()
        };
    }

    /// 多账号：为某个账号登记一条独立状态
    pub fn start_run(&self, key: &str, label: &str) {
        let mut runs = self.runs.write();
        runs.insert(
            key.to_string(),
            BuyStatus {
                running: true,
                stage: "waiting".into(),
                message: format!("{label} 准备启动"),
                ..Default::default()
            },
        );
    }

    pub fn runs_snapshot(&self) -> Vec<(String, BuyStatus)> {
        let mut v: Vec<(String, BuyStatus)> = self.runs.read().iter().map(|(k, s)| (k.clone(), s.clone())).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    /// 更新某个账号的运行状态，并把多账号状态聚合成一份给 UI
    pub fn set_run(&self, key: &str, stage: &str, message: String, errno: Option<i64>, attempts: u32, order_id: Option<String>, ptoken: Option<String>) {
        let mut changed = true;
        {
            let mut runs = self.runs.write();
            let e = runs.entry(key.to_string()).or_default();
            changed = e.stage != stage || e.message != message;
            e.stage = stage.to_string();
            e.message = message.clone();
            e.errno = errno;
            e.attempts = attempts;
            if order_id.is_some() {
                if e.payment_url.is_none() {
                    if let Some(oid) = order_id.as_ref() {
                        e.payment_url = Some(format!(
                            "https://show.bilibili.com/platform/orderDetail.html?order_id={oid}"
                        ));
                    }
                }
                e.order_id = order_id;
            }
            if ptoken.is_some() {
                e.ptoken = ptoken;
            }
            e.running = !matches!(stage, "success" | "failed" | "stopped");
            e.updated_ms = crate::ntp::system_now_ms() as i64;
        }
        if changed {
            let line = if message.is_empty() {
                format!("[{key}] [{stage}] #{attempts}")
            } else {
                format!("[{key}] [{stage}] #{attempts} {message}")
            };
            self.logs.push(line);
        }
        self.recompute();
    }

    fn recompute(&self) {
        let runs = self.runs.read();
        if runs.is_empty() {
            return;
        }
        let mut agg = BuyStatus {
            running: false,
            stage: "idle".into(),
            ..Default::default()
        };
        let mut any_running = false;
        let mut any_success = false;
        let mut any_failed = false;
        let mut parts: Vec<String> = Vec::new();
        let mut first_running_stage = String::new();
        for (k, s) in runs.iter() {
            if s.running {
                any_running = true;
                if first_running_stage.is_empty() {
                    first_running_stage = s.stage.clone();
                }
            }
            if s.stage == "success" {
                any_success = true;
            }
            if s.stage == "failed" {
                any_failed = true;
            }
            agg.attempts = agg.attempts.max(s.attempts);
            if agg.order_id.is_none() {
                agg.order_id = s.order_id.clone();
            }
            if agg.payment_url.is_none() {
                agg.payment_url = s.payment_url.clone();
            }
            if agg.errno.is_none() {
                agg.errno = s.errno;
            }
            let brief = if s.message.is_empty() { s.stage.clone() } else { s.message.clone() };
            parts.push(format!("{}: {}", k, brief));
        }
        agg.running = any_running;
        agg.stage = if any_success {
            "success".into()
        } else if any_running {
            first_running_stage
        } else if any_failed {
            "failed".into()
        } else {
            "stopped".into()
        };
        agg.message = parts.join(" ｜ ");
        agg.updated_ms = crate::ntp::system_now_ms() as i64;
        *self.status.write() = agg;
    }

    pub fn stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        let mut s = self.status.write();
        if s.running {
            s.running = false;
            s.stage = "stopped".into();
            s.message = "已手动停止".into();
        }
    }

    pub fn set(&self, stage: &str, message: String, errno: Option<i64>, attempts: u32, order_id: Option<String>, ptoken: Option<String>) {
        self.set_run("default", stage, message, errno, attempts, order_id, ptoken);
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

impl Default for BuyEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug)]
pub struct BuyOutcome {
    pub ok: bool,
    pub errno: i64,
    pub message: String,
    pub order_id: Option<String>,
    pub attempts: u32,
}

/// 终态错误：命中即不再重试
fn terminal_rule(errno: i64) -> Option<(&'static str, &'static str)> {
    match errno {
        100003 => Some(("success", "该项目每人限购1张，已存在购买订单")),
        100048 => Some(("success", "有尚未完成订单，可去订单列表继续支付")),
        100079 => Some(("success", "有重复订单")),
        100039 => Some(("success", "活动已结束（收摊）")),
        -101 => Some(("failed", "未登录或登录状态失效，请重新扫码登录")),
        -111 => Some(("failed", "csrf 校验失败（bili_jct 失效），请重新登录")),
        -352 => Some(("failed", "触发 B 站风控校验，请更换网络或稍后再试")),
        100044 => Some(("failed", "需要完成人机验证，请先在官方 App/网页完成验证")),
        100041 => Some(("failed", "未开售就请求，账号可能被临时封禁")),
        _ => None,
    }
}

pub fn extract_order_id(v: &Value) -> Option<String> {
    let oid = v.pointer("/data/orderId")?;
    match oid {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => {
            let n = n.as_i64().unwrap_or(0);
            if n > 0 {
                Some(n.to_string())
            } else {
                None
            }
        }
        _ => None,
    }
}

fn buyer_info_array(v: &Value) -> Value {
    match v {
        Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!([])),
        _ => v.clone(),
    }
}

pub async fn run_buy(
    client: Arc<BiliClient>,
    time: TimeEngine,
    task: BuyTask,
    engine: Arc<BuyEngine>,
) -> BuyOutcome {
    run_buy_for(client, time, task, engine, "default").await
}

pub async fn run_buy_for(
    client: Arc<BiliClient>,
    time: TimeEngine,
    task: BuyTask,
    engine: Arc<BuyEngine>,
    run_id: &str,
) -> BuyOutcome {
    let rid = run_id.to_string();
    let run_id = rid.as_str();
    let buyer_arr = buyer_info_array(&task.buyer_info);
    let buyer_str = serde_json::to_string(&buyer_arr).unwrap_or_else(|_| "[]".into());
    let deliver_str = match &task.deliver_info {
        Value::String(s) => s.clone(),
        v => serde_json::to_string(v).unwrap_or_else(|_| "{}".into()),
    };

    // ctoken 运行态所需的浏览器窗口指纹
    let ws = task.browser_state.clone().unwrap_or_else(generate_browser_window_state);
    let dpr = if task.device_pixel_ratio > 0.0 { task.device_pixel_ratio } else { 1.0 };
    let href_len = format!(
        "https://mall.bilibili.com/neul-next/ticket-renovation/detail.html?id={}",
        task.project_id
    )
    .len() as i64;
    let ua_len = task.user_agent_length.unwrap_or_else(|| crate::bili::UA.len() as i64);

    // 等待开抢时刻
    if task.start_at_ms > 0 {
        loop {
            if engine.cancelled() {
                engine.set_run(run_id, "stopped", "已手动停止".into(), None, 0, None, None);
                return BuyOutcome { ok: false, errno: -1, message: "stopped".into(), order_id: None, attempts: 0 };
            }
            let now = time.now_ms();
            let remain = task.start_at_ms as f64 - now;
            if remain <= 0.0 {
                break;
            }
            let stage = format!("等待开抢（{:.0} 秒）", (remain / 1000.0).ceil());
            engine.set_run(run_id, "waiting", stage, None, 0, None, None);
            let sleep = remain.min(200.0).max(1.0);
            tokio::time::sleep(Duration::from_millis(sleep as u64)).await;
        }
    }

    let retry_limit = task.retry_limit.max(1);
    let mut backoff_ms: u64 = 0;
    let mut last_errno: i64 = -1;
    let mut last_msg = String::from("尚未尝试");

    for attempt in 1..=retry_limit {
        if engine.cancelled() {
            engine.set_run(run_id, "stopped", "已手动停止".into(), Some(last_errno), attempt - 1, None, None);
            return BuyOutcome { ok: false, errno: last_errno, message: "stopped".into(), order_id: None, attempts: attempt - 1 };
        }

        // 1) prepare（带本次尝试的 ctoken）
        engine.set_run(run_id, "prepare", "订单准备".into(), None, attempt, None, None);
        let tct = time.now_ms() as i64;
        let ticket_state = CTokenRuntime::init(
            &ws, task.history_length.max(2), ua_len, href_len, dpr, tct,
            task.touchend, task.visibilitychange, tct,
        );
        let prep_token = ticket_state.prepare_ctoken(tct);
        let prepare_payload = json!({
            "count": task.count,
            "screen_id": task.screen_id,
            "order_type": if task.order_type == 0 { 1 } else { task.order_type },
            "project_id": task.project_id,
            "sku_id": task.sku_id,
            "buyer_info": buyer_arr,
            "ignoreRequestLimit": true,
            "ticket_agent": "",
            "token": prep_token,
            "newRisk": true,
            "requestSource": "neul-next",
        });

        let prep = match client.prepare(task.project_id, &prepare_payload).await {
            Ok(v) => v,
            Err(e) => {
                last_msg = e;
                last_errno = -1;
                engine.set_run(run_id, "prepare", last_msg.clone(), Some(last_errno), attempt, None, None);
                tokio::time::sleep(Duration::from_millis(task.interval_ms)).await;
                continue;
            }
        };

        let prep_errno = errno_of(&prep);
        if prep_errno != 0 {
            last_errno = prep_errno;
            last_msg = format!("订单准备失败 [{}] {}", prep_errno, msg_of(&prep));
            engine.set_run(run_id, "prepare", last_msg.clone(), Some(prep_errno), attempt, None, None);
            if let Some((stage, m)) = terminal_rule(prep_errno) {
                engine.set_run(run_id, stage, m.into(), Some(prep_errno), attempt, None, None);
                return BuyOutcome { ok: stage == "success", errno: prep_errno, message: m.into(), order_id: None, attempts: attempt };
            }
            tokio::time::sleep(Duration::from_millis(task.interval_ms)).await;
            continue;
        }

        let order_token = prep
            .pointer("/data/token")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string();
        let ptoken = prep
            .pointer("/data/ptoken")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .replace('=', "");
        if order_token.is_empty() {
            last_msg = "订单准备未返回有效 token".into();
            last_errno = -2;
            engine.set_run(run_id, "prepare", last_msg.clone(), Some(last_errno), attempt, None, Some(ptoken));
            tokio::time::sleep(Duration::from_millis(task.interval_ms)).await;
            continue;
        }

        // 2) createV2
        engine.set_run(run_id, "create", "创建订单".into(), None, attempt, None, Some(ptoken.clone()));
        let now_ms = time.now_ms_i64();
        let mut create_payload = json!({
            "project_id": task.project_id,
            "screen_id": task.screen_id,
            "sku_id": task.sku_id,
            "count": task.count,
            "order_type": if task.order_type == 0 { 1 } else { task.order_type },
            "pay_money": task.pay_money,
            "buyer_info": buyer_str,
            "deliver_info": deliver_str,
            "again": 1,
            "token": order_token,
            "timestamp": now_ms,
            "newRisk": true,
            "requestSource": "neul-next",
            "ptoken": ptoken,
            "ctoken": ticket_state.create_ctoken(time.now_ms() as i64),
            "orderCreateUrl": "https://show.bilibili.com/api/ticket/order/createV2",
        });
        // 联系人姓名 / 手机号等原始配置字段：createV2 需要它们（209001 就是缺 buyer/tel）
        if let Some(obj) = create_payload.as_object_mut() {
            for (k, v) in task.extra.iter() {
                if k == "detail" || k == "sale_start" || k == "username" || k == "start_at_ms" || k == "browser_state" {
                    continue;
                }
                obj.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }

        let created = match client.create_order(task.project_id, &ptoken, &create_payload).await {
            Ok(v) => v,
            Err(e) => {
                last_msg = e;
                last_errno = -1;
                engine.set_run(run_id, "create", last_msg.clone(), Some(last_errno), attempt, None, None);
                tokio::time::sleep(Duration::from_millis(task.interval_ms)).await;
                continue;
            }
        };

        let errno = errno_of(&created);
        let msg = msg_of(&created);
        last_errno = errno;
        last_msg = format!("[{}] {}", errno, if msg.is_empty() { "无消息".to_string() } else { msg.clone() });
        let order_id = extract_order_id(&created);

        if errno == 0 && !msg.contains("defaultBBR") {
            engine.set_run(run_id, "success", "创建订单成功".into(), Some(0), attempt, order_id.clone(), Some(ptoken));
            return BuyOutcome {
                ok: true,
                errno: 0,
                message: "创建订单成功".into(),
                order_id,
                attempts: attempt,
            };
        }

        if let Some((stage, m)) = terminal_rule(errno) {
            engine.set_run(run_id, stage, m.into(), Some(errno), attempt, order_id.clone(), Some(ptoken));
            return BuyOutcome {
                ok: stage == "success",
                errno,
                message: m.into(),
                order_id,
                attempts: attempt,
            };
        }

        // 429 / 412 → 指数退避
        if errno == 429 || errno == 412 {
            backoff_ms = if backoff_ms == 0 { 800 } else { (backoff_ms * 2).min(4000) };
            engine.set_run(run_id, "create", format!("触发限流，等待 {} ms", backoff_ms), Some(errno), attempt, None, Some(ptoken));
            tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
            continue;
        }
        backoff_ms = 0;

        engine.set_run(run_id, "create", format!("重试中：{}", last_msg), Some(errno), attempt, None, Some(ptoken));
        tokio::time::sleep(Duration::from_millis(task.interval_ms)).await;
    }

    engine.set_run(run_id, "failed", format!("重试 {} 次仍未成功：{}", retry_limit, last_msg), Some(last_errno), retry_limit, None, None);
    BuyOutcome {
        ok: false,
        errno: last_errno,
        message: last_msg,
        order_id: None,
        attempts: retry_limit,
    }
}
