use crate::{desktop, monitoring};
use netscope::radar::{self, Radar, Scope};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, UNIX_EPOCH},
};

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preferences {
    enabled: bool,
    scope: Scope,
}

pub(crate) struct Service {
    path: PathBuf,
    preferences: Mutex<Preferences>,
    pub(crate) radar: Arc<Radar<monitoring::State>>,
}

impl Service {
    pub(crate) fn start(directory: &Path, monitoring: &monitoring::Control) -> Self {
        let path = directory.join("radar.json");
        let preferences = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Preferences>(&bytes).ok())
            .unwrap_or_default();
        let (radar, worker) = Radar::new(monitoring.subscribe(), |state| radar::Lifecycle {
            generation: state.generation,
            paused: state.paused,
            suspended: state.suspended,
            stopped: state.stopped,
        });
        radar.configure(preferences.enabled, preferences.scope.clone());
        tauri::async_runtime::spawn(worker);
        Self {
            path,
            preferences: Mutex::new(preferences),
            radar: Arc::new(radar),
        }
    }

    fn configure(&self, next: Preferences) -> Result<(), &'static str> {
        let mut current = self
            .preferences
            .lock()
            .map_err(|_| "Radar settings unavailable.")?;
        if !next.enabled {
            // Respect a disable request even if the local preference file cannot be replaced.
            self.radar.set_enabled(false);
            current.enabled = false;
        }
        desktop::write_json(&self.path, &next).map_err(|_| "Radar settings could not be saved.")?;
        self.radar.configure(next.enabled, next.scope.clone());
        *current = next;
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct View<'a> {
    status: radar::Status,
    data: Option<&'a radar::Data>,
    received_at_ms: Option<u64>,
    age_ms: Option<u64>,
    http_fresh: Option<bool>,
    error: Option<radar::Error>,
    refreshing: bool,
    stale: bool,
}

fn milliseconds(duration: Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}

impl<'a> From<&'a radar::View> for View<'a> {
    fn from(view: &'a radar::View) -> Self {
        let observation = view.observation.as_deref();
        Self {
            status: view.status,
            data: observation.map(|item| &item.data),
            received_at_ms: observation
                .and_then(|item| item.received_at.duration_since(UNIX_EPOCH).ok())
                .map(milliseconds),
            age_ms: view.age.map(milliseconds),
            http_fresh: view.http_fresh,
            error: view.last_error,
            refreshing: view.refreshing,
            stale: view.stale,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Dashboard<'a> {
    preferences: &'a Preferences,
    analytics: View<'a>,
    network: View<'a>,
    backoff_ms: Option<u64>,
    network_pending: bool,
    refresh_pending: bool,
}

#[tauri::command]
pub(crate) fn get_radar_dashboard(
    service: tauri::State<'_, Service>,
) -> Result<serde_json::Value, &'static str> {
    let preferences = service
        .preferences
        .lock()
        .map_err(|_| "Radar settings unavailable.")?;
    let snapshot = service.radar.snapshot();
    let view = Dashboard {
        preferences: &preferences,
        analytics: (&snapshot.analytics).into(),
        network: (&snapshot.network).into(),
        backoff_ms: snapshot.backoff_remaining.map(milliseconds),
        network_pending: snapshot.network_pending,
        refresh_pending: snapshot.refresh_pending,
    };
    serde_json::to_value(view).map_err(|_| "Radar snapshot unavailable.")
}

#[tauri::command]
pub(crate) async fn set_radar_preferences(
    service: tauri::State<'_, Service>,
    preferences: Preferences,
) -> Result<(), &'static str> {
    service.configure(preferences)
}

#[tauri::command]
pub(crate) fn refresh_radar(service: tauri::State<'_, Service>) -> bool {
    service.radar.request_refresh()
}

#[tauri::command]
pub(crate) fn detect_radar_network(service: tauri::State<'_, Service>) -> bool {
    service.radar.request_network()
}

