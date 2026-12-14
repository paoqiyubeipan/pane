use super::{http, stored_api_key, Metric, Snapshot};
use serde_json::Value;

const ID: &str = "deepseek";
const NAME: &str = "DeepSeek";

pub async fn snapshot() -> Snapshot {
    match fetch().await {
        Ok(s) => s,
        Err(e) => Snapshot::error(ID, NAME, e),
    }
}

async fn fetch() -> Result<Snapshot, String> {
    let Some(key) = stored_api_key("deepseek", &["DEEPSEEK_API_KEY"]) else {
        return Ok(keyless_snapshot());
    };

    let resp = http()
        .get("https://api.deepseek.com/user/balance")
        .bearer_auth(&key)
        .send()
        .await
        .map_err(|e| format!("balance request: {e}"))?;
    if resp.status().as_u16() == 401 {
        return Err("key was rejected — paste a fresh key in Settings (gear icon)".into());
    }
    if !resp.status().is_success() {
        return Err(format!("balance endpoint: HTTP {}", resp.status()));
    }
    let doc: Value = resp.json().await.map_err(|e| format!("balance parse: {e}"))?;

    // balance_infos rows carry stringified decimals per currency (CNY/USD).
    let wallets: Vec<(String, f64)> = doc
        .get("balance_infos")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|row| {
            let currency = row.get("currency").and_then(Value::as_str).unwrap_or("?");
            let total = row
                .get("total_balance")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0);
            (currency.to_string(), total)
        })
        .collect();
    if wallets.is_empty() {
        return Err("no balance info in response".into());
    }

    let mut metrics = Vec::new();
    if let Some(meter) = wallet_meter_in(&super::config_dir(), ID, &wallets) {
        metrics.push(meter);
    }
    for (currency, total) in &wallets {
        let sign = sign_for(currency);
        metrics.push(Metric::text(&format!("Balance ({currency})"), format!("{sign}{total:.2}")));
    }

    let available = doc.get("is_available").and_then(Value::as_bool).unwrap_or(true);
    let plan = Some(if available { "Pay as you go" } else { "Out of credit" }.to_string());
    Ok(Snapshot::ok(ID, NAME, plan, metrics))
}

fn sign_for(currency: &str) -> &'static str {
    if currency == "CNY" {
        "¥"
    } else {
        "$"
    }
}

/// One "Credits used" bar (and the low-credit alerts) for the currency
/// that actually holds money. An account can list a drained USD row ahead
/// of a funded CNY one; metering the first row would show a full bar while
/// yuan are still left. The largest balance wins, ties keep the API's
/// order. When every row is empty, the currency the bar last tracked is
/// the one that answers (others return None without touching the
/// baseline), so it still reads 100% used rather than vanishing.
fn wallet_meter_in(
    dir: &std::path::Path,
    provider: &str,
    wallets: &[(String, f64)],
) -> Option<Metric> {
    let mut ranked: Vec<&(String, f64)> = wallets.iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked.into_iter().find_map(|(currency, total)| {
        super::credit_meter_for_currency_in(dir, provider, currency, sign_for(currency), *total)
    })
}

