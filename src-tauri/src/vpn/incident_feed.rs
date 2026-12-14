use super::*;
use crate::incident::{Availability as Coverage, Category, Engine as Recorder, Source};
use serde_json::{Value, json};

#[derive(Clone)]
pub(super) struct Notice(
    pub(super) Source,
    pub(super) Category,
    pub(super) Option<u64>,
    pub(super) Value,
);

#[derive(Default)]
pub(super) struct Feed {
    previous: Option<Status>,
    traffic: Option<Instant>,
}

impl Feed {
    pub(super) fn publish(&mut self, recorder: &Recorder, snapshot: &mut Snapshot) {
        snapshot.freshness();
        recorder.observe(|batch| {
            let coverage = |stamp: &Stamp| match snapshot.availability {
                Availability::NotInstalled => Coverage::Absent,
                Availability::CliMissing | Availability::Unavailable => Coverage::Unavailable,
                Availability::Checking => Coverage::Unknown,
                Availability::Ready if stamp.error.is_some() || (stamp.stale && stamp.last_success.is_some()) => Coverage::Unavailable,
                Availability::Ready if stamp.last_success.is_some() => Coverage::Available,
                Availability::Ready => Coverage::Unknown,
            };
            let status = coverage(&snapshot.status_source);
            batch.source(Source::VpnStatus, status, json!({
                "adapter": snapshot.availability, "error": snapshot.status_source.error.or(snapshot.mcp_error),
            }));
            let mut traffic = coverage(&snapshot.traffic_source);
            if traffic == Coverage::Available && snapshot.traffic_totals.is_none() {
                traffic = Coverage::Limited;
            }
            batch.source(Source::VpnTraffic, traffic, json!(snapshot.traffic_source.error));
            for (source, stamp, journal) in [
                (Source::VpnJournal, &snapshot.connection_source, &snapshot.connection_log),
                (Source::VpnDnsJournal, &snapshot.dns_source, &snapshot.dns_log),
            ] {
                let state = match (coverage(stamp), journal.enabled, journal.uncertain) {
                    (Coverage::Available, Some(false), _) => Coverage::Disabled,
                    (Coverage::Available, _, true) => Coverage::Limited,
                    (current, _, _) => current,
                };
                batch.source(source, state, json!({"error": stamp.error, "journal": journal}));
            }
            batch.source(Source::LocalLogs, if snapshot.local_logs_readable > 0 { Coverage::Available } else { Coverage::Unavailable },
                json!({"readable": snapshot.local_logs_readable}));

            if status == Coverage::Available && let Some(next) = &snapshot.status {
                if let Some(previous) = &self.previous {
                    for (category, old, current) in [
                        (Category::VpnPhaseChanged, previous.phase, next.phase),
                        (Category::VpnHealthChanged, previous.health, next.health),
                    ] {
                        if let Some((old, current)) = old.zip(current).filter(|(old, current)| old != current) {
                            batch.row(Source::VpnStatus, category, None, json!({"before": old, "after": current}));
                        }
                    }
                }
                if self.previous.as_ref() != Some(next) {
                    batch.row(Source::VpnStatus, Category::Snapshot, None, json!({
                        "phase": next.phase, "health": next.health, "engine": next.engine,
                        "mode": next.mode, "transport": next.transport, "generation": next.generation,
                        "connectedAtMs": next.connected_at_ms, "mtu": next.mtu,
                        "tunStack": next.tun_stack, "killSwitchBlocking": next.kill_switch_blocking,
                    }));
                    self.previous = Some(next.clone());
                }
            }
            let stamp = snapshot.traffic_source.last_success;
            if traffic == Coverage::Available && stamp != self.traffic {
                batch.row(Source::VpnTraffic, Category::VpnCounters, snapshot.traffic_observed_source_ms, json!({
                    "totals": snapshot.traffic_totals, "sinceMs": snapshot.traffic_since_ms,
                    "generation": snapshot.traffic_generation, "split": snapshot.traffic_split,
                }));
                self.traffic = stamp;
            }
            if let Some(pending) = &mut snapshot.notices {
                for Notice(source, category, at, data) in pending.drain(..) {
                    if category == Category::VpnSessionChanged && !snapshot.incident_session_initialized {
                        continue;
                    }
                    batch.row(source, category, at, data);
                }
            }
            if self.previous.is_some() {
                snapshot.incident_session_initialized = true;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vpn_transition_and_sanitized_journal_evidence_use_distinct_times() {
        let engine = Recorder::new(None);
        let id = engine.start("", "", None).unwrap();
        let mut snapshot = Snapshot {
            availability: Availability::Ready,
            notices: Some(Vec::new()),
            ..Snapshot::default()
        };
        snapshot.status_source.last_success = Some(Instant::now());
        let mut tracker = Tracker::default();
        let mut feed = Feed::default();
        for (phase, health, generation) in
            [("connected", "healthy", 3), ("disconnected", "degraded", 4)]
        {
            tracker.status(
                &mut snapshot,
                project::status(&json!({
                    "phase": phase, "health": health, "generation": generation,
                    "uuid": "private-uuid", "server": "198.51.100.10"
                }))
                .unwrap(),
            );
            feed.publish(&engine, &mut snapshot);
        }
        let mut journal = project::Journal::default();
        let entry = json!({
            "enabled": true, "matched": 1, "events":[
                {"id": 99, "at": 1_797_166_960_000_u64, "route":"vpn", "error":"connection reset https://private.invalid"}
            ]
        });
        for _ in 0..2 {
            journal.ingest(&entry, false, &mut snapshot).unwrap();
            feed.publish(&engine, &mut snapshot);
        }
        engine.stop().unwrap();
        let captured = serde_json::to_value(engine.get(&id).unwrap()).unwrap();
        let rows = captured["rows"].as_array().unwrap();
        for category in [
            "vpn_session_changed",
            "vpn_phase_changed",
            "vpn_health_changed",
            "stealth_surf_event",
            "diagnostic_error",
        ] {
            assert_eq!(
                rows.iter()
                    .filter(|row| row["category"] == category)
                    .count(),
                1,
                "{category}"
            );
        }
        let diagnostic = rows
            .iter()
            .find(|row| row["category"] == "diagnostic_error")
            .unwrap();
        assert_eq!(diagnostic["sourceAtMs"], 1_797_166_960_000_u64);
        assert_ne!(diagnostic["time"]["observedAtMs"], diagnostic["sourceAtMs"]);
        let report = captured.to_string();
        assert!(!report.contains("private-"));
        assert!(!report.contains("private.invalid"));
        assert!(!report.contains("198.51.100.10"));
    }
}
