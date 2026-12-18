use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use parking_lot::RwLock;
use serde_json::{json, Value};

/// 内存日志环形缓冲（/api/logs?after=N 增量拉取）
pub struct LogBuffer {
    lines: RwLock<Vec<String>>,
    seq: AtomicU32,
}

impl LogBuffer {
    pub fn new() -> Self {
        Self {
            lines: RwLock::new(Vec::new()),
            seq: AtomicU32::new(0),
        }
    }

    pub fn push(&self, line: impl Into<String>) {
        let mut g = self.lines.write();
        let ts = crate::ntp::system_now_ms() as i64;
        let secs = ts / 1000;
        let ms = ts % 1000;
        // 只保留时分秒，够用
        let day = 86400;
        let t = secs % day;
        let hh = t / 3600;
        let mm = (t % 3600) / 60;
        let ss = t % 60;
        g.push(format!("[{:02}:{:02}:{:02}.{:03}] {}", hh, mm, ss, ms, line.into()));
        if g.len() > 2000 {
            let drop = g.len() - 2000;
            g.drain(0..drop);
        }
        self.seq.fetch_add(1, Ordering::SeqCst);
    }

    /// 返回 (新增行, next_offset)。offset 是行号，不是字节
    pub fn since(&self, after: u32) -> (Vec<String>, u32) {
        let g = self.lines.read();
        let total = self.seq.load(Ordering::SeqCst);
        let start = after.min(total);
        let skip = total.saturating_sub(g.len() as u32);
        let from = start.saturating_sub(skip) as usize;
        let lines = g[from..].to_vec();
        (lines, total)
    }
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self::new()
    }
}

pub struct MonitorState {
    pub running: AtomicBool,
    pub hits: AtomicU32,
    pub last: RwLock<String>,
    pub cancel: Arc<AtomicBool>,
}

impl MonitorState {
    pub fn new() -> Self {
        Self {
            running: AtomicBool::new(false),
            hits: AtomicU32::new(0),
            last: RwLock::new(String::new()),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
    }
}

impl Default for MonitorState {
    fn default() -> Self {
        Self::new()
    }
}

/// 解析 "YYYY-MM-DDTHH:MM:SS" 为北京时间（UTC+8）的毫秒时间戳
pub fn parse_local_time_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 19 {
        return None;
    }
    let parse = |a: usize, b: usize| -> Option<i64> { s.get(a..b)?.parse::<i64>().ok() };
    let y = parse(0, 4)?;
    let mo = parse(5, 7)?;
    let d = parse(8, 10)?;
    let hh = parse(11, 13)?;
    let mm = parse(14, 16)?;
    let ss = s.get(17..19).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, mo, d) * 86_400_000 + (hh * 3600 + mm * 60 + ss - 8 * 3600) * 1000)
}

/// Howard Hinnant 的 civil-from-days 逆算法
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 把项目详情 data 转成 UI 需要的 context
pub fn build_context(data: &Value, project_id: u64, username: &str, resolved_from: &str) -> Value {
    let d = data.get("data").cloned().unwrap_or(Value::Null);
    let screens = d
        .get("screen_list")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut options: Vec<Value> = Vec::new();
    for s in &screens {
        let sid = s.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
        let sname = s.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let link_id = s.get("link_id").cloned().unwrap_or(Value::Null);
        let tickets = s
            .get("ticket_list")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        for t in &tickets {
            let tid = t.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
            let price = t.get("price").and_then(|v| v.as_i64()).unwrap_or(0);
            let desc = t.get("desc").and_then(|v| v.as_str()).unwrap_or("");
            let sale_start = t.get("sale_start").and_then(|v| v.as_str()).unwrap_or("");
            let status = t
                .pointer("/sale_flag/display_name")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let flag_no = t
                .pointer("/sale_flag/number")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let clickable = t.get("clickable").and_then(|v| v.as_bool()).unwrap_or(false);
            let display = format!(
                "{} - {} - ￥{} - {} - 【起售时间：{}】",
                sname,
                desc,
                price as f64 / 100.0,
                status,
                sale_start
            );
            let mut opt = json!({
                "id": tid,
                "screen_id": sid,
                "project_id": project_id,
                "price": price,
                "desc": desc,
                "sale_start": sale_start,
                "sale_status": status,
                "sale_flag_number": flag_no,
                "clickable": clickable,
                "display": display,
                "screen": sname,
                "is_hot_project": false,
            });
            if !link_id.is_null() {
                opt["link_id"] = link_id.clone();
            }
            options.push(opt);
        }
    }
    json!({
        "project_id": project_id,
        "project_name": d.get("name").and_then(|v| v.as_str()).unwrap_or(""),
        "username": username,
        "is_hot_project": false,
        "ticket_options": options,
        "buyers": [],
        "addresses": [],
        "phone": "",
        "resolved_from": resolved_from,
    })
}

