//! Exchange-rate cache: response parsing, disk persistence, TTL policy,
//! and the fend-core exchange-rate handler.
//!
//! Rates are USD-based, matching fend's expectation that the handler
//! returns "how many units of `currency` per one base unit".

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::CalculatorState;

/// USD-based fiat rates endpoint. The host app performs the HTTP request.
pub const RATES_URL: &str = "https://api.exchangerate-api.com/v4/latest/USD";
pub const DEFAULT_TTL_HOURS: f64 = 6.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RatesCache {
    /// Snapshots share this map even after a refresh replaces the cache.
    pub rates: Arc<HashMap<String, f64>>,
    pub fetched_at_epoch_secs: u64,
}

impl RatesCache {
    pub fn new(rates: HashMap<String, f64>, now: SystemTime) -> Self {
        Self {
            rates: Arc::new(rates),
            fetched_at_epoch_secs: now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
        }
    }

    /// Age of the cache in seconds at `now`.
    pub fn age_secs(&self, now: SystemTime) -> u64 {
        let now_secs = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        now_secs.saturating_sub(self.fetched_at_epoch_secs)
    }

    /// Whether the cache is older than `ttl_hours`.
    pub fn is_stale(&self, ttl_hours: f64, now: SystemTime) -> bool {
        self.age_secs(now) as f64 > ttl_hours * 3600.0
    }

    /// When the rates were fetched, as a phrase that completes "updated …":
    /// `"just now"`, `"3 min ago"`, `"2 hours ago"`, `"1 day ago"`.
    pub fn age_human(&self, now: SystemTime) -> String {
        let secs = self.age_secs(now);
        if secs < 60 {
            "just now".to_string()
        } else if secs < 3600 {
            format!("{} min ago", secs / 60)
        } else if secs < 86400 {
            ago(secs / 3600, "hour")
        } else {
            ago(secs / 86400, "day")
        }
    }

    pub fn load(path: &Path) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_vec(self)?)
    }
}

/// fend-core exchange rate handler backed by a rates snapshot.
pub struct FendRates(pub Arc<HashMap<String, f64>>);

impl FendRates {
    /// Units of `currency` per one USD (the base). Errors on unknown codes.
    pub fn rate_for(&self, currency: &str) -> Result<f64, String> {
        self.0
            .get(&currency.to_ascii_uppercase())
            .copied()
            .filter(|r| *r > 0.0)
            .ok_or_else(|| format!("no exchange rate for {currency}"))
    }
}

impl fend_core::ExchangeRateFnV2 for FendRates {
    fn relative_to_base_currency(
        &self,
        currency: &str,
        _options: &fend_core::ExchangeRateFnV2Options,
    ) -> Result<f64, Box<dyn std::error::Error + Send + Sync + 'static>> {
        self.rate_for(currency).map_err(|e| e.into())
    }
}

/// Helper to check if rates in state are currently stale or absent.
pub fn is_rates_stale(state: &CalculatorState, now: SystemTime) -> bool {
    let ttl = {
        let ttl = *state.ttl_hours.read().unwrap();
        if ttl <= 0.0 {
            DEFAULT_TTL_HOURS
        } else {
            ttl
        }
    };
    state
        .rates
        .read()
        .unwrap()
        .as_ref()
        .is_none_or(|c| c.is_stale(ttl, now))
}

/// CoinGecko ids and the currency codes they map to.
const CRYPTO_IDS: &[(&str, &str)] = &[
    ("bitcoin", "BTC"),
    ("ethereum", "ETH"),
    ("binancecoin", "BNB"),
    ("solana", "SOL"),
    ("ripple", "XRP"),
    ("cardano", "ADA"),
    ("dogecoin", "DOGE"),
    ("litecoin", "LTC"),
    ("polkadot", "DOT"),
    ("tron", "TRX"),
    ("chainlink", "LINK"),
    ("bitcoin-cash", "BCH"),
    ("stellar", "XLM"),
    ("tether", "USDT"),
    ("usd-coin", "USDC"),
];

/// Merge a CoinGecko `simple/price` response into a USD-based rates map,
/// storing "units of coin per one USD" like every fiat entry.
pub fn merge_crypto_rates(rates: &mut HashMap<String, f64>, body: &serde_json::Value) {
    for (id, code) in CRYPTO_IDS {
        let price = body
            .get(*id)
            .and_then(|v| v.get("usd"))
            .and_then(|v| v.as_f64());
        if let Some(price) = price {
            if price > 0.0 {
                rates.insert((*code).to_string(), 1.0 / price);
            }
        }
    }
}

/// CoinGecko `simple/price` URL for every supported coin, priced in USD.
pub fn crypto_prices_url() -> String {
    let ids: Vec<&str> = CRYPTO_IDS.iter().map(|(id, _)| *id).collect();
    format!(
        "https://api.coingecko.com/api/v3/simple/price?ids={}&vs_currencies=usd",
        ids.join(",")
    )
}

/// Parse the [`RATES_URL`] response into a USD-based rates map.
///
/// The calculator crate stays network-free: the host fetches both URLs,
/// passes the fiat body here and merges crypto with [`merge_crypto_rates`].
pub fn parse_fiat_rates(body: &serde_json::Value) -> Result<HashMap<String, f64>, String> {
    let rates = body
        .get("rates")
        .and_then(|r| r.as_object())
        .ok_or("malformed rates response")?;
    let map: HashMap<String, f64> = rates
        .iter()
        .filter_map(|(k, v)| v.as_f64().map(|f| (k.to_ascii_uppercase(), f)))
        .collect();
    if map.is_empty() {
        return Err("empty rates response".to_string());
    }
    Ok(map)
}