#[cfg(test)]
mod tests {
    use super::*;
    use netscope::radar::{Data, Summary};
    use serde_json::{Value, json};

    #[test]
    fn ipc_rejects_unrecognized_or_out_of_contract_filters() {
        for scope in [
            json!({"kind":"summary","window":"2h"}),
            json!({"kind":"summary","window":"1h","country":"a&b"}),
            json!({"kind":"summary","window":"24h","netType":"mobile"}),
            json!({"kind":"region","window":"24h","region":"unknown","netType":"all"}),
            json!({"kind":"isp","window":"24h","asn":0}),
            json!({"kind":"isp","window":"24h","asn":4294967296_u64}),
            json!({"kind":"network","url":"https://example.test"}),
        ] {
            assert!(
                serde_json::from_value::<Preferences>(json!({"enabled":true,"scope":scope}))
                    .is_err()
            );
        }
        let preferences: Preferences = serde_json::from_value(json!({
            "enabled":true,"scope":{"kind":"region","window":"1h","region":"zz-demo","asn":10,"netType":"fixed"}
        })).unwrap();
        assert_eq!(
            serde_json::to_value(preferences).unwrap()["scope"]["region"],
            "ZZ-DEMO"
        );
        assert!(!Preferences::default().enabled);
    }

    #[test]
    fn ipc_projects_known_metrics_nulls_and_unverified_blocks_without_raw_content() {
        let summary = serde_json::from_value::<Summary>(json!({
            "window":"1h","country_code":null,"totals":{
                "insufficient_data":false,"samples":0,"reporters":null,"success_rate":0
            },
            "dpi_profile":[{"symptom":"timeout","count":1,"share_pct":0}, {"unknown":true}],
            "network_options":{"mtu":[{"key_id":"synthetic","samples":5,"avg_loss_pct":0}],"unknown":["raw"]},
            "anomalies":[{"body":"raw"}],
            "shutdown_alert":{"body":"raw"},
            "private_field":"raw"
        })).unwrap();
        let projected = serde_json::to_value(Data::Summary(summary)).unwrap();
        let data = &projected["data"];
        assert_eq!(data["totals"]["samples"], 0);
        assert_eq!(data["totals"]["success_rate"].as_f64(), Some(0.0));
        assert_eq!(data["totals"]["reporters"], Value::Null);
        assert!(data["totals"].get("p50_latency_ms").is_none());
        assert_eq!(data["dpi_profile"]["count"], 2);
        assert_eq!(
            data["dpi_profile"]["rows"][0]["share_pct"].as_f64(),
            Some(0.0)
        );
        assert_eq!(
            data["network_options"]["groups"]["mtu"][0]["avg_loss_pct"].as_f64(),
            Some(0.0)
        );
        assert_eq!(data["anomalies"], 1);
        assert_eq!(data["shutdown_alert"], true);
        assert!(!projected.to_string().contains("raw"));
    }

    #[test]
    fn ipc_states_and_failure_do_not_return_transport_details() {
        for (status, label) in [
            (radar::Status::Disabled, "disabled"),
            (radar::Status::Insufficient, "insufficient"),
            (radar::Status::Stale, "stale"),
            (radar::Status::Paused, "paused"),
            (radar::Status::Loading, "loading"),
            (radar::Status::Unavailable, "unavailable"),
        ] {
            let view = radar::View {
                status,
                observation: None,
                age: None,
                http_fresh: None,
                refreshing: false,
                stale: status == radar::Status::Stale,
                last_error: Some(radar::Error::Http {
                    status: 429,
                    retry_after: Some(Duration::from_secs(90)),
                }),
            };
            let wire = serde_json::to_value(View::from(&view)).unwrap();
            assert_eq!(wire["status"], label);
            assert_eq!(wire["data"], Value::Null);
            assert_eq!(wire["error"], json!({"kind":"http","status":429}));
        }
    }
}
