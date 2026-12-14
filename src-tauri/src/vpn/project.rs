use super::*;
use serde_json::Value;
use std::collections::HashSet;

const JOURNAL_LIMIT: usize = 300;
const DEDUP_LIMIT: usize = 2400;

fn known(value: &Value, allowed: &[&'static str]) -> Option<&'static str> {
    let value = value.as_str()?;
    allowed
        .iter()
        .copied()
        .find(|entry| value.eq_ignore_ascii_case(entry))
}

fn version(value: &Value) -> Option<String> {
    let value = value.as_str()?;
    let parts: Vec<_> = value.split('.').take(4).collect();
    // Four numeric components could also encode an IPv4 address.
    ((2..=3).contains(&parts.len())
        && parts.iter().all(|part| {
            !part.is_empty() && part.len() <= 5 && part.bytes().all(|byte| byte.is_ascii_digit())
        }))
    .then(|| value.to_owned())
}

fn epoch_ms(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .filter(|value| (946_684_800_000..4_102_444_800_000).contains(value))
}

fn mtu(value: &Value) -> Option<u16> {
    u16::try_from(value.as_u64()?)
        .ok()
        .filter(|value| *value >= 576)
}

fn stack(value: &Value) -> Option<&'static str> {
    known(value, &["system", "mixed", "gvisor"])
}

pub(super) fn status(value: &Value) -> Result<Status, Error> {
    let status = Status {
        phase: known(
            &value["phase"],
            &[
                "connected",
                "disconnected",
                "connecting",
                "disconnecting",
                "reconnecting",
                "idle",
                "paused",
                "error",
                "failed",
                "stopped",
            ],
        ),
        health: known(
            &value["health"],
            &[
                "ok", "healthy", "degraded", "unknown", "error", "failed", "checking", "offline",
            ],
        ),
        generation: value["generation"].as_u64().map(|v| v.to_string()),
        connected_at_ms: epoch_ms(&value["connectedAt"]),
        engine: known(&value["engine"], &["ferrum", "xray", "sing-box", "mihomo"]),
        client_version: version(&value["appVersion"]),
        engine_version: version(&value["engineVersion"]),
        mode: known(&value["mode"], &["tun", "proxy", "proxy_only"]),
        // A configured profile or Multi Mode preference is insufficient evidence.
        transport: known(
            &value["activeTransport"],
            &["tcp", "grpc", "xhttp", "quic", "ws", "httpupgrade"],
        ),
        mtu: mtu(&value["activeMtu"]),
        tun_stack: stack(&value["activeTunStack"]),
        kill_switch_blocking: value["killSwitchBlocking"].as_bool(),
    };
    if !value.get("phase").is_some_and(Value::is_string) && status.generation.is_none() {
        return Err(Error::Schema);
    }
    Ok(status)
}

pub(super) fn settings(value: &Value) -> Result<Settings, Error> {
    let config = value
        .get("settings")
        .filter(|item| item.is_object())
        .ok_or(Error::Schema)?;
    Ok(Settings {
        mtu: mtu(&config["tun_mtu"]),
        mtu_auto: config["tun_mtu_auto"].as_bool(),
        tun_stack: stack(&config["tun_stack"]),
        kill_switch: config["kill_switch"].as_bool(),
    })
}

pub(super) struct Traffic {
    pub(super) generation: Option<String>,
    pub(super) now_ms: Option<u64>,
    pub(super) since_ms: Option<u64>,
    pub(super) split: Option<bool>,
    pub(super) totals: Counters,
    pub(super) samples: Vec<TrafficPoint>,
}

impl Counters {
    fn from_vendor(v: &Value) -> Self {
        Self {
            up: v["up"].as_u64(),
            down: v["down"].as_u64(),
            direct_up: v["directUp"].as_u64(),
            direct_down: v["directDown"].as_u64(),
        }
    }

    pub(super) fn decreased(self, old: Self) -> bool {
        self.values()
            .into_iter()
            .zip(old.values())
            .any(|(new, old)| new.zip(old).is_some_and(|(new, old)| new < old))
    }

    fn values(self) -> [Option<u64>; 4] {
        [self.up, self.down, self.direct_up, self.direct_down]
    }
}

pub(super) fn traffic(value: &Value) -> Result<Option<Traffic>, Error> {
    let state = value["state"].as_str().ok_or(Error::Schema)?;
    if state != "ok" {
        return Ok(None);
    }
    let times = epoch_ms(&value["now"]).zip(epoch_ms(&value["since"]));
    let split = value["split"].as_bool();
    let mask_direct = |mut counters: Counters| {
        if split != Some(true) {
            counters.direct_up = None;
            counters.direct_down = None;
        }
        counters
    };
    let mut samples = Vec::new();
    if let (Some((now, since)), Some(items)) = (times, value["samples"].as_array()) {
        samples.extend(items.iter().rev().take(240).filter_map(|row| {
            let time = epoch_ms(&row["t"])?;
            (time <= now && time >= since && now - time <= 120_000).then(|| TrafficPoint {
                at_ms: time,
                values: mask_direct(Counters::from_vendor(row)),
            })
        }));
        samples.sort_by_key(|row| row.at_ms);
        samples.dedup_by_key(|row| row.at_ms);
    }
    Ok(Some(Traffic {
        generation: value["generation"].as_u64().map(|v| v.to_string()),
        now_ms: epoch_ms(&value["now"]),
        since_ms: times.map(|(_, since)| since),
        split,
        totals: mask_direct(Counters::from_vendor(&value["totals"])),
        samples,
    }))
}

#[derive(Default)]
pub(super) struct Journal {
    seen: HashSet<(bool, u64, u64)>,
    keys: VecDeque<(bool, u64, u64)>,
}

impl Journal {
    pub(super) fn ingest(
        &mut self,
        value: &Value,
        dns: bool,
        snapshot: &mut Snapshot,
    ) -> Result<(), Error> {
        let rows = value["events"].as_array().ok_or(Error::Schema)?;
        let matched = value["matched"].as_u64();
        let mut uncertain =
            matched.is_none_or(|count| count > rows.len() as u64) || rows.len() >= JOURNAL_LIMIT;
        let mut rows = rows
            .iter()
            .filter_map(|row| {
                let (Some(id), Some(at_ms)) = (row["id"].as_u64(), epoch_ms(&row["at"])) else {
                    // Without a key the row cannot be separated reliably from repeated polls.
                    uncertain = true;
                    return None;
                };
                let route = known(&row["route"], &["vpn", "direct", "block", "dns"]);
                let engine = known(&row["core"], &["ferrum", "xray", "sing-box", "mihomo"]);
                let error = row["error"]
                    .as_str()
                    .filter(|text| !text.trim().is_empty())
                    .map(|text| logs::classify(text.as_bytes()).unwrap_or(DiagnosticKind::Unknown));
                Some((
                    (dns, id, at_ms),
                    RouteEntry {
                        at_ms,
                        route,
                        engine,
                        error,
                    },
                ))
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|(_, row)| row.at_ms);
        let stats = if dns {
            &mut snapshot.dns_log
        } else {
            &mut snapshot.connection_log
        };
        *stats = JournalStatus {
            enabled: value["enabled"].as_bool(),
            received: rows.len(),
            matched,
            uncertain,
        };
        for (key, row) in rows.into_iter().rev().take(JOURNAL_LIMIT).rev() {
            if snapshot
                .resumed_at_ms
                .is_some_and(|resumed| row.at_ms < resumed)
            {
                continue;
            }
            if !self.seen.insert(key) {
                continue;
            }
            self.keys.push_back(key);
            if self.keys.len() > DEDUP_LIMIT
                && let Some(expired) = self.keys.pop_front()
            {
                self.seen.remove(&expired);
            }
            if let Some(kind) = row.error {
                snapshot.diagnostic(DiagnosticSource::VendorJournal, kind, row.at_ms);
            }
            if let Some(pending) = &mut snapshot.notices {
                let source = if dns {
                    IncidentSource::VpnDnsJournal
                } else {
                    IncidentSource::VpnJournal
                };
                pending.push(incident_feed::Notice(
                    source,
                    Category::StealthSurfEvent,
                    Some(row.at_ms),
                    json!({"route": row.route, "engine": row.engine, "error": row.error}),
                ));
                if let Some(kind) = row.error {
                    pending.push(incident_feed::Notice(
                        source,
                        Category::DiagnosticError,
                        Some(row.at_ms),
                        json!({"kind": kind}),
                    ));
                }
            }
            snapshot.routes.push(row);
        }
        snapshot.routes.sort_by_key(|row| row.at_ms);
        let excess = snapshot.routes.len().saturating_sub(JOURNAL_LIMIT);
        snapshot.routes.drain(..excess);
        Ok(())
    }
}
