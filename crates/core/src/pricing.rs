//! API-equivalent pricing engine.
//!
//! Prices are integer minor units (USD cents) per 1,000,000 tokens.
//! Cost per category is computed with integer math and rounded half-up,
//! then summed. Missing token categories are skipped (never assumed zero
//! for a present category); events missing input/output are "incomplete".

use crate::{TokenUsage, div_round_half_up};

/// One model's published price list (minor units per 1M tokens, USD).
#[derive(Debug, Clone, PartialEq)]
pub struct ModelPrice {
    pub provider: String,
    pub model_id: String,
    pub family: Option<String>,
    pub input_per_million: i64,
    pub output_per_million: i64,
    pub cache_read_per_million: Option<i64>,
    pub cache_write_per_million: Option<i64>,
    /// Cached-input price where the provider bills it separately (OpenAI).
    pub cached_input_per_million: Option<i64>,
    pub currency: String,
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PriceOutcome {
    /// Exact model match, maintainer-verified price.
    Priced {
        usd_minor: i64,
        pricing_version: String,
    },
    /// Family/tier inference (e.g. claude-sonnet-4-5-20250929 -> sonnet tier).
    FamilyPriced {
        usd_minor: i64,
        pricing_version: String,
        family: String,
    },
    /// Known free endpoint (price is genuinely zero).
    Free { pricing_version: String },
    /// No price known for this model. Cost stays NULL in the ledger.
    Unpriced,
    /// Token counts missing; cannot price honestly.
    Incomplete,
}

impl PriceOutcome {
    pub fn usd_minor(&self) -> Option<i64> {
        match self {
            PriceOutcome::Priced { usd_minor, .. } => Some(*usd_minor),
            PriceOutcome::FamilyPriced { usd_minor, .. } => Some(*usd_minor),
            PriceOutcome::Free { .. } => Some(0),
            _ => None,
        }
    }
    pub fn confidence(&self) -> &'static str {
        match self {
            PriceOutcome::Priced { .. } => "priced",
            PriceOutcome::FamilyPriced { .. } => "family",
            PriceOutcome::Free { .. } => "free",
            PriceOutcome::Unpriced => "unpriced",
            PriceOutcome::Incomplete => "incomplete",
        }
    }
    pub fn pricing_version(&self) -> Option<&str> {
        match self {
            PriceOutcome::Priced {
                pricing_version, ..
            } => Some(pricing_version),
            PriceOutcome::FamilyPriced {
                pricing_version, ..
            } => Some(pricing_version),
            PriceOutcome::Free { pricing_version } => Some(pricing_version),
            _ => None,
        }
    }
}

fn category_cost(tokens: u64, per_million_minor: i64) -> i64 {
    div_round_half_up(tokens as i128 * per_million_minor as i128, 1_000_000)
}

/// Price one usage record against a resolved model price.
///
/// Accounting rules:
/// - Anthropic: `input_tokens` excludes cache tokens; cache read/write are
///   billed separately. Total context = input + cache_read + cache_write.
/// - OpenAI: `input_tokens` *includes* `cached_input_tokens`. We therefore
///   bill (input - cached) at the input rate and cached at the cached rate
///   (falling back to input rate when no cached rate is published).
///   `reasoning_tokens` are already inside output and never re-billed.
pub fn price_usage(
    usage: &TokenUsage,
    price: &ModelPrice,
    pricing_version: &str,
    openai_style_cached_included: bool,
) -> PriceOutcome {
    if !usage.is_complete() {
        return PriceOutcome::Incomplete;
    }
    let input = usage.input_tokens.unwrap_or(0);
    let output = usage.output_tokens.unwrap_or(0);
    let cache_read = usage.cache_read_tokens.unwrap_or(0);
    let cache_write = usage.cache_write_tokens.unwrap_or(0);

    let mut usd_minor: i128 = 0;
    usd_minor += category_cost(output, price.output_per_million) as i128;

    if openai_style_cached_included {
        let cached = cache_read.min(input);
        let fresh = input - cached;
        usd_minor += category_cost(fresh, price.input_per_million) as i128;
        let cached_rate = price
            .cached_input_per_million
            .unwrap_or(price.input_per_million);
        usd_minor += category_cost(cached, cached_rate) as i128;
        if cache_write > 0 {
            if let Some(w) = price.cache_write_per_million {
                usd_minor += category_cost(cache_write, w) as i128;
            }
        }
    } else {
        usd_minor += category_cost(input, price.input_per_million) as i128;
        if cache_read > 0 {
            if let Some(r) = price.cache_read_per_million {
                usd_minor += category_cost(cache_read, r) as i128;
            }
        }
        if cache_write > 0 {
            if let Some(w) = price.cache_write_per_million {
                usd_minor += category_cost(cache_write, w) as i128;
            }
        }
    }

    if price.input_per_million == 0 && price.output_per_million == 0 {
        PriceOutcome::Free {
            pricing_version: pricing_version.to_string(),
        }
    } else {
        PriceOutcome::Priced {
            usd_minor: usd_minor as i64,
            pricing_version: pricing_version.to_string(),
        }
    }
}

