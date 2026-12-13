use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use tokio::net::UdpSocket;
use tokio::task::JoinSet;
use tokio::time::timeout;

/// Pure Mainland China high-speed NTP servers only (no foreign servers).
pub const MAINLAND_NTP_SERVERS: &[&str] = &[
    "ntp.aliyun.com:123",
    "ntp.tencent.com:123",
    "ntp.ntsc.ac.cn:123",
    "cn.ntp.org.cn:123",
];

/// Difference in seconds between NTP epoch (1900-01-01) and Unix epoch (1970-01-01).
const NTP_UNIX_OFFSET_SECS: u64 = 2_208_988_800;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NtpSample {
    pub server: String,
    /// local_wall_ms - server_wall_ms (in milliseconds)
    pub offset_ms: f64,
    pub rtt_ms: f64,
}

#[derive(Debug, Clone)]
struct ClockAnchor {
    /// Monotonic instant when the anchor was captured.
    mono: Instant,
    /// Calibrated reference Unix time in milliseconds at `mono`.
    ref_unix_ms: f64,
    /// Human-readable source label.
    source: String,
    /// local - reference offset in ms.
    offset_ms: f64,
    /// Best RTT in ms.
    rtt_ms: f64,
}

#[derive(Clone)]
pub struct TimeEngine {
    anchor: Arc<RwLock<ClockAnchor>>,
}

impl Default for TimeEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeEngine {
    pub fn new() -> Self {
        let now_ms = system_now_ms();
        Self {
            anchor: Arc::new(RwLock::new(ClockAnchor {
                mono: Instant::now(),
                ref_unix_ms: now_ms,
                source: "local".to_string(),
                offset_ms: 0.0,
                rtt_ms: 0.0,
            })),
        }
    }

    /// Monotonically anchored calibrated reference time in milliseconds.
    /// Immune to OS wall-clock jumps during countdown!
    #[inline]
    pub fn now_ms(&self) -> f64 {
        let guard = self.anchor.read();
        guard.ref_unix_ms + guard.mono.elapsed().as_secs_f64() * 1000.0
    }

    #[inline]
    pub fn now_ms_i64(&self) -> i64 {
        self.now_ms().round() as i64
    }

    /// Convert a target Unix timestamp (ms) into a monotonic `Instant` for zero-jitter waiting.
    pub fn target_instant(&self, target_unix_ms: f64) -> Option<Instant> {
        let guard = self.anchor.read();
        let current_ref = guard.ref_unix_ms + guard.mono.elapsed().as_secs_f64() * 1000.0;
        let diff_ms = target_unix_ms - current_ref;
        if diff_ms <= 0.0 {
            return None;
        }
        Some(Instant::now() + Duration::from_secs_f64(diff_ms / 1000.0))
    }

    pub fn status(&self) -> NtpSample {
        let guard = self.anchor.read();
        NtpSample {
            server: guard.source.clone(),
            offset_ms: guard.offset_ms,
            rtt_ms: guard.rtt_ms,
        }
    }

    /// Race all Mainland China NTP servers in parallel and anchor the monotonic clock
    /// to the lowest-RTT median offset.
    pub async fn sync_mainland(&self) -> Option<NtpSample> {
        let mut set = JoinSet::new();
        for &server in MAINLAND_NTP_SERVERS {
            let srv = server.to_string();
            set.spawn(async move { query_sntp_once(&srv, Duration::from_millis(1200)).await });
        }

        let mut samples = Vec::with_capacity(MAINLAND_NTP_SERVERS.len());
        while let Some(res) = set.join_next().await {
            if let Ok(Ok(sample)) = res {
                samples.push(sample);
            }
        }

        if samples.is_empty() {
            return None;
        }

        samples.sort_by(|a, b| a.rtt_ms.total_cmp(&b.rtt_ms));
        let top = &samples[..samples.len().min(3)];
        let mut offsets: Vec<f64> = top.iter().map(|s| s.offset_ms).collect();
        offsets.sort_by(|a, b| a.total_cmp(b));
        let median_offset_ms = if offsets.len() % 2 == 1 {
            offsets[offsets.len() / 2]
        } else {
            let mid = offsets.len() / 2;
            (offsets[mid - 1] + offsets[mid]) / 2.0
        };

        let best = &samples[0];
        let now_mono = Instant::now();
        let ref_unix_ms = system_now_ms() - median_offset_ms;

        let chosen = NtpSample {
            server: best.server.clone(),
            offset_ms: median_offset_ms,
            rtt_ms: best.rtt_ms,
        };

        {
            let mut guard = self.anchor.write();
            guard.mono = now_mono;
            guard.ref_unix_ms = ref_unix_ms;
            guard.source = format!("ntp:{}", chosen.server);
            guard.offset_ms = chosen.offset_ms;
            guard.rtt_ms = chosen.rtt_ms;
        }

        Some(chosen)
    }
}

