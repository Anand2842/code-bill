//! DevMeter configuration (`~/.devmeter/config.toml`).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub developer: DeveloperInfo,
    #[serde(default = "default_currency")]
    pub default_currency: String,
    #[serde(default = "default_port")]
    pub dashboard_port: u16,
    /// Pricing manifest/catalogue base URL for `pricing update`.
    #[serde(default)]
    pub pricing_url: Option<String>,
    /// FX overrides "USD_INR" -> {"num":..,"den":..}
    #[serde(default)]
    pub fx_overrides: HashMap<String, FxRate>,
    /// Per-model price overrides: model_id -> {input, output, ...} minor/1M USD.
    #[serde(default)]
    pub model_overrides: HashMap<String, ModelOverride>,
    #[serde(default = "default_true")]
    pub check_pricing_daily: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeveloperInfo {
    pub name: Option<String>,
    pub email: Option<String>,
    pub organization: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FxRate {
    pub num: i64,
    pub den: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelOverride {
    pub input_per_million: Option<i64>,
    pub output_per_million: Option<i64>,
    pub cache_read_per_million: Option<i64>,
    pub cache_write_per_million: Option<i64>,
    pub cached_input_per_million: Option<i64>,
}

fn default_currency() -> String {
    "INR".into()
}
fn default_port() -> u16 {
    4317
}
fn default_true() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self {
            developer: DeveloperInfo::default(),
            default_currency: default_currency(),
            dashboard_port: default_port(),
            pricing_url: None,
            fx_overrides: HashMap::new(),
            model_overrides: HashMap::new(),
            check_pricing_daily: true,
        }
    }
}

/// Global home: $DEVMETER_HOME or ~/.devmeter
pub fn global_dir() -> PathBuf {
    if let Ok(h) = std::env::var("DEVMETER_HOME") {
        if !h.is_empty() {
            return PathBuf::from(h);
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".devmeter")
}

impl Config {
    pub fn path() -> PathBuf {
        global_dir().join("config").join("config.toml")
    }

    pub fn load() -> Self {
        let p = Self::path();
        match std::fs::read_to_string(&p) {
            Ok(text) => toml::from_str(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let p = Self::path();
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)?;
        std::fs::write(&p, text)?;
        Ok(())
    }

    pub fn ensure_global_layout() -> anyhow::Result<()> {
        let g = global_dir();
        for sub in [
            "bin",
            "config",
            "data/backups",
            "pricing",
            "logs",
            "exports",
            "invoices",
            "runtime",
        ] {
            std::fs::create_dir_all(g.join(sub))?;
        }
        if !Self::path().exists() {
            Config::default().save()?;
        }
        Ok(())
    }

    pub fn db_path() -> PathBuf {
        global_dir().join("data").join("devmeter.db")
    }

    pub fn fx(&self, from: &str, to: &str) -> Option<(i64, i64)> {
        let key = format!("{}_{}", from.to_ascii_uppercase(), to.to_ascii_uppercase());
        if let Some(r) = self.fx_overrides.get(&key) {
            return Some((r.num, r.den));
        }
        let key2 = format!("{}_{}", to.to_ascii_uppercase(), from.to_ascii_uppercase());
        if let Some(r) = self.fx_overrides.get(&key2) {
            if r.den != 0 {
                return Some((r.den, r.num));
            }
        }
        devmeter_core::catalogue::fx_rate(from, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip() {
        let c = Config::default();
        let s = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&s).unwrap();
        assert_eq!(back.default_currency, "INR");
        assert_eq!(back.dashboard_port, 4317);
    }
}
