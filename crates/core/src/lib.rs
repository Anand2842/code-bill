//! DevMeter core: canonical usage events, money, pricing, allocation, billing.
//!
//! Money is always integer minor units (cents/paise). Token prices are
//! integer minor units per 1,000,000 tokens in the pricing currency (USD).
//! No floating point is ever used for final monetary values.

pub mod allocation;
pub mod billing;
pub mod catalogue;
pub mod error;
pub mod pricing;

use serde::{Deserialize, Serialize};

pub use error::CoreError;
pub use pricing::{ModelPrice, PriceOutcome, price_usage};

/// Schema version emitted by all collectors.
pub const SCHEMA_VERSION: u32 = 1;

/// Canonical usage event produced by every collector.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsageEvent {
    pub id: String,
    pub schema_version: u32,
    pub source: EventSource,
    pub attribution: Attribution,
    pub model: ModelIdentity,
    pub usage: TokenUsage,
    pub accounting: AccountingData,
    pub timestamps: EventTimestamps,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EventSource {
    pub agent: String,
    pub source_id: String,
    pub session_id: String,
    pub message_id: Option<String>,
    pub source_file: String,
    pub source_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Attribution {
    pub project_id: Option<String>,
    pub client_id: Option<String>,
    /// "explicit" | "repo_root" | "cwd" | "git_root" | "session_map" | "manual" | "unassigned"
    pub confidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelIdentity {
    pub provider: String,
    pub model_id: String,
    pub display_name: Option<String>,
}

/// Token counts. `None` means "not reported by the source" and must never
/// be treated as zero for accounting; pricing skips missing categories and
/// marks the event incomplete.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TokenUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
}

impl TokenUsage {
    pub fn is_complete(&self) -> bool {
        self.input_tokens.is_some() && self.output_tokens.is_some()
    }
    /// Derived total excluding reasoning double-count: reasoning tokens are
    /// already included in output_tokens by Claude/OpenAI reporting, so they
    /// are never added here.
    pub fn derived_total(&self) -> Option<u64> {
        match (self.input_tokens, self.output_tokens) {
            (Some(i), Some(o)) => Some(
                i + o + self.cache_read_tokens.unwrap_or(0) + self.cache_write_tokens.unwrap_or(0),
            ),
            _ => self.total_tokens,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AccountingData {
    pub api_equivalent_minor: Option<i64>,
    pub currency: String,
    pub pricing_version: Option<String>,
    /// "priced" | "family" | "unpriced" | "incomplete" | "free"
    pub confidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EventTimestamps {
    pub occurred_at: String,
    pub collected_at: String,
}

impl UsageEvent {
    /// Deterministic dedup identity: (agent, source_event_id) is unique in
    /// the ledger. Prefers the provider message/response id.
    pub fn source_event_id(&self) -> String {
        if let Some(m) = &self.source.message_id {
            if !m.is_empty() {
                return m.clone();
            }
        }
        self.source.source_id.clone()
    }
}

/// Round-half-up division for non-negative i128 money math.
pub fn div_round_half_up(numerator: i128, denominator: i128) -> i64 {
    assert!(denominator > 0);
    let q = numerator / denominator;
    let r = numerator % denominator;
    let v = if r.abs() * 2 >= denominator {
        if numerator >= 0 { q + 1 } else { q - 1 }
    } else {
        q
    };
    v as i64
}

/// Exact cost unit: millionths of a minor unit (1e-6 cent). Tokens times a
/// price in minor units per 1M tokens lands on this unit without rounding,
/// so per-event costs are stored exactly and only totals are rounded.
pub const EXACT_PER_MINOR: i64 = 1_000_000;

/// Round an exact cost (see [`EXACT_PER_MINOR`]) to minor units, half up.
pub fn exact_to_minor(exact: i64) -> i64 {
    div_round_half_up(exact as i128, EXACT_PER_MINOR as i128)
}

/// Format an exact USD cost as a decimal dollar string ("0.00406500").
pub fn format_exact_usd(exact: i64) -> String {
    let scale = EXACT_PER_MINOR as u64 * 100;
    let abs = exact.unsigned_abs();
    let sign = if exact < 0 { "-" } else { "" };
    format!("{sign}{}.{:08}", abs / scale, abs % scale)
}

/// Convert USD minor units to a target currency minor using a rational rate
/// (target_major_per_usd = num/den). e.g. USD->INR 83.50 => num=167, den=2.
pub fn convert_minor(usd_minor: i64, fx_num: i64, fx_den: i64) -> i64 {
    div_round_half_up(usd_minor as i128 * fx_num as i128, fx_den as i128)
}

/// Format minor units as "1,234.56" with the given exponent (2 = cents).
pub fn format_minor(minor: i64, exponent: u32) -> String {
    let neg = minor < 0;
    let abs = minor.unsigned_abs();
    let scale = 10u64.pow(exponent);
    let whole = abs / scale;
    let frac = abs % scale;
    let whole_s = group_thousands(whole);
    if exponent == 0 {
        format!("{}{}", if neg { "-" } else { "" }, whole_s)
    } else {
        format!(
            "{}{}.{:0width$}",
            if neg { "-" } else { "" },
            whole_s,
            frac,
            width = exponent as usize
        )
    }
}

fn group_thousands(mut n: u64) -> String {
    let mut parts: Vec<String> = Vec::new();
    loop {
        let chunk = n % 1000;
        n /= 1000;
        if n == 0 {
            parts.push(chunk.to_string());
            break;
        }
        parts.push(format!("{:03}", chunk));
    }
    parts.reverse();
    parts.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_money() {
        assert_eq!(format_minor(123456, 2), "1,234.56");
        assert_eq!(format_minor(0, 2), "0.00");
        assert_eq!(format_minor(-500, 2), "-5.00");
        assert_eq!(format_minor(100000000, 2), "1,000,000.00");
        assert_eq!(format_minor(4200, 0), "4,200");
    }

    #[test]
    fn round_half_up() {
        assert_eq!(div_round_half_up(5, 2), 3);
        assert_eq!(div_round_half_up(4, 2), 2);
        assert_eq!(div_round_half_up(3, 2), 2);
        assert_eq!(div_round_half_up(-5, 2), -3);
    }

    #[test]
    fn exact_cost_formatting() {
        assert_eq!(exact_to_minor(499_999), 0);
        assert_eq!(exact_to_minor(500_000), 1);
        assert_eq!(format_exact_usd(406_500), "0.00406500");
        assert_eq!(format_exact_usd(123_456_000_000), "1234.56000000");
    }

    #[test]
    fn fx_conversion() {
        // $1.00 (100 USD minor) at 83.50 INR/USD => 8350 paise (Rs 83.50)
        assert_eq!(convert_minor(100, 167, 2), 8350);
    }

    #[test]
    fn derived_total_excludes_reasoning() {
        let u = TokenUsage {
            input_tokens: Some(100),
            output_tokens: Some(50), // includes 10 reasoning
            cache_read_tokens: Some(20),
            cache_write_tokens: Some(5),
            reasoning_tokens: Some(10),
            total_tokens: None,
        };
        assert_eq!(u.derived_total(), Some(175));
    }
}
