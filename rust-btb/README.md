# rust-btb · 纯 Rust 购票内核

Android APK（`android-rust/`）里通过 JNI 启动的就是这个 crate：本地起一个 Axum 服务 + 内嵌 WebView UI，
所有网络请求（授时、登录、下单）都在 Rust 里完成。

## 已有能力

| 模块 | 文件 | 状态 |
| --- | --- | --- |
| 国内多源 SNTP 单调时钟 | `src/ntp.rs` | ✅ |
| 通知通道（Bark / Server酱 / PushPlus） | `src/notify.rs` | ✅ |
| 本地配置存储（账号 cookie、通知配置） | `src/storage.rs` | ✅ |
| 扫码登录（生成二维码 SVG / 轮询 / 写回 cookie） | `src/bili.rs` + `/api/login/*` | ✅ |
| 项目详情、场次、实名购票人、收货地址 | `src/bili.rs` | ✅ |
| 订单准备 `order/prepare` | `src/bili.rs` | ✅ |
| 创建订单 `order/createV2`（重试 / 终态 / 429 退避） | `src/buy.rs` | ✅ |
| 开抢时间对齐（NTP 校准后的毫秒时刻等待） | `src/buy.rs` | ✅ |
| 独立版 UI（账号/项目/配置/回流监控/运行/日志，原样移植自 android-standalone） | `src/ui.html` + `src/server.rs` | ✅ |
| ctoken（浏览器指纹 → prepare/create ctoken，与 Python 版逐字节一致） | `src/ctoken.rs` | ✅ |
| 多账号并发（每个账号独立 cookie 同时开抢） | `src/buy.rs` + `/api/start` | ✅ |
| 代理池 | — | ❌ 未移植 |
| 支付链接（订单成功后给出 orderDetail 链接） | `src/buy.rs` | ✅ |

## 接口

```
GET  /api/login/status            登录态（nav）
POST /api/login/qr                { ok, url, qrcode_key, svg }
GET  /api/login/qr/poll?key=      { state, message, logged_in, uname }
POST /api/project/detail          { project_id } -> 项目详情
GET  /api/buyers?project_id=      实名购票人列表
POST /api/buy/start               BuyTask -> 启动抢票
POST /api/buy/stop                停止
GET  /api/buy/status              { stage, message, attempts, errno, order_id }
```

`BuyTask`：

```json
{
  "project_id": 1007608,
  "screen_id": 5,
  "sku_id": 7,
  "count": 1,
  "order_type": 1,
  "pay_money": 68000,
  "buyer_info": [{ "id": 11, "name": "张三" }],
  "deliver_info": {},
  "start_at_ms": 0,
  "retry_limit": 200,
  "interval_ms": 120
}
```

## 构建 / 测试

```bash
cargo check
cargo test          # 2 个 NTP 单测 + 4 个购票流程集成测试（mock B 站服务端）
cargo run           # 本地起服务：BTB_BIND=127.0.0.1:7860 BTB_DATA_DIR=./
```

测试覆盖：扫码登录换 cookie → 项目详情 → prepare → createV2 首次 100034 重试、第二次成功；
命中 100048 立刻停；开抢时刻等待不早发。

## 与 Python 版的差距

Python 版（`task/buy.py`、`task/page_gate.py`）有一套 ctoken/风控盾：先访问购票页拿页面参数，
再按时间窗口生成 `ctoken` 随 prepare / createV2 提交。Rust 版目前只带 `newRisk/requestSource/ptoken`，
热门票如果被风控拦（100044 / -352），需要把这套 PageGate 也移植过来。

## UI 说明

`src/ui.html` 就是独立版（android-standalone）的界面，整段从 `server.py` 的 `INDEX_HTML` 抽出，
后端补齐了它调用的全部接口：`/api/status`、`/api/logs`、`/api/login/{qr,poll}`、`/api/project`、
`/api/search`、`/api/build`、`/api/start`、`/api/stop`、`/api/monitor/{start,stop}`、
`/api/presets{,/save,/load,/delete}`、`/api/fingerprint`。
