//! ctoken 生成（移植自 cptoken/__init__.py）
//! 把浏览器窗口指纹 / 触摸次数 / 可见性变化编码成 B 站购票页需要的 ctoken。
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

static RNG_STATE: AtomicU64 = AtomicU64::new(0x9E3779B97F4A7C15);

fn next_u64() -> u64 {
    // xorshift64*，用时间做初值，每次调用推进
    let cur = RNG_STATE.load(Ordering::Relaxed);
    let seed = if cur == 0x9E3779B97F4A7C15 {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x1234_5678);
        n ^ 0xA5A5_A5A5_A5A5_A5A5
    } else {
        cur
    };
    let mut x = seed;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    let out = x.wrapping_mul(0x2545F4914F6CDD1D);
    RNG_STATE.store(out | 1, Ordering::Relaxed);
    out
}

fn rand_range(lo: i64, hi: i64) -> i64 {
    if hi <= lo {
        return lo;
    }
    let span = (hi - lo + 1) as u64;
    lo + (next_u64() % span) as i64
}

fn rand01() -> f64 {
    (next_u64() >> 11) as f64 / (1u64 << 53) as f64
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    #[serde(default)]
    pub scroll_x: i64,
    #[serde(default)]
    pub scroll_y: i64,
    #[serde(default)]
    pub inner_width: i64,
    #[serde(default)]
    pub inner_height: i64,
    #[serde(default)]
    pub outer_width: i64,
    #[serde(default)]
    pub outer_height: i64,
    #[serde(default)]
    pub screen_x: i64,
    #[serde(default)]
    pub screen_y: i64,
    #[serde(default)]
    pub screen_width: i64,
    #[serde(default)]
    pub screen_height: i64,
    #[serde(default)]
    pub screen_avail_width: i64,
    #[serde(default)]
    pub screen_avail_height: i64,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            scroll_x: 0,
            scroll_y: 0,
            inner_width: 1280,
            inner_height: 720,
            outer_width: 1280,
            outer_height: 800,
            screen_x: 0,
            screen_y: 0,
            screen_width: 1920,
            screen_height: 1080,
            screen_avail_width: 1920,
            screen_avail_height: 1040,
        }
    }
}

/// 随机造一份合理的桌面浏览器窗口指纹（对应 Python generate_browser_window_state）
pub fn generate_browser_window_state() -> WindowState {
    let screens = [(1920, 1080), (2560, 1440), (1366, 768), (1440, 900), (1536, 864), (1600, 900), (1280, 720)];
    let (sw, sh) = screens[rand_range(0, (screens.len() - 1) as i64) as usize];
    let taskbar = [40, 48, 56, 64][rand_range(0, 3) as usize];
    let avail_w = sw;
    let avail_h = sh - taskbar;
    let maximized = rand01() < 0.65;
    let chrome_w = [0, 8, 12, 16][rand_range(0, 3) as usize];
    let chrome_h = [80, 88, 96, 104, 112, 120][rand_range(0, 5) as usize];
    let (outer_w, outer_h, sx, sy) = if maximized {
        (avail_w, avail_h, 0, 0)
    } else {
        let ow = rand_range((avail_w as f64 * 0.6) as i64, (avail_w as f64 * 0.9) as i64);
        let oh = rand_range((avail_h as f64 * 0.6) as i64, (avail_h as f64 * 0.9) as i64);
        let mx = (avail_w - ow).max(0);
        let my = (avail_h - oh).max(0);
        (ow, oh, rand_range(0, mx), rand_range(0, my))
    };
    WindowState {
        scroll_x: 0,
        scroll_y: 0,
        inner_width: (outer_w - chrome_w).max(320),
        inner_height: (outer_h - chrome_h).max(240),
        outer_width: outer_w,
        outer_height: outer_h,
        screen_x: sx,
        screen_y: sy,
        screen_width: sw,
        screen_height: sh,
        screen_avail_width: avail_w,
        screen_avail_height: avail_h,
    }
}

/// ctoken 的字段集，默认值与 Python 的 -1 哨兵一致
#[derive(Clone, Debug)]
pub struct CTokenFields {
    pub m1: i64,
    pub touchend: i64,
    pub m2: i64,
    pub visibilitychange: i64,
    pub m3: i64,
    pub m4: i64,
    pub open_window: i64,
    pub m5: i64,
    pub timer: i64,
    pub timediff: f64,
    pub m6: i64,
    pub m7: i64,
    pub m8: i64,
    pub m9: i64,
    pub beforeunload: i64,
    pub ticket_collection_t: i64,
}

