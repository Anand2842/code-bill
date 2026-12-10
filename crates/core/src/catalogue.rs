//! Bundled pricing catalogue. Prices are published provider API prices in
//! USD minor units per 1,000,000 tokens, maintained by the project and
//! refreshed via signed catalogue updates. `verified` marks prices checked
//! against the provider's public pricing page by a maintainer.

use crate::TokenUsage;
use crate::pricing::{ModelPrice, PriceOutcome, cached_included_in_input, price_usage};

pub const CATALOGUE_VERSION: &str = "1.1.0";

fn mp(
    provider: &str,
    model_id: &str,
    family: Option<&str>,
    input: i64,
    output: i64,
    cache_read: Option<i64>,
    cache_write: Option<i64>,
    cached_input: Option<i64>,
    verified: bool,
) -> ModelPrice {
    ModelPrice {
        provider: provider.into(),
        model_id: model_id.into(),
        family: family.map(str::to_string),
        input_per_million: input,
        output_per_million: output,
        cache_read_per_million: cache_read,
        cache_write_per_million: cache_write,
        cached_input_per_million: cached_input,
        currency: "USD".into(),
        verified,
    }
}

/// Published API prices (USD cents per 1M tokens).
/// Cache write (Anthropic) = 1.25x input (5m TTL); cache read = 0.1x input.
pub fn bundled_catalogue() -> Vec<ModelPrice> {
    vec![
        mp(
            "anthropic",
            "claude-opus-4-1",
            Some("opus-legacy"),
            1500,
            7500,
            Some(150),
            Some(1875),
            None,
            true,
        ),
        mp(
            "anthropic",
            "claude-opus-4",
            Some("opus-legacy"),
            1500,
            7500,
            Some(150),
            Some(1875),
            None,
            true,
        ),
        mp(
            "anthropic",
            "claude-opus-4-5",
            Some("opus-current"),
            500,
            2500,
            Some(50),
            Some(625),
            None,
            true,
        ),
        mp(
            "anthropic",
            "claude-opus-5",
            Some("opus-current"),
            500,
            2500,
            Some(50),
            Some(625),
            None,
            true,
        ),
        mp(
            "anthropic",
            "claude-opus-5-5",
            Some("opus55"),
            400,
            2000,
            Some(20),
            Some(500),
            None,
            true,
        ),
        mp(
            "anthropic",
            "claude-sonnet-4-5",
            Some("sonnet-legacy"),
            300,
            1500,
            Some(30),
            Some(375),
            None,
            true,
        ),
        mp(
            "anthropic",
            "claude-sonnet-4",
            Some("sonnet-legacy"),
            300,
            1500,
            Some(30),
            Some(375),
            None,
            true,
        ),
        mp(
            "anthropic",
            "claude-sonnet-4-6",
            Some("sonnet-legacy"),
            300,
            1500,
            Some(30),
            Some(375),
            None,
            true,
        ),
        mp(
            "anthropic",
            "claude-sonnet-5",
            Some("sonnet-current"),
            200,
            1000,
            Some(20),
            Some(250),
            None,
            true,
        ),
        mp(
            "anthropic",
            "claude-sonnet-5-5",
            Some("sonnet55"),
            200,
            1000,
            Some(10),
            Some(250),
            None,
            true,
        ),
        mp(
            "anthropic",
            "claude-haiku-4-5",
            Some("haiku-current"),
            100,
            500,
            Some(10),
            Some(125),
            None,
            true,
        ),
        mp(
            "anthropic",
            "claude-haiku-5-5",
            Some("haiku55"),
            10,
            50,
            Some(1),
            Some(13),
            None,
            true,
        ),
        mp(
            "anthropic",
            "claude-3-7-sonnet",
            Some("sonnet-legacy"),
            300,
            1500,
            Some(30),
            Some(375),
            None,
            false,
        ),
        mp(
            "anthropic",
            "claude-3-5-sonnet",
            Some("sonnet-legacy"),
            300,
            1500,
            Some(30),
            Some(375),
            None,
            false,
        ),
        mp(
            "anthropic",
            "claude-3-5-haiku",
            Some("haiku-legacy"),
            80,
            400,
            Some(8),
            Some(100),
            None,
            false,
        ),
        mp(
            "anthropic",
            "claude-3-opus",
            Some("opus-legacy"),
            1500,
            7500,
            Some(150),
            Some(1875),
            None,
            false,
        ),
        mp(
            "anthropic",
            "claude-3-haiku",
            Some("haiku-legacy"),
            25,
            125,
            Some(3),
            Some(31),
            None,
            false,
        ),
        mp(
            "openai",
            "gpt-6.2-astra",
            Some("gpt-astra"),
            800,
            4000,
            None,
            None,
            Some(40),
            true,
        ),
        mp(
            "openai",
            "gpt-5.4-mini",
            Some("gpt-54mini"),
            75,
            450,
            None,
            None,
            Some(8),
            true,
        ),
        mp(
            "openai",
            "gpt-5.4-nano",
            Some("gpt-54nano"),
            20,
            125,
            None,
            None,
            Some(2),
            true,
        ),
        mp(
            "openai",
            "gpt-5.3-codex",
            Some("gpt-codex53"),
            175,
            1400,
            None,
            None,
            Some(18),
            true,
        ),
        mp(
            "openai",
            "gpt-5.2",
            Some("gpt-52"),
            175,
            1400,
            None,
            None,
            Some(18),
            true,
        ),
        mp(
            "openai",
            "gpt-5.1",
            Some("gpt-5"),
            125,
            1000,
            None,
            None,
            Some(13),
            true,
        ),
        mp(
            "openai",
            "gpt-5",
            Some("gpt-5"),
            125,
            1000,
            None,
            None,
            Some(13),
            true,
        ),
        mp(
            "openai",
            "gpt-5-codex",
            Some("gpt-5"),
            125,
            1000,
            None,
            None,
            Some(13),
            false,
        ),
        mp(
            "openai",
            "gpt-5-mini",
            Some("gpt-5-mini"),
            25,
            200,
            None,
            None,
            Some(3),
            true,
        ),
        mp(
            "openai",
            "gpt-5-nano",
            Some("gpt-5-nano"),
            5,
            40,
            None,
            None,
            Some(1),
            true,
        ),
        mp(
            "openai",
            "gpt-4.1",
            Some("gpt-41"),
            200,
            800,
            None,
            None,
            Some(50),
            true,
        ),
        mp(
            "openai",
            "gpt-4.1-mini",
            Some("gpt-41mini"),
            40,
            160,
            None,
            None,
            Some(10),
            true,
        ),
        mp(
            "openai",
            "gpt-4.1-nano",
            Some("gpt-41nano"),
            10,
            40,
            None,
            None,
            Some(3),
            true,
        ),
        mp(
            "openai",
            "gpt-4o",
            Some("gpt-4o"),
            250,
            1000,
            None,
            None,
            Some(125),
            true,
        ),
        mp(
            "openai",
            "gpt-4o-mini",
            Some("gpt-4o-mini"),
            15,
            60,
            None,
            None,
            Some(8),
            true,
        ),
        mp(
            "openai",
            "o3",
            Some("o-series"),
            200,
            800,
            None,
            None,
            Some(50),
            true,
        ),
        mp(
            "openai",
            "o3-mini",
            Some("o-series"),
            110,
            440,
            None,
            None,
            Some(55),
            true,
        ),
        mp(
            "openai",
            "o4-mini",
            Some("o-series"),
            110,
            440,
            None,
            None,
            Some(28),
            true,
        ),
        mp(
            "google",
            "gemini-2.5-pro",
            Some("gemini-pro"),
            125,
            1000,
            None,
            None,
            Some(13),
            true,
        ),
        mp(
            "google",
            "gemini-2.5-flash",
            Some("gemini-flash"),
            30,
            250,
            None,
            None,
            Some(3),
            true,
        ),
        mp(
            "google",
            "gemini-2.5-flash-lite",
            Some("gemini-flash"),
            10,
            40,
            None,
            None,
            Some(1),
            true,
        ),
        mp(
            "google",
            "gemini-2.0-flash",
            Some("gemini-flash"),
            10,
            40,
            None,
            None,
            None,
            false,
        ),
        mp(
            "google",
            "gemini-3.8-flash",
            Some("gemini-3-flash"),
            75,
            375,
            None,
            None,
            Some(8),
            true,
        ),
        mp(
            "xai",
            "grok-4.3",
            Some("grok"),
            125,
            250,
            None,
            None,
            Some(20),
            true,
        ),
        mp(
            "xai",
            "grok-4.7",
            Some("grok47"),
            200,
            600,
            None,
            None,
            Some(50),
            true,
        ),
        mp(
            "deepseek",
            "deepseek-flash",
            Some("deepseek-flash"),
            15,
            60,
            Some(0),
            None,
            None,
            true,
        ),
        mp(
            "deepseek",
            "deepseek-v4-pro",
            Some("deepseek-pro"),
            66,
            198,
            Some(2),
            None,
            None,
            true,
        ),
        mp(
            "opencode",
            "minimax-m2.5-free",
            Some("free"),
            0,
            0,
            Some(0),
            Some(0),
            None,
            true,
        ),
        mp(
            "opencode",
            "big-pickle",
            Some("free"),
            0,
            0,
            Some(0),
            Some(0),
            None,
            true,
        ),
    ]
}

