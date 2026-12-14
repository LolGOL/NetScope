use super::*;
use crate::incident::{Availability, Category, Engine, Source as Origin};
use serde_json::json;
use std::collections::BTreeSet;

const MAX_INTERFACES: usize = 128;
const MAX_ALIASES: usize = 512;

#[derive(Default)]
pub(super) struct Feed {
    aliases: BTreeMap<String, u32>,
    interface_gap: bool,
    topology_revision: [u64; 2],
}

impl Feed {
    pub(super) fn interfaces(
        &mut self,
        engine: &Engine,
        previous: &Source<Vec<Interface>>,
        current: &Source<Vec<Interface>>,
        sample: &Sample,
    ) {
        engine.observe(|batch| {
            if let Some(error) = current.error {
                batch.source(Origin::Interfaces, Availability::Unavailable, json!(error));
                batch.interfaces(Vec::new());
                if !self.interface_gap {
                    batch.row(
                        Origin::Interfaces,
                        Category::MeasurementGap,
                        None,
                        json!({"reason": "poll_failed"}),
                    );
                }
                self.interface_gap = true;
                return;
            }
            batch.source(
                Origin::Interfaces,
                Availability::Available,
                serde_json::Value::Null,
            );
            batch.system_sample();
            let rows = current.data.as_deref().unwrap_or_default();
            let previous_rows = previous.data.as_deref().unwrap_or_default();
            let before: BTreeMap<_, _> = previous_rows.iter().map(|row| (&row.id, row)).collect();
            let after: BTreeMap<_, _> = rows.iter().map(|row| (&row.id, row)).collect();
            let long_gap = sample
                .interval_ms
                .is_some_and(|interval| interval > milliseconds(MAX_RATE_INTERVAL));
            if long_gap && !self.interface_gap {
                batch.row(
                    Origin::Interfaces,
                    Category::MeasurementGap,
                    None,
                    json!({"intervalMs": sample.interval_ms}),
                );
            }
            self.interface_gap = long_gap;
            let mut states = BTreeMap::new();
            let mut ids = Vec::new();
            if after.len() > MAX_INTERFACES {
                batch.limited();
            }
            let mut candidates = rows.iter().collect::<Vec<_>>();
            candidates.sort_unstable_by_key(|row| {
                let priority = match (row.status, row.kind) {
                    ("up", "hardware") => 0,
                    ("up", _) => 1,
                    ("not present" | "down" | "lower layer down", _) => 3,
                    _ => 2,
                };
                (priority, row.index, row.id.as_str())
            });
            for row in candidates.into_iter().take(MAX_INTERFACES) {
                let id = &row.id;
                let next = self.aliases.len() as u32 + 1;
                let alias = match self.aliases.get(id) {
                    Some(&alias) => alias,
                    None if next as usize <= MAX_ALIASES => {
                        self.aliases.insert(id.clone(), next);
                        next
                    }
                    None => {
                        batch.limited();
                        continue;
                    }
                };
                ids.push(alias);
                states.insert(alias, json!({"state": row.status, "kind": row.kind}));
                match before.get(id) {
                    Some(old) if old.status != row.status => batch.row(
                        Origin::Interfaces,
                        Category::InterfaceStateChanged,
                        None,
                        json!({"interface": alias, "before": old.status, "after": row.status}),
                    ),
                    None if previous.data.is_some() => batch.row(
                        Origin::Interfaces,
                        Category::InterfaceAdded,
                        None,
                        json!({"interface": alias, "state": row.status}),
                    ),
                    _ => {}
                }
                if let Some(old) = before.get(id).filter(|_| {
                    previous.error.is_none() && sample.interval_ms.is_some() && !long_gap
                }) && (decreased(&row.receive, &old.receive)
                    || decreased(&row.transmit, &old.transmit))
                {
                    batch.row(
                        Origin::Interfaces,
                        Category::CounterReset,
                        None,
                        json!({"interface": alias}),
                    );
                }
                batch.row(Origin::Interfaces, Category::InterfaceMeasurement, None, json!({
                    "interface": alias, "intervalMs": sample.interval_ms,
                    "receive": row.receive, "transmit": row.transmit, "rates": sample.rates.get(id),
                }));
            }
            for (id, row) in before {
                if !after.contains_key(id)
                    && let Some(alias) = self.aliases.get(id)
                {
                    batch.row(
                        Origin::Interfaces,
                        Category::InterfaceRemoved,
                        None,
                        json!({"interface": alias, "state": row.status}),
                    );
                }
            }
            batch.interfaces(ids);
            batch.row(Origin::Interfaces, Category::Snapshot, None, json!(states));
        });
    }