impl Default for CTokenFields {
    fn default() -> Self {
        Self {
            m1: -1,
            touchend: -1,
            m2: -1,
            visibilitychange: -1,
            m3: -1,
            m4: -1,
            open_window: -1,
            m5: -1,
            timer: -1,
            timediff: 0.0,
            m6: -1,
            m7: -1,
            m8: -1,
            m9: -1,
            beforeunload: -1,
            ticket_collection_t: 0,
        }
    }
}

fn b1(x: i64) -> u8 {
    if !(-128..=255).contains(&x) {
        0xff
    } else {
        x as u8
    }
}

fn push_pair(out: &mut Vec<u8>, v: u8) {
    out.push(v);
    out.push(0);
}

/// 与 Python generate_ctoken 完全一致的编码
pub fn generate_ctoken(f: &CTokenFields) -> String {
    let mut touchend = f.touchend;
    if touchend == -1 {
        touchend = rand_range(30, 50);
    }
    let mut vis = f.visibilitychange;
    if vis == -1 {
        vis = rand_range(10, 50);
    }
    let mut beforeunload = f.beforeunload;
    if beforeunload == -1 {
        beforeunload = if f.open_window != -1 { f.open_window } else { rand_range(10, 50) };
    }
    let mut timer = f.timer;
    if timer == -1 {
        timer = rand_range(1, 10);
    }

    let mut tb: Vec<u8> = Vec::with_capacity(32);
    push_pair(&mut tb, b1(f.m1));
    push_pair(&mut tb, b1(touchend));
    push_pair(&mut tb, b1(f.m2));
    push_pair(&mut tb, b1(vis));
    push_pair(&mut tb, b1(f.m3));
    push_pair(&mut tb, b1(f.m4));
    push_pair(&mut tb, b1(beforeunload));
    push_pair(&mut tb, b1(f.m5));

    let tt = (timer & 0xffff) as u16;
    push_pair(&mut tb, (tt >> 8) as u8);
    push_pair(&mut tb, (tt & 0xff) as u8);
    let tc = (f.timediff.trunc() as i64).clamp(-32768, 65535) as u16;
    push_pair(&mut tb, (tc >> 8) as u8);
    push_pair(&mut tb, (tc & 0xff) as u8);

    push_pair(&mut tb, b1(f.m6));
    push_pair(&mut tb, b1(f.m7));
    push_pair(&mut tb, b1(f.m8));
    push_pair(&mut tb, b1(f.m9));

    base64_encode(&tb)
}

fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

pub fn base64_decode(s: &str) -> Vec<u8> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut map = [255u8; 256];
    for (i, c) in T.iter().enumerate() {
        map[*c as usize] = i as u8;
    }
    let mut out = Vec::new();
    let mut acc = 0u32;
    let mut bits = 0u32;
    for c in s.bytes() {
        if c == b'=' {
            break;
        }
        let v = map[c as usize];
        if v == 255 {
            continue;
        }
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    out
}

/// 对应 Python CTokenRuntimeState
#[derive(Clone, Debug)]
pub struct CTokenRuntime {
    pub fields: CTokenFields,
    pub base_timer: i64,
}

impl CTokenRuntime {
    /// 与 Python init_ctoken_state 对齐；now_ms 用于 derive_d 的 now % 256
    pub fn init(
        ws: &WindowState,
        history_length: i64,
        user_agent_length: i64,
        href_length: i64,
        device_pixel_ratio: f64,
        ticket_collection_t: i64,
        touchend: i64,
        visibilitychange: i64,
        now_ms: i64,
    ) -> Self {
        let now_mod = (now_ms.rem_euclid(256)) as i64;
        let dpr = if device_pixel_ratio <= 0.0 { 1.0 } else { device_pixel_ratio };
        let values: [i64; 16] = [
            ws.scroll_x,
            ws.scroll_y,
            ws.inner_width,
            ws.inner_height,
            ws.outer_width,
            ws.outer_height,
            ws.screen_x,
            ws.screen_y,
            ws.screen_width,
            ws.screen_height,
            ws.screen_avail_width,
            history_length,
            user_agent_length,
            href_length,
            (10.0 * dpr).round() as i64,
            now_mod,
        ];
        let derive = |index: usize| -> i64 { (values[index % 16] + values[(3 * index) % 16] + 17 * index as i64) & 255 };
        let fields = CTokenFields {
            m1: derive(1),
            touchend: touchend.clamp(0, 255),
            m2: derive(2),
            visibilitychange: visibilitychange.clamp(0, 255),
            m3: derive(3),
            m4: derive(4),
            open_window: rand_range(1, 3),
            m5: derive(5),
            timer: 0,
            timediff: 0.0,
            m6: derive(6),
            m7: derive(7),
            m8: derive(8),
            m9: derive(9),
            beforeunload: rand_range(1, 3),
            ticket_collection_t,
        };
        Self {
            fields,
            base_timer: rand_range(10, 100),
        }
    }