/// Family inference rules, most specific first. Used only when no exact
/// model-id match exists (dated snapshots, provider aliases).
const FAMILY_RULES: &[(&str, &str)] = &[
    // Anthropic: version-aware tiers (specific first).
    ("opus-5-5", "opus55"),
    ("opus-5.5", "opus55"),
    ("opus-5", "opus-current"),
    ("opus-4-8", "opus-current"),
    ("opus-4-7", "opus-current"),
    ("opus-4-6", "opus-current"),
    ("opus-4-5", "opus-current"),
    ("opus-4-1", "opus-legacy"),
    ("opus-4", "opus-legacy"),
    ("opus", "opus-current"),
    ("sonnet-5-5", "sonnet55"),
    ("sonnet-5.5", "sonnet55"),
    ("sonnet-5", "sonnet-current"),
    ("sonnet-4", "sonnet-legacy"),
    ("sonnet", "sonnet-legacy"),
    ("haiku-5-5", "haiku55"),
    ("haiku-5.5", "haiku55"),
    ("haiku-4-5", "haiku-current"),
    ("haiku", "haiku-current"),
    // OpenAI.
    ("gpt-6.2", "gpt-astra"),
    ("gpt-5.4-mini", "gpt-54mini"),
    ("gpt-5.4-nano", "gpt-54nano"),
    ("gpt-5.4", "gpt-54mini"),
    ("gpt-5.3-codex", "gpt-codex53"),
    ("gpt-5.2", "gpt-52"),
    ("gpt-5-mini", "gpt-5-mini"),
    ("gpt-5-nano", "gpt-5-nano"),
    ("codex", "gpt-5"),
    ("gpt-5", "gpt-5"),
    ("gpt-4.1-mini", "gpt-41mini"),
    ("gpt-4.1-nano", "gpt-41nano"),
    ("gpt-4.1", "gpt-41"),
    ("gpt-4o-mini", "gpt-4o-mini"),
    ("gpt-4o", "gpt-4o"),
    ("o4-mini", "o-series"),
    ("o3-mini", "o-series"),
    ("o3", "o-series"),
    // Google (gemini-3 handled specially in resolve_price).
    ("gemini-2.5-flash-lite", "gemini-flash"),
    ("gemini-2.5-flash", "gemini-flash"),
    ("gemini-2.5-pro", "gemini-pro"),
    ("gemini-2.0-flash", "gemini-flash"),
    ("gemini", "gemini-flash"),
    // xAI: retired grok-3/grok-4 ids are routed to grok-4.3 rates by xAI.
    ("grok-4.7", "grok47"),
    ("grok-4", "grok"),
    ("grok", "grok"),
    // DeepSeek: legacy v4-flash ids are served by deepseek-flash.
    ("deepseek-v4-pro", "deepseek-pro"),
    ("deepseek-v4-flash", "deepseek-flash"),
    ("deepseek-flash", "deepseek-flash"),
    ("deepseek", "deepseek-flash"),
];

