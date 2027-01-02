//! 整数マイクロバイト精度（FPU 完全ゼロ）のトークンバケット送信流量制御器。

const MICRO_SCALE: u128 = 1_000_000;

/// 整数マイクロバイト精度（FPU 完全ゼロ）のトークンバケット送信流量制御器。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenBucketPacer {
    rate_bytes_per_sec: u64,
    burst_capacity_bytes: u64,
    tokens_micro_bytes: u128,
    last_refill_micros: u64,
}

impl TokenBucketPacer {
    /// 指定レート（B/s）・バースト容量（B）・初期時刻（us）で満タン初期化します。
    pub const fn new(
        rate_bytes_per_sec: u64,
        burst_capacity_bytes: u64,
        initial_now_micros: u64,
    ) -> Self {
        Self {
            rate_bytes_per_sec,
            burst_capacity_bytes,
            tokens_micro_bytes: (burst_capacity_bytes as u128).saturating_mul(MICRO_SCALE),
            last_refill_micros: initial_now_micros,
        }
    }

    /// 初期トークン残量（バイト、バースト容量で上限クランプ）を指定します。
    pub const fn with_initial_tokens_bytes(mut self, bytes: u64) -> Self {
        let clamped = if bytes < self.burst_capacity_bytes {
            bytes
        } else {
            self.burst_capacity_bytes
        };
        self.tokens_micro_bytes = (clamped as u128).saturating_mul(MICRO_SCALE);
        self
    }

    /// 現在時刻（マイクロ秒）までの経過時間に応じてトークンを厳密整数補充します。
    pub fn refill(&mut self, now_micros: u64) {
        let elapsed = now_micros.saturating_sub(self.last_refill_micros) as u128;
        let added = elapsed.saturating_mul(self.rate_bytes_per_sec as u128);
        let max_tokens = (self.burst_capacity_bytes as u128).saturating_mul(MICRO_SCALE);
        let next = self.tokens_micro_bytes.saturating_add(added);
        self.tokens_micro_bytes = if next < max_tokens { next } else { max_tokens };
        if now_micros > self.last_refill_micros {
            self.last_refill_micros = now_micros;
        }
    }

    /// 現在即座に消費可能な整数バイト数を返します。
    pub const fn available_bytes(&self) -> u64 {
        (self.tokens_micro_bytes / MICRO_SCALE) as u64
    }

    /// 指定データグラム長を送信可能なら消費し、不可なら必要待機マイクロ秒を返します。
    pub fn try_acquire(&mut self, datagram_bytes: usize, now_micros: u64) -> Result<(), u64> {
        self.refill(now_micros);
        let needed = (datagram_bytes as u128).saturating_mul(MICRO_SCALE);
        let max_tokens = (self.burst_capacity_bytes as u128).saturating_mul(MICRO_SCALE);
        if needed > max_tokens || (needed > self.tokens_micro_bytes && self.rate_bytes_per_sec == 0)
        {
            return Err(u64::MAX);
        }
        if self.tokens_micro_bytes >= needed {
            self.tokens_micro_bytes -= needed;
            return Ok(());
        }
        let deficit = needed - self.tokens_micro_bytes;
        let rate = self.rate_bytes_per_sec as u128;
        let wait = deficit.saturating_add(rate.saturating_sub(1)) / rate;
        let wait_u64 = if wait > u64::MAX as u128 {
            u64::MAX
        } else {
            wait as u64
        };
        Err(wait_u64.max(1))
    }
}