/// `1 hour ago`, `5 hours ago`.
fn ago(count: u64, unit: &str) -> String {
    if count == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{count} {unit}s ago")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn sample_rates() -> HashMap<String, f64> {
        let mut m = HashMap::new();
        m.insert("USD".to_string(), 1.0);
        m.insert("EUR".to_string(), 0.9);
        m.insert("IQD".to_string(), 1310.0);
        m
    }

    #[test]
    fn parse_fiat_rates_uppercases_and_rejects_empty() {
        let body = serde_json::json!({"rates": {"usd": 1.0, "eur": 0.9}});
        let rates = parse_fiat_rates(&body).unwrap();
        assert_eq!(rates.get("EUR"), Some(&0.9));
        assert!(parse_fiat_rates(&serde_json::json!({"rates": {}})).is_err());
        assert!(parse_fiat_rates(&serde_json::json!({})).is_err());
    }

    #[test]
    fn crypto_url_lists_every_coin() {
        let url = crypto_prices_url();
        assert!(url.contains("bitcoin") && url.contains("usd-coin"));
    }

    #[test]
    fn cache_age_and_staleness() {
        let t0 = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let cache = RatesCache::new(sample_rates(), t0);
        assert_eq!(cache.age_secs(t0), 0);
        assert!(!cache.is_stale(6.0, t0 + Duration::from_secs(5 * 3600)));
        assert!(cache.is_stale(6.0, t0 + Duration::from_secs(7 * 3600)));
    }

    #[test]
    fn age_human_formats() {
        let t0 = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let cache = RatesCache::new(sample_rates(), t0);
        assert_eq!(cache.age_human(t0 + Duration::from_secs(20)), "just now");
        assert_eq!(cache.age_human(t0 + Duration::from_secs(180)), "3 min ago");
        assert_eq!(
            cache.age_human(t0 + Duration::from_secs(3600)),
            "1 hour ago"
        );
        assert_eq!(
            cache.age_human(t0 + Duration::from_secs(5 * 3600)),
            "5 hours ago"
        );
        assert_eq!(
            cache.age_human(t0 + Duration::from_secs(26 * 3600)),
            "1 day ago"
        );
        assert_eq!(
            cache.age_human(t0 + Duration::from_secs(3 * 86400)),
            "3 days ago"
        );
    }

    #[test]
    fn save_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("rates.json");
        let t0 = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let cache = RatesCache::new(sample_rates(), t0);
        cache.save(&path).unwrap();
        let loaded = RatesCache::load(&path).unwrap();
        assert_eq!(loaded.fetched_at_epoch_secs, cache.fetched_at_epoch_secs);
        assert_eq!(loaded.rates.get("IQD"), Some(&1310.0));
    }

    #[test]
    fn existing_rates_json_loads_and_saves_with_the_same_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rates.json");
        let json = serde_json::json!({
            "rates": {"USD": 1.0, "EUR": 0.9},
            "fetched_at_epoch_secs": 1_000_000
        });
        std::fs::write(&path, json.to_string()).unwrap();
        let cache = RatesCache::load(&path).unwrap();
        assert_eq!(cache.rates["EUR"], 0.9);
        cache.save(&path).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(saved, json);
    }

    #[test]
    fn snapshots_share_stale_rates_and_survive_refresh() {
        let state = CalculatorState::default();
        let now = SystemTime::now();
        let stale = RatesCache::new(sample_rates(), now - Duration::from_secs(7 * 3600));
        *state.rates.write().unwrap() = Some(stale);
        assert!(is_rates_stale(&state, now));
        let (rates, age) = state.rates_snapshot();
        let old = rates.unwrap();
        assert_eq!(age.as_deref(), Some("7 hours ago"));
        assert!(Arc::ptr_eq(&old, &state.rates_snapshot().0.unwrap()));

        let mut updated = sample_rates();
        updated.insert("EUR".to_string(), 0.95);
        *state.rates.write().unwrap() = Some(RatesCache::new(updated, now));
        assert!(!is_rates_stale(&state, now));
        let (rates, age) = state.rates_snapshot();
        let new = rates.unwrap();
        assert_eq!(age.as_deref(), Some("just now"));
        assert!(!Arc::ptr_eq(&old, &new));
        assert_eq!(new["EUR"], 0.95);
        assert_eq!(old["EUR"], 0.9);
    }

    #[test]
    fn load_missing_or_corrupt_returns_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(RatesCache::load(&dir.path().join("nope.json")).is_none());
        let bad = dir.path().join("bad.json");
        std::fs::write(&bad, "not json").unwrap();
        assert!(RatesCache::load(&bad).is_none());
    }

    #[test]
    fn crypto_rates_merge_as_units_per_usd() {
        let mut rates = sample_rates();
        let body: serde_json::Value = serde_json::from_str(
            r#"{"bitcoin":{"usd":80000.0},"ethereum":{"usd":2500.0},"junk":{"usd":0.0}}"#,
        )
        .unwrap();
        merge_crypto_rates(&mut rates, &body);
        assert!((rates["BTC"] - 1.0 / 80000.0).abs() < 1e-12);
        assert!((rates["ETH"] - 1.0 / 2500.0).abs() < 1e-12);
        // Fiat entries untouched, zero/unknown prices skipped.
        assert_eq!(rates["IQD"], 1310.0);
        assert!(!rates.contains_key("JUNK"));
    }

    #[test]
    fn fend_handler_returns_units_per_usd() {
        let handler = FendRates(Arc::new(sample_rates()));
        assert_eq!(handler.rate_for("IQD").unwrap(), 1310.0);
        assert_eq!(handler.rate_for("USD").unwrap(), 1.0);
        assert!(handler.rate_for("XXX_UNKNOWN").is_err());
    }
}