/// True when the provider reports cached tokens inside the input total.
pub fn cached_included_in_input(provider: &str) -> bool {
    matches!(
        provider.to_ascii_lowercase().as_str(),
        "openai" | "codex" | "xai"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sonnet() -> ModelPrice {
        ModelPrice {
            provider: "anthropic".into(),
            model_id: "claude-sonnet-4".into(),
            family: Some("sonnet".into()),
            input_per_million: 300,   // $3.00
            output_per_million: 1500, // $15.00
            cache_read_per_million: Some(30),
            cache_write_per_million: Some(375),
            cached_input_per_million: None,
            currency: "USD".into(),
            verified: true,
        }
    }

    #[test]
    fn anthropic_cache_billed_separately() {
        let u = TokenUsage {
            input_tokens: Some(1000),
            output_tokens: Some(500),
            cache_read_tokens: Some(2000),
            cache_write_tokens: Some(100),
            reasoning_tokens: Some(50),
            total_tokens: None,
        };
        let out = price_usage(&u, &sonnet(), "1.0.0", false);
        // in: 1000*300/1e6=0.3->0 ; out: 500*1500/1e6=0.75->1
        // read: 2000*30/1e6=0.06->0 ; write: 100*375/1e6=0.0375->0  => 1 cent
        assert_eq!(out.usd_minor(), Some(1));
    }

    #[test]
    fn anthropic_large_counts() {
        let u = TokenUsage {
            input_tokens: Some(1_000_000),
            output_tokens: Some(100_000),
            cache_read_tokens: Some(2_000_000),
            cache_write_tokens: Some(0),
            reasoning_tokens: None,
            total_tokens: None,
        };
        let out = price_usage(&u, &sonnet(), "1.0.0", false);
        // 300 + 150 + 60 = 510 cents = $5.10
        assert_eq!(out.usd_minor(), Some(510));
    }

    #[test]
    fn openai_cached_split() {
        let p = ModelPrice {
            provider: "openai".into(),
            model_id: "gpt-4o".into(),
            family: None,
            input_per_million: 250,
            output_per_million: 1000,
            cache_read_per_million: None,
            cache_write_per_million: None,
            cached_input_per_million: Some(125),
            currency: "USD".into(),
            verified: true,
        };
        let u = TokenUsage {
            input_tokens: Some(1_000_000), // includes 400k cached
            output_tokens: Some(100_000),
            cache_read_tokens: Some(400_000),
            cache_write_tokens: None,
            reasoning_tokens: Some(10_000),
            total_tokens: None,
        };
        let out = price_usage(&u, &p, "1.0.0", true);
        // fresh 600k*250=150 ; cached 400k*125=50 ; out 100k*1000=100 => 300
        assert_eq!(out.usd_minor(), Some(300));
    }

    #[test]
    fn missing_tokens_incomplete() {
        let u = TokenUsage::default();
        assert_eq!(
            price_usage(&u, &sonnet(), "1", false),
            PriceOutcome::Incomplete
        );
    }

    #[test]
    fn free_model_zero() {
        let mut p = sonnet();
        p.input_per_million = 0;
        p.output_per_million = 0;
        let u = TokenUsage {
            input_tokens: Some(100),
            output_tokens: Some(100),
            cache_read_tokens: None,
            cache_write_tokens: None,
            reasoning_tokens: None,
            total_tokens: None,
        };
        let out = price_usage(&u, &p, "1", false);
        assert_eq!(out.usd_minor(), Some(0));
        assert_eq!(out.confidence(), "free");
    }
}