/// No platform key: a machine running the DeepSeek Harness desktop app
/// still earns an ok card — its local sessions feed the spend section —
/// otherwise the usual paste-a-key hint.
fn keyless_snapshot() -> Snapshot {
    if super::dsh::sessions_present() {
        return Snapshot::ok(ID, NAME, Some("Harness".into()), vec![]);
    }
    Snapshot::no_credentials(ID, NAME, "Paste a DeepSeek API key in Settings (gear icon).")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pane-deepseek-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn wallets(rows: &[(&str, f64)]) -> Vec<(String, f64)> {
        rows.iter().map(|(c, t)| (c.to_string(), *t)).collect()
    }

    /// Own provider id per test: the baseline generation map is global
    /// and other tests bump "deepseek" while they run.
    fn meter(dir: &std::path::Path, id: &str, rows: &[(&str, f64)]) -> Option<Metric> {
        wallet_meter_in(dir, id, &wallets(rows))
    }

    /// The reported bug: a drained USD row listed ahead of a funded CNY
    /// row, plus a currency-less legacy high-water of 0.96. The bar must
    /// follow the yuan that are left, not show $0.00 of $0.96 (100%).
    #[test]
    fn bar_follows_the_funded_currency_not_the_first_row() {
        let dir = fixture("funded");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("credit_baselines.json"),
            r#"{"deepseek-test-funded": 0.96}"#,
        )
        .unwrap();
        let m = meter(&dir, "deepseek-test-funded", &[("USD", 0.0), ("CNY", 0.80)]).unwrap();
        assert_eq!(m.used_percent, Some(0.0));
        assert_eq!(m.detail.as_deref(), Some("¥0.80 of ¥0.80 left"));

        let m = meter(&dir, "deepseek-test-funded", &[("USD", 0.0), ("CNY", 0.20)]).unwrap();
        assert!((m.used_percent.unwrap() - 75.0).abs() < 1e-9);
        assert_eq!(m.detail.as_deref(), Some("¥0.20 of ¥0.80 left"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Money moving from one currency to the other starts a fresh
    /// baseline instead of measuring dollars against a yuan pot.
    #[test]
    fn switching_currency_resets_the_high_water_mark() {
        let dir = fixture("switch");
        std::fs::create_dir_all(&dir).unwrap();
        meter(&dir, "deepseek-test-switch", &[("CNY", 10.0)]).unwrap();
        let m = meter(&dir, "deepseek-test-switch", &[("CNY", 0.0), ("USD", 5.0)]).unwrap();
        assert_eq!(m.used_percent, Some(0.0));
        assert_eq!(m.detail.as_deref(), Some("$5.00 of $5.00 left"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every row empty: the currency the bar was tracking still answers
    /// with 100% used (so "Almost Out" stays true), whatever row comes
    /// first, and the other currency doesn't wipe its baseline.
    #[test]
    fn empty_wallet_keeps_the_tracked_currency_at_full() {
        let dir = fixture("empty");
        std::fs::create_dir_all(&dir).unwrap();
        meter(&dir, "deepseek-test-empty", &[("USD", 0.0), ("CNY", 10.0)]).unwrap();
        let m = meter(&dir, "deepseek-test-empty", &[("USD", 0.0), ("CNY", 0.0)]).unwrap();
        assert_eq!(m.used_percent, Some(100.0));
        assert_eq!(m.detail.as_deref(), Some("¥0.00 of ¥10.00 left"));
        // A top-up afterwards still meters against the remembered pot.
        let m = meter(&dir, "deepseek-test-empty", &[("USD", 0.0), ("CNY", 5.0)]).unwrap();
        assert_eq!(m.detail.as_deref(), Some("¥5.00 of ¥10.00 left"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The keyless branch: Harness sessions on disk → ok "Harness" card;
    /// nothing → the paste-a-key hint. DSH_HOME isolates both cases from
    /// the real home dir.
    #[test]
    fn keyless_card_follows_harness_sessions() {
        let _g = crate::providers::dsh::tests::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let prev = std::env::var("DSH_HOME").ok();
        let dir = fixture("keyless");
        std::env::set_var("DSH_HOME", &dir);

        let s = keyless_snapshot();
        assert_eq!(s.status, "no_credentials");

        let sess = dir.join("sessions").join("proj").join("session-abc");
        std::fs::create_dir_all(&sess).unwrap();
        std::fs::write(sess.join("session.v4.jsonl.zstd"), b"x").unwrap();
        let s = keyless_snapshot();
        assert_eq!(s.status, "ok");
        assert_eq!(s.plan.as_deref(), Some("Harness"));

        match prev {
            Some(v) => std::env::set_var("DSH_HOME", v),
            None => std::env::remove_var("DSH_HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
