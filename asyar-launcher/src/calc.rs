//! Calculator and currency glue: the rates cache on disk and its refresh.
//!
//! Evaluation itself lives in the `asyar-calculator` crate. Rates are
//! fetched on a background thread, never on a keystroke.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use asyar_calculator::{currency, evaluate_current, should_attempt, CalcResult, CalculatorState};

pub struct Calculator {
    pub state: Arc<CalculatorState>,
    rates_path: PathBuf,
}

impl Calculator {
    pub fn new(data_dir: &std::path::Path) -> Self {
        let rates_path = data_dir.join("rates.json");
        let state = Arc::new(CalculatorState::default());
        if let Some(cache) = currency::RatesCache::load(&rates_path) {
            *state.rates.write().unwrap() = Some(cache);
        }
        state.disk_loaded.store(true, Ordering::SeqCst);
        Self { state, rates_path }
    }

    pub fn configure(&self, currency_code: &str, number_format: &str) {
        *self.state.preferred_currency.write().unwrap() = currency_code.to_string();
        *self.state.number_format.write().unwrap() =
            asyar_calculator::locale::from_preference(number_format);
    }

    pub fn evaluate(&self, query: &str) -> Vec<CalcResult> {
        if !should_attempt(query) {
            return Vec::new();
        }
        let (rates, age) = self.state.rates_snapshot();
        let preferred = self.state.preferred_currency.read().unwrap().clone();
        evaluate_current(query, rates, age, preferred, self.state.number_format())
    }

    /// Whether `code` can be converted. Until rates have been downloaded
    /// there is nothing to check a code against, so every code passes.
    pub fn has_rate(&self, code: &str) -> bool {
        match self.state.rates.read().unwrap().as_ref() {
            Some(cache) => cache.rates.contains_key(code),
            None => true,
        }
    }

    /// The codes the downloaded rates can convert, if there are any.
    pub fn currency_codes(&self) -> Vec<String> {
        match self.state.rates.read().unwrap().as_ref() {
            Some(cache) => cache.rates.keys().cloned().collect(),
            None => Vec::new(),
        }
    }

    /// Whether a download of exchange rates is under way.
    pub fn is_fetching(&self) -> bool {
        self.state.fetching.load(Ordering::SeqCst)
    }

    /// Whether any exchange rates are loaded, fresh or not.
    pub fn has_rates(&self) -> bool {
        self.state.rates.read().unwrap().is_some()
    }

    /// Human-readable rates status for the settings view.
    pub fn rates_info(&self) -> String {
        if self.state.fetching.load(Ordering::SeqCst) {
            return "Downloading exchange rates\u{2026}".to_string();
        }
        match self.state.rates.read().unwrap().as_ref() {
            Some(cache) => format!(
                "{} currencies, fetched {}",
                cache.rates.len(),
                cache.age_human(SystemTime::now())
            ),
            None => "No exchange rates yet".to_string(),
        }
    }

    /// Starts a background download when the cache is missing or stale (or `force`).
    /// `done` runs on the worker thread afterwards.
    pub fn refresh_in_background(
        &self,
        force: bool,
        done: impl FnOnce(Result<(), String>) + Send + 'static,
    ) {
        let stale = currency::is_rates_stale(&self.state, SystemTime::now());
        if !(stale || force) || self.state.fetching.swap(true, Ordering::SeqCst) {
            return;
        }
        let state = Arc::clone(&self.state);
        let path = self.rates_path.clone();
        let spawned = std::thread::Builder::new()
            .name("rates".into())
            .spawn(move || {
                let result = fetch_rates().map(|rates| {
                    let cache = currency::RatesCache::new(rates, SystemTime::now());
                    if let Err(e) = cache.save(&path) {
                        log::warn!("could not save exchange rates: {e}");
                    }
                    *state.rates.write().unwrap() = Some(cache);
                });
                if let Err(e) = &result {
                    log::warn!("exchange rate refresh failed: {e}");
                }
                state.fetching.store(false, Ordering::SeqCst);
                done(result);
            });
        if spawned.is_err() {
            self.state.fetching.store(false, Ordering::SeqCst);
        }
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                // Trust the Windows certificate store, like every other app on the machine.
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        // CoinGecko refuses requests without a descriptive User-Agent.
        .user_agent(concat!("AsyarLight/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent()
}

fn get_json(agent: &ureq::Agent, url: &str) -> Result<serde_json::Value, String> {
    let text = agent
        .get(url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// Downloads fiat rates, then crypto prices on a best-effort basis.
pub fn fetch_rates() -> Result<std::collections::HashMap<String, f64>, String> {
    let agent = agent();
    let mut rates = currency::parse_fiat_rates(&get_json(&agent, currency::RATES_URL)?)?;
    if let Ok(crypto) = get_json(&agent, &currency::crypto_prices_url()) {
        currency::merge_crypto_rates(&mut rates, &crypto);
    }
    Ok(rates)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("asyar-light-calc-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn math_works_without_rates_and_app_names_are_skipped() {
        let dir = temp_dir("math");
        let calc = Calculator::new(&dir);
        assert_eq!(calc.evaluate("3*4")[0].value, "12");
        assert!(calc.evaluate("chrome").is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn currency_converts_with_cached_rates() {
        let dir = temp_dir("fx");
        let mut rates = std::collections::HashMap::new();
        rates.insert("USD".to_string(), 1.0);
        rates.insert("EUR".to_string(), 0.5);
        currency::RatesCache::new(rates, SystemTime::now())
            .save(&dir.join("rates.json"))
            .unwrap();
        let calc = Calculator::new(&dir);
        calc.configure("USD", "auto");
        let results = calc.evaluate("10 usd to eur");
        assert!(results.iter().any(|r| r.value.contains('5')), "{results:?}");
        assert!(calc.rates_info().starts_with("2 currencies"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Every example in the README must produce an answer.
    #[test]
    fn readme_examples_all_answer() {
        let dir = temp_dir("readme");
        let mut rates = std::collections::HashMap::new();
        for (code, rate) in [
            ("USD", 1.0),
            ("EUR", 0.92),
            ("GBP", 0.79),
            ("BTC", 0.000017),
        ] {
            rates.insert(code.to_string(), rate);
        }
        currency::RatesCache::new(rates, SystemTime::now())
            .save(&dir.join("rates.json"))
            .unwrap();
        let calc = Calculator::new(&dir);
        calc.configure("USD", "auto");
        for query in [
            "3+4*12",
            "15% of 80",
            "sqrt 2",
            "5 ft to cm",
            "time in tokyo",
            "days until christmas",
            "120 usd to eur",
            "50 gbp",
            "0.1 btc to usd",
        ] {
            assert!(!calc.evaluate(query).is_empty(), "no answer for {query:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "hits the live exchange-rate services"]
    fn live_fetch_includes_fiat_and_crypto() {
        let rates = fetch_rates().expect("fetch");
        assert!(rates.contains_key("EUR"));
        assert!(rates.contains_key("BTC"), "crypto prices missing");
    }
}
