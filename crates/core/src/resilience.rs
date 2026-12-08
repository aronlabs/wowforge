use crate::model::ProviderKind;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const FAILURE_THRESHOLD: u32 = 3;
const DEFAULT_COOLDOWN_SECS: u64 = 120;
const MAX_RATE_LIMIT_COOLDOWN_SECS: u64 = 3600;

#[derive(Debug, Clone)]
struct BreakerEntry {
    consecutive_failures: u32,
    open_until: Option<Instant>,
    reason: Option<String>,
}

impl Default for BreakerEntry {
    fn default() -> Self {
        Self {
            consecutive_failures: 0,
            open_until: None,
            reason: None,
        }
    }
}

/// Lightweight per-provider circuit breaker + rate-limit tracker.
///
/// Prevents a downed or rate-limited upstream (e.g. GitHub 60/hr anonymous cap or a WoWI outage)
/// from stalling every single addon check for 25 seconds each.
#[derive(Debug, Default)]
pub struct ProviderHealth {
    entries: Mutex<HashMap<ProviderKind, BreakerEntry>>,
}

static GLOBAL_HEALTH: OnceLock<ProviderHealth> = OnceLock::new();

pub fn global_provider_health() -> &'static ProviderHealth {
    GLOBAL_HEALTH.get_or_init(ProviderHealth::default)
}

impl ProviderHealth {
    /// Returns `Ok(())` if requests to `provider` are currently allowed, or `Err(reason)` if the
    /// breaker is open / rate-limited.
    pub fn check_allowed(&self, provider: ProviderKind) -> Result<(), String> {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = map.get_mut(&provider) else {
            return Ok(());
        };
        if let Some(until) = entry.open_until {
            let now = Instant::now();
            if now < until {
                let secs = (until - now).as_secs().max(1);
                let reason = entry
                    .reason
                    .clone()
                    .unwrap_or_else(|| format!("{} temporarily paused", provider.label()));
                return Err(format!("{reason} (retry in {secs}s)"));
            }
            // Cooldown elapsed — close breaker (half-open trial)
            entry.open_until = None;
            entry.consecutive_failures = 0;
            entry.reason = None;
        }
        Ok(())
    }

    pub fn record_success(&self, provider: ProviderKind) {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = map.get_mut(&provider) {
            entry.consecutive_failures = 0;
            entry.open_until = None;
            entry.reason = None;
        }
    }

    /// Record a transient upstream failure (network timeout, 5xx, etc.).
    /// Callers should NOT call this for HTTP 404 (missing repo/mod).
    pub fn record_failure(&self, provider: ProviderKind, detail: impl Into<String>) {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(provider).or_default();
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        if entry.consecutive_failures >= FAILURE_THRESHOLD {
            entry.open_until = Some(Instant::now() + Duration::from_secs(DEFAULT_COOLDOWN_SECS));
            entry.reason = Some(format!(
                "{} paused after {} consecutive errors ({})",
                provider.label(),
                entry.consecutive_failures,
                detail.into()
            ));
        }
    }

    /// Immediately trip the breaker for a provider that returned a rate-limit exhaustion header.
    pub fn record_rate_limit(&self, provider: ProviderKind, reset_unix_secs: Option<u64>) {
        let wait_secs = reset_unix_secs
            .and_then(|reset| {
                let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
                reset.checked_sub(now)
            })
            .map(|s| s.clamp(15, MAX_RATE_LIMIT_COOLDOWN_SECS))
            .unwrap_or(DEFAULT_COOLDOWN_SECS);

        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(provider).or_default();
        entry.consecutive_failures = FAILURE_THRESHOLD;
        entry.open_until = Some(Instant::now() + Duration::from_secs(wait_secs));
        entry.reason = Some(format!("{} API rate limit reached", provider.label()));
    }

    /// Return active warning strings for any currently-open provider breakers.
    pub fn active_warnings(&self) -> Vec<String> {
        let now = Instant::now();
        let map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for (prov, entry) in map.iter() {
            if let Some(until) = entry.open_until {
                if now < until {
                    let secs = (until - now).as_secs().max(1);
                    let msg = entry
                        .reason
                        .clone()
                        .unwrap_or_else(|| format!("{} temporarily paused", prov.label()));
                    out.push(format!("{msg} ({secs}s remaining)"));
                }
            }
        }
        out
    }

    #[cfg(test)]
    pub fn reset(&self, provider: ProviderKind) {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        map.remove(&provider);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_after_threshold_and_closes_on_success() {
        let health = ProviderHealth::default();
        assert!(health.check_allowed(ProviderKind::WoWInterface).is_ok());

        health.record_failure(ProviderKind::WoWInterface, "timeout");
        health.record_failure(ProviderKind::WoWInterface, "timeout");
        assert!(health.check_allowed(ProviderKind::WoWInterface).is_ok());

        health.record_failure(ProviderKind::WoWInterface, "timeout");
        assert!(health.check_allowed(ProviderKind::WoWInterface).is_err());
        assert_eq!(health.active_warnings().len(), 1);

        health.record_success(ProviderKind::WoWInterface);
        assert!(health.check_allowed(ProviderKind::WoWInterface).is_ok());
        assert!(health.active_warnings().is_empty());
    }

    #[test]
    fn rate_limit_opens_immediately() {
        let health = ProviderHealth::default();
        health.record_rate_limit(ProviderKind::GitHub, None);
        let err = health.check_allowed(ProviderKind::GitHub).unwrap_err();
        assert!(err.contains("rate limit"));
    }
}