/// 对应 Python build_ticket_config_from_selection，生成 /api/start 用的配置 JSON
pub fn build_config(context: &Value, selection: &Value, phone: &str) -> Result<Value, String> {
    let tickets = context
        .get("ticket_options")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let buyers = context
        .get("buyers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let addrs = context
        .get("addresses")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let ti = selection
        .get("ticket_index")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| "请选择一个票档".to_string())? as usize;
    if ti >= tickets.len() {
        return Err("票档下标越界".into());
    }
    let bidx: Vec<usize> = selection
        .get("buyer_indices")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as usize)).collect())
        .unwrap_or_default();
    if bidx.is_empty() {
        return Err("请至少选择一个购票人".into());
    }
    if bidx.iter().any(|i| *i >= buyers.len()) {
        return Err("购票人下标越界".into());
    }
    let ai = selection
        .get("address_index")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| "请选择一个地址".to_string())? as usize;
    if ai >= addrs.len() {
        return Err("地址下标越界".into());
    }
    if phone.len() != 11 || !phone.starts_with('1') {
        return Err("请填写正确的 11 位联系人手机号".into());
    }

    let ticket = &tickets[ti];
    let selected: Vec<Value> = bidx.iter().map(|i| buyers[*i].clone()).collect();
    let addr = &addrs[ai];
    let buyer_name = selection
        .get("buyer")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            selected
                .iter()
                .filter_map(|b| b.get("name").and_then(|n| n.as_str()))
                .collect::<Vec<_>>()
                .join("-")
        });
    let ticket_label = ticket.get("desc").and_then(|v| v.as_str()).unwrap_or("");
    let pname = context.get("project_name").and_then(|v| v.as_str()).unwrap_or("");
    let uname = context.get("username").and_then(|v| v.as_str()).unwrap_or("unknown-user");
    let buyer_names = selected
        .iter()
        .filter_map(|b| b.get("name").and_then(|n| n.as_str()))
        .collect::<Vec<_>>()
        .join("-");
    let count = selected.len() as i64;
    let price = ticket.get("price").and_then(|v| v.as_i64()).unwrap_or(0);
    let addr_text = format!(
        "{}{}{}{}",
        addr.get("prov").and_then(|v| v.as_str()).unwrap_or(""),
        addr.get("city").and_then(|v| v.as_str()).unwrap_or(""),
        addr.get("area").and_then(|v| v.as_str()).unwrap_or(""),
        addr.get("addr").and_then(|v| v.as_str()).unwrap_or(""),
    );

    Ok(json!({
        "username": uname,
        "detail": format!("{}-{}-{}-{}", uname, pname, ticket_label, buyer_names),
        "count": count,
        "screen_id": ticket.get("screen_id").cloned().unwrap_or(json!(0)),
        "project_id": ticket.get("project_id").and_then(|v| v.as_u64()).unwrap_or(context.get("project_id").and_then(|v| v.as_u64()).unwrap_or(0)),
        "is_hot_project": ticket.get("is_hot_project").and_then(|v| v.as_bool()).unwrap_or(false),
        "sku_id": ticket.get("id").cloned().unwrap_or(json!(0)),
        "sale_start": ticket.get("sale_start").cloned().unwrap_or(json!("")),
        "order_type": 1,
        "pay_money": price * count,
        "buyer_info": selected,
        "buyer": buyer_name,
        "tel": phone,
        "deliver_info": {
            "name": addr.get("name").cloned().unwrap_or(json!("")),
            "tel": addr.get("phone").cloned().unwrap_or(json!("")),
            "addr_id": addr.get("id").cloned().unwrap_or(json!(0)),
            "addr": addr_text,
        },
        "phone": phone,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_time_utc8() {
        let ms = parse_local_time_ms("2026-12-20T12:00:00").unwrap();
        // 2026-12-20 12:00 +08 = 2026-12-20 04:00 UTC
        assert_eq!(ms, 1_797_739_200_000);
    }

    #[test]
    fn config_from_selection() {
        let ctx = json!({
            "project_id": 1001, "project_name": "测试演出", "username": "tester",
            "ticket_options": [{"id": 7, "screen_id": 5, "project_id": 1001, "price": 6800, "desc": "预售票", "sale_start": "2026-12-20 12:00:00", "display": "x"}],
            "buyers": [{"id": 11, "name": "张三", "tel": "13800000000"}],
            "addresses": [{"id": 3, "name": "张三", "phone": "13800000000", "prov": "江苏", "city": "苏州", "area": "姑苏", "addr": "某路 1 号"}]
        });
        let sel = json!({"ticket_index": 0, "buyer_indices": [0], "address_index": 0, "buyer": "张三", "phone": "13800000000"});
        let cfg = build_config(&ctx, &sel, "13800000000").unwrap();
        assert_eq!(cfg["sku_id"], 7);
        assert_eq!(cfg["screen_id"], 5);
        assert_eq!(cfg["pay_money"], 6800);
        assert_eq!(cfg["count"], 1);
        assert_eq!(cfg["deliver_info"]["addr"], "江苏苏州姑苏某路 1 号");
        assert_eq!(cfg["buyer_info"][0]["name"], "张三");
    }
}