    pub fn snapshot(&self, now_ms: i64) -> CTokenFields {
        let elapsed = ((now_ms - self.fields.ticket_collection_t).max(0) as f64) / 1000.0;
        let mut f = self.fields.clone();
        f.timer = self.base_timer + elapsed as i64;
        f.timediff = elapsed;
        f
    }

    pub fn prepare_ctoken(&self, now_ms: i64) -> String {
        generate_ctoken(&self.snapshot(now_ms))
    }

    /// createV2 用的 ctoken：在 prepare 状态上做一次微小的随机游走，并去掉 openWindow/beforeunload
    pub fn create_ctoken(&self, now_ms: i64) -> String {
        let elapsed = ((now_ms - self.fields.ticket_collection_t).max(0) as f64) / 1000.0;
        let mut f = self.fields.clone();
        f.touchend += [0, 0, 1, 2][rand_range(0, 3) as usize];
        f.visibilitychange += weighted01();
        f.open_window = -1;
        f.beforeunload = -1;
        f.timer = self.base_timer + elapsed as i64;
        f.timediff = elapsed;
        generate_ctoken(&f)
    }
}

fn weighted01() -> i64 {
    // Python: random.choices([0,0,1], weights=[60,20,20])[0]
    let r = rand01();
    if r < 0.6 {
        0
    } else if r < 0.8 {
        0
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_python_reference() {
        let f = CTokenFields {
            m1: 1,
            touchend: 30,
            m2: 2,
            visibilitychange: 10,
            m3: 3,
            m4: 4,
            open_window: 1,
            m5: 5,
            timer: 11,
            timediff: 1.0,
            m6: 6,
            m7: 7,
            m8: 8,
            m9: 9,
            beforeunload: 2,
            ticket_collection_t: 0,
        };
        assert_eq!(generate_ctoken(&f), "AQAeAAIACgADAAQAAgAFAAAACwAAAAEABgAHAAgACQA=");
    }

    #[test]
    fn snapshot_matches_python_reference() {
        let f = CTokenFields {
            m1: 10,
            touchend: 40,
            m2: 20,
            visibilitychange: 30,
            m3: 40,
            m4: 50,
            open_window: 2,
            m5: 60,
            timer: 70,
            timediff: 2.0,
            m6: 80,
            m7: 90,
            m8: 100,
            m9: 110,
            beforeunload: 3,
            ticket_collection_t: 123,
        };
        assert_eq!(generate_ctoken(&f), "CgAoABQAHgAoADIAAwA8AAAARgAAAAIAUABaAGQAbgA=");
    }

    #[test]
    fn runtime_init_and_create_ctoken_shape() {
        let ws = WindowState::default();
        let rt = CTokenRuntime::init(&ws, 3, 120, 76, 2.0, 1_000_000, 5, 7, 1_000_000);
        let prep = rt.prepare_ctoken(1_001_500);
        let prep_bytes = base64_decode(&prep);
        assert_eq!(prep_bytes.len(), 32);
        // 字段顺序检查：m1, 0, touchend, 0 ...
        assert_eq!(prep_bytes[0], rt.fields.m1 as u8);
        assert_eq!(prep_bytes[2], 5);
        assert_eq!(prep_bytes[4], rt.fields.m2 as u8);
        assert_eq!(prep_bytes[6], 7);
        // timer = base_timer + 1
        let timer_hi = prep_bytes[16] as i64 * 256 + prep_bytes[18] as i64;
        assert_eq!(timer_hi, rt.base_timer + 1);

        let create = rt.create_ctoken(1_002_000);
        let cb = base64_decode(&create);
        assert_eq!(cb.len(), 32);
        // beforeunload 字段（第 7 个）在 create 里是随机 10..50
        let bu = cb[12] as i64;
        assert!((10..=50).contains(&bu), "beforeunload={bu}");
    }
}