#[inline]
pub fn system_now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
        * 1000.0
}

/// RFC 5905 SNTP v4 client over UDP (zero external crates).
async fn query_sntp_once(server: &str, req_timeout: Duration) -> Result<NtpSample, String> {
    let sock = UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| format!("udp bind failed: {e}"))?;
    sock.connect(server)
        .await
        .map_err(|e| format!("udp connect {server} failed: {e}"))?;

    let mut packet = [0u8; 48];
    // LI=0, VN=4, Mode=3 (client) -> 0x23
    packet[0] = 0x23;

    let t1_sys = system_now_ms();
    let t1_mono = Instant::now();
    sock.send(&packet)
        .await
        .map_err(|e| format!("udp send failed: {e}"))?;

    let mut resp = [0u8; 48];
    let n = timeout(req_timeout, sock.recv(&mut resp))
        .await
        .map_err(|_| format!("sntp timeout: {server}"))?
        .map_err(|e| format!("udp recv failed: {e}"))?;
    let rtt_ms = t1_mono.elapsed().as_secs_f64() * 1000.0;
    let t4_sys = t1_sys + rtt_ms;

    if n < 48 {
        return Err(format!("short sntp response from {server}: {n} bytes"));
    }

    let t2_ms = parse_ntp_timestamp_ms(&resp[32..40])?;
    let t3_ms = parse_ntp_timestamp_ms(&resp[40..48])?;

    // Standard NTP offset: server - local = ((t2 - t1) + (t3 - t4)) / 2
    // Project convention: local - server = -((t2 - t1) + (t3 - t4)) / 2
    let offset_ms = -(((t2_ms - t1_sys) + (t3_ms - t4_sys)) / 2.0);
    let server_delay_ms = (t3_ms - t2_ms).max(0.0);
    let net_rtt_ms = (rtt_ms - server_delay_ms).max(0.0);

    Ok(NtpSample {
        server: server.to_string(),
        offset_ms,
        rtt_ms: net_rtt_ms,
    })
}

fn parse_ntp_timestamp_ms(bytes: &[u8]) -> Result<f64, String> {
    if bytes.len() < 8 {
        return Err("invalid ntp timestamp slice".to_string());
    }
    let secs = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u64;
    let frac = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as u64;
    if secs < NTP_UNIX_OFFSET_SECS {
        return Err("ntp timestamp before unix epoch".to_string());
    }
    let unix_secs = (secs - NTP_UNIX_OFFSET_SECS) as f64;
    let frac_secs = (frac as f64) / 4_294_967_296.0;
    Ok((unix_secs + frac_secs) * 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntp_servers_are_strictly_mainland_china() {
        let forbidden = ["cloudflare", "google", "nist", "apple", "windows", "pool.ntp.org"];
        assert!(MAINLAND_NTP_SERVERS.len() >= 3);
        for &srv in MAINLAND_NTP_SERVERS {
            let low = srv.to_ascii_lowercase();
            for bad in forbidden {
                assert!(!low.contains(bad), "Forbidden foreign NTP server: {srv}");
            }
            assert!(
                low.contains(".cn") || low.contains("aliyun.com") || low.contains("tencent.com"),
                "Expected Mainland China NTP server: {srv}"
            );
        }
    }

    #[test]
    fn parse_ntp_timestamp_works() {
        let unix_sec: u64 = 1_700_000_000;
        let ntp_sec = (unix_sec + NTP_UNIX_OFFSET_SECS) as u32;
        let frac: u32 = 0x8000_0000; // 0.5s
        let mut buf = [0u8; 8];
        buf[0..4].copy_from_slice(&ntp_sec.to_be_bytes());
        buf[4..8].copy_from_slice(&frac.to_be_bytes());
        let ms = parse_ntp_timestamp_ms(&buf).unwrap();
        assert!((ms - 1_700_000_000_500.0).abs() < 0.01);
    }
}