    pub(super) fn adapters(
        &mut self,
        engine: &Engine,
        previous: Option<&[Adapter]>,
        result: &Result<Vec<Adapter>, SourceError>,
    ) {
        self.topology(
            engine,
            (Origin::Dns, Category::DnsConfigurationChanged, 0),
            previous,
            result,
            dns_set,
        );
    }

    pub(super) fn routes(
        &mut self,
        engine: &Engine,
        previous: Option<&[Route]>,
        result: &Result<Vec<Route>, SourceError>,
    ) {
        self.topology(
            engine,
            (Origin::Routes, Category::RouteChanged, 1),
            previous,
            result,
            |rows| rows.iter().cloned().collect::<BTreeSet<_>>(),
        );
    }

    fn topology<T, K: Ord>(
        &mut self,
        engine: &Engine,
        (origin, category, revision): (Origin, Category, usize),
        previous: Option<&[T]>,
        result: &Result<Vec<T>, SourceError>,
        canonical: impl Fn(&[T]) -> BTreeSet<K>,
    ) {
        engine.observe(|batch| {
            let rows = match result {
                Ok(rows) => rows,
                Err(error) => {
                    batch.source(origin, Availability::Unavailable, json!(error));
                    return;
                }
            };
            batch.source(origin, Availability::Available, serde_json::Value::Null);
            let current = canonical(rows);
            let previous = previous.map(canonical);
            if previous.as_ref() == Some(&current) { return; }
            self.topology_revision[revision] += 1;
            let snapshot = json!({"entries": current.len(), "revision": self.topology_revision[revision]});
            if let Some(previous) = previous {
                batch.row(origin, category, None, json!({
                    "beforeEntries": previous.len(), "afterEntries": current.len(),
                    "added": current.difference(&previous).count(), "removed": previous.difference(&current).count(),
                    "revision": self.topology_revision[revision],
                }));
            }
            batch.row(origin, Category::Snapshot, None, snapshot);
        });
    }
}

fn decreased(new: &Direction, old: &Direction) -> bool {
    new.bytes.0 < old.bytes.0
        || new.unicast_packets.0 < old.unicast_packets.0
        || new.non_unicast_packets.0 < old.non_unicast_packets.0
        || new.errors.0 < old.errors.0
        || new.discards.0 < old.discards.0
}