/// Resolve a price for (provider, model_id). Returns (price, exact_match).
pub fn resolve_price<'a>(
    catalogue: &'a [ModelPrice],
    provider: &str,
    model_id: &str,
) -> Option<(&'a ModelPrice, bool)> {
    let model_lc = model_id.to_ascii_lowercase();
    // Exact match (provider-agnostic fallback: model ids are usually unique).
    if let Some(p) = catalogue
        .iter()
        .find(|p| p.model_id == model_lc && p.provider == provider.to_ascii_lowercase())
    {
        return Some((p, true));
    }
    if let Some(p) = catalogue.iter().find(|p| p.model_id == model_lc) {
        return Some((p, true));
    }
    // Free-tier suffix used by OpenCode Zen, e.g. "minimax-m2.5-free".
    if model_lc.ends_with("-free") {
        if let Some(p) = catalogue
            .iter()
            .find(|p| p.provider == "opencode" && p.input_per_million == 0)
        {
            return Some((p, true));
        }
    }
    // Gemini 3.x: flash variants resolve to the verified 3.8 Flash tier;
    // other 3.x tiers (e.g. pro previews) have no verified price -> None.
    if model_lc.contains("gemini-3") {
        if model_lc.contains("flash") {
            if let Some(p) = catalogue
                .iter()
                .find(|p| p.family.as_deref() == Some("gemini-3-flash"))
            {
                return Some((p, false));
            }
        }
        return None;
    }
    // Family inference.
    for (needle, family) in FAMILY_RULES {
        if model_lc.contains(needle) {
            if let Some(p) = catalogue
                .iter()
                .find(|p| p.family.as_deref() == Some(*family))
            {
                return Some((p, false));
            }
        }
    }
    None
}

/// Price a usage record end-to-end against the bundled catalogue.
pub fn price_with_catalogue(
    catalogue: &[ModelPrice],
    provider: &str,
    model_id: &str,
    usage: &TokenUsage,
) -> PriceOutcome {
    if !usage.is_complete() {
        return PriceOutcome::Incomplete;
    }
    match resolve_price(catalogue, provider, model_id) {
        None => PriceOutcome::Unpriced,
        Some((price, exact)) => {
            let out = price_usage(
                usage,
                price,
                CATALOGUE_VERSION,
                cached_included_in_input(provider) || cached_included_in_input(&price.provider),
            );
            match (out, exact) {
                (
                    PriceOutcome::Priced {
                        usd_minor,
                        pricing_version,
                    },
                    false,
                ) => PriceOutcome::FamilyPriced {
                    usd_minor,
                    pricing_version,
                    family: price.family.clone().unwrap_or_else(|| "unknown".into()),
                },
                (other, _) => other,
            }
        }
    }
}

/// FX rates: (from, to) -> (num, den) meaning 1 major(from) = num/den major(to).
/// Indicative mid rates for display conversion; users can override in config.
/// These are maintainer-curated estimates, not live quotes.
pub fn fx_rate(from: &str, to: &str) -> Option<(i64, i64)> {
    use std::collections::HashMap;
    let mut m: HashMap<(&str, &str), (i64, i64)> = HashMap::new();
    m.insert(("USD", "USD"), (1, 1));
    m.insert(("USD", "INR"), (2319, 25)); // 92.76 (2026-12-10)
    m.insert(("USD", "EUR"), (93, 100)); // 0.93 (2026-12-10)
    m.insert(("USD", "GBP"), (31, 40)); // 0.775 (2026-12-10)
    m.insert(("INR", "USD"), (25, 2319));
    m.insert(("EUR", "USD"), (100, 93));
    m.insert(("GBP", "USD"), (40, 31));
    let f = from.to_ascii_uppercase();
    let t = to.to_ascii_uppercase();
    if f == t {
        return Some((1, 1));
    }
    m.get(&(f.as_str(), t.as_str())).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_match() {
        let c = bundled_catalogue();
        let (p, exact) = resolve_price(&c, "anthropic", "claude-sonnet-4-5").unwrap();
        assert!(exact);
        assert_eq!(p.input_per_million, 300);
    }

    #[test]
    fn dated_snapshot_family_match() {
        let c = bundled_catalogue();
        let u = TokenUsage {
            input_tokens: Some(1_000_000),
            output_tokens: Some(0),
            cache_read_tokens: None,
            cache_write_tokens: None,
            reasoning_tokens: None,
            total_tokens: None,
        };
        let out = price_with_catalogue(&c, "anthropic", "claude-sonnet-4-5-20250929", &u);
        assert_eq!(out.confidence(), "family");
        assert_eq!(out.usd_minor(), Some(300));
    }

    #[test]
    fn unknown_model_unpriced() {
        let c = bundled_catalogue();
        let u = TokenUsage {
            input_tokens: Some(10),
            output_tokens: Some(10),
            cache_read_tokens: None,
            cache_write_tokens: None,
            reasoning_tokens: None,
            total_tokens: None,
        };
        assert_eq!(
            price_with_catalogue(&c, "acme", "totally-unknown-model-9000", &u),
            PriceOutcome::Unpriced
        );
    }

    #[test]
    fn free_suffix_free() {
        let c = bundled_catalogue();
        let u = TokenUsage {
            input_tokens: Some(1000),
            output_tokens: Some(500),
            cache_read_tokens: Some(200),
            cache_write_tokens: None,
            reasoning_tokens: None,
            total_tokens: None,
        };
        let out = price_with_catalogue(&c, "opencode", "some-model-free", &u);
        assert_eq!(out.confidence(), "free");
        assert_eq!(out.usd_minor(), Some(0));
    }
}