fn dns_set(adapters: &[Adapter]) -> BTreeSet<(String, String)> {
    adapters
        .iter()
        .flat_map(|adapter| {
            adapter
                .dns_servers
                .iter()
                .map(|server| (adapter.luid.clone(), server.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(dns: &[&str]) -> Adapter {
        Adapter {
            luid: "private-luid".into(),
            name: "private-name".into(),
            status: "up",
            addresses: vec!["192.0.2.1".into()],
            dns_servers: dns.iter().map(|server| (*server).into()).collect(),
        }
    }

    fn route(destination: &str) -> Route {
        Route {
            family: "ipv4",
            destination: destination.into(),
            prefix_length: 24,
            next_hop: None,
            interface_luid: "private-luid".into(),
            interface_index: 99,
            route_metric: 1,
            interface_metric: None,
            is_default: false,
        }
    }

    #[test]
    fn topology_ignores_reorder_and_reports_same_size_changes_without_addresses() {
        let engine = Engine::new(None);
        let mut feed = Feed::default();
        let original_dns = vec![adapter(&["192.0.2.1", "192.0.2.2"])];
        let original_routes = vec![route("192.0.2.0"), route("198.51.100.0")];
        feed.adapters(&engine, None, &Ok(original_dns.clone()));
        feed.routes(&engine, None, &Ok(original_routes.clone()));
        let mut reordered = original_routes.clone();
        reordered.reverse();
        feed.adapters(
            &engine,
            Some(&original_dns),
            &Ok(vec![adapter(&["192.0.2.2", "192.0.2.1"])]),
        );
        feed.routes(&engine, Some(&original_routes), &Ok(reordered));
        let id = engine.start("", "", None).unwrap();
        feed.adapters(
            &engine,
            Some(&original_dns),
            &Ok(vec![adapter(&["192.0.2.1", "192.0.2.3"])]),
        );
        feed.routes(
            &engine,
            Some(&original_routes),
            &Ok(vec![route("198.51.100.0"), route("203.0.113.0")]),
        );
        engine.stop().unwrap();
        let captured = serde_json::to_value(engine.get(&id).unwrap()).unwrap();
        for category in ["route_changed", "dns_configuration_changed"] {
            let events: Vec<_> = captured["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["category"] == category)
                .collect();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0]["data"]["added"], 1);
            assert_eq!(events[0]["data"]["removed"], 1);
        }
        let report = captured.to_string();
        for private in [
            "192.0.2.",
            "198.51.100.",
            "203.0.113.",
            "private-luid",
            "private-name",
        ] {
            assert!(!report.contains(private));
        }
    }

    fn interface(status: &'static str) -> Interface {
        let direction = Direction {
            bytes: Counter(1),
            unicast_packets: Counter(0),
            non_unicast_packets: Counter(0),
            errors: Counter(0),
            discards: Counter(0),
        };
        Interface {
            id: "private-id".into(),
            luid: "private-luid".into(),
            index: 24,
            name: "private-alias".into(),
            description: "private-description".into(),
            interface_type: 6,
            kind: "ethernet",
            status,
            mtu: None,
            receive_link_bps: None,
            transmit_link_bps: None,
            receive: direction.clone(),
            transmit: direction,
        }
    }

    #[test]
    fn interface_state_add_remove_gap_and_reset_are_based_on_observations() {
        let engine = Engine::new(None);
        let id = engine.start("", "", None).unwrap();
        let mut feed = Feed::default();
        let mut previous = Source::default();
        for rows in [
            vec![interface("up")],
            vec![interface("down")],
            Vec::new(),
            vec![interface("down")],
        ] {
            let current = Source {
                data: Some(rows),
                ..Source::default()
            };
            let sample = Sample {
                captured_at_ms: None,
                monotonic_ms: 0.0,
                interval_ms: Some(1_000.0),
                rates: BTreeMap::new(),
            };
            feed.interfaces(&engine, &previous, &current, &sample);
            previous = current;
        }
        let mut reset = interface("down");
        reset.receive.bytes = Counter(0);
        let reset = Source {
            data: Some(vec![reset]),
            ..Source::default()
        };
        let timely = Sample {
            captured_at_ms: None,
            monotonic_ms: 0.0,
            interval_ms: Some(1_000.0),
            rates: BTreeMap::new(),
        };
        feed.interfaces(&engine, &previous, &reset, &timely);
        let late = Sample {
            interval_ms: Some(5_000.0),
            ..timely
        };
        feed.interfaces(&engine, &reset, &reset, &late);
        feed.interfaces(&engine, &reset, &reset, &late);
        engine.stop().unwrap();
        let captured = serde_json::to_value(engine.get(&id).unwrap()).unwrap();
        for category in [
            "interface_state_changed",
            "interface_added",
            "interface_removed",
            "counter_reset",
            "measurement_gap",
        ] {
            assert_eq!(
                captured["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|row| row["category"] == category)
                    .count(),
                1,
                "{category}"
            );
        }
        assert!(!captured.to_string().contains("private-"));
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn automatic_capture_prefers_active_hardware_after_topology_changes() {
        let engine = Engine::new(None);
        let mut feed = Feed::default();
        let direction = Direction {
            bytes: Counter(0),
            unicast_packets: Counter(0),
            non_unicast_packets: Counter(0),
            errors: Counter(0),
            discards: Counter(0),
        };
        let item = |id: &str, index, kind, status| Interface {
            id: id.into(),
            luid: String::new(),
            index,
            name: String::new(),
            description: String::new(),
            interface_type: 0,
            kind,
            status,
            mtu: None,
            receive_link_bps: None,
            transmit_link_bps: None,
            receive: direction.clone(),
            transmit: direction.clone(),
        };
        let snapshot = |rows| Source {
            data: Some(rows),
            ..Default::default()
        };
        let first = snapshot(vec![
            item("a", 1, "hardware", "down"),
            item("b", 2, "software", "up"),
        ]);
        let updated = snapshot(vec![
            item("a", 1, "hardware", "down"),
            item("b", 2, "software", "up"),
            item("c", 8, "hardware", "up"),
        ]);
        let sample = Sample {
            captured_at_ms: None,
            monotonic_ms: 0.0,
            interval_ms: Some(1_000.0),
            rates: BTreeMap::new(),
        };
        feed.interfaces(&engine, &Source::default(), &first, &sample);
        feed.interfaces(&engine, &first, &updated, &sample);
        let id = engine.start("", "", None).unwrap();
        engine.stop().unwrap();
        let report = serde_json::to_value(engine.get(&id).unwrap()).unwrap();
        assert_eq!(report["selectedInterface"], 3);

        let manual = engine.start("", "", Some(1)).unwrap();
        engine.stop().unwrap();
        let report = serde_json::to_value(engine.get(&manual).unwrap()).unwrap();
        assert_eq!(report["selectedInterface"], 1);

        let failed = Source {
            error: Some(SourceError {
                operation: "GetIfTable2",
                code: Some(1),
            }),
            ..updated
        };
        feed.interfaces(&engine, &first, &failed, &sample);
        let id = engine.start("", "", None).unwrap();
        engine.stop().unwrap();
        let report = serde_json::to_value(engine.get(&id).unwrap()).unwrap();
        assert_eq!(report["selectedInterface"], serde_json::Value::Null);
    }
}
