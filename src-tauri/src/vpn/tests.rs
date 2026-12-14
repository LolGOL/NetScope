use super::*;
use serde_json::json;

const T0: u64 = 1_797_166_960_000;

#[test]
fn vendor_journal_does_not_backfill_the_paused_interval() {
    let mut snapshot = Snapshot {
        resumed_at_ms: Some(T0 + 500),
        notices: Some(Vec::new()),
        ..Snapshot::default()
    };
    let result = json!({"matched":2, "events":[
        {"id":1, "at":T0+499, "route":"vpn"},
        {"id":2, "at":T0+500, "route":"direct"}
    ]});
    project::Journal::default()
        .ingest(&result, false, &mut snapshot)
        .unwrap();
    assert_eq!(snapshot.routes.len(), 1);
    assert_eq!(snapshot.routes[0].at_ms, T0 + 500);
    assert_eq!(snapshot.notices.unwrap().len(), 1);
}

#[cfg(windows)]
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[cfg(windows)]
async fn mock(mode: &str, limit: Duration) -> mcp::Mcp {
    use std::path::Path;
    let root = std::env::var_os("SystemRoot").expect("Windows directory");
    let mut command = tokio::process::Command::new(
        Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    );
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mcp.ps1"))
        .arg(mode);
    mcp::Mcp::spawn(command, limit).unwrap()
}

#[cfg(windows)]
#[test]
fn mcp_stdio_round_trip_discovery_negotiation_and_allowlist() {
    runtime().block_on(async {
        let mut client = mock("normal", Duration::from_secs(3)).await;
        client.initialize().await.unwrap();
        assert_eq!(client.version, "2025-03-26");
        assert_eq!(
            client.read(mcp::Read::Settings).await,
            Err(Error::ToolMissing)
        );
        let value = client.read(mcp::Read::Status).await.unwrap();
        assert_eq!(value["generation"], 17);
        assert_eq!(value["phase"], "connected");
        client.close().await;
    });
}

#[cfg(windows)]
#[test]
fn mcp_rejects_unsupported_protocol() {
    runtime().block_on(async {
        let mut client = mock("unsupported", Duration::from_secs(3)).await;
        assert_eq!(client.initialize().await, Err(Error::Protocol));
        client.close().await;
    });
}

#[cfg(windows)]
#[test]
fn mcp_handles_access_interruption_and_invalid_frames() {
    runtime().block_on(async {
        for (mode, expected) in [
            ("malformed", Error::Malformed),
            ("closed", Error::Closed),
            ("oversized", Error::FrameLimit),
            ("timeout", Error::Timeout),
        ] {
            let mut client = mock(mode, Duration::from_secs(2)).await;
            client.initialize().await.unwrap();
            assert_eq!(client.read(mcp::Read::Status).await, Err(expected));
            client.close().await;
        }
        let mut recovered = mock("normal", Duration::from_secs(3)).await;
        recovered.initialize().await.unwrap();
        assert!(recovered.read(mcp::Read::Status).await.is_ok());
        recovered.close().await;
    });
}

#[test]
fn keeps_unknown_fields_and_drops_sensitive_payloads() {
    let private = "https://private.invalid/user?token=private-secret";
    let status = project::status(&json!({
        "phase": "connected", "generation": 17, "engine": private, "activeTransport": private,
        "connectedAt": private, "appVersion": "203.0.113.18", "config": {"name": private},
        "ip": "203.0.113.18", "mac": "00:11:22:33:44:55",
    }))
    .unwrap();
    assert_eq!(status.health, None);
    assert_eq!(status.transport, None);
    assert_eq!(status.engine_version, None);
    assert_eq!(status.client_version, None);
    assert_eq!(status.connected_at_ms, None);
    let serialized = serde_json::to_string(&status).unwrap();
    for forbidden in [private, "203.0.113.18", "00:11:22:33:44:55"] {
        assert!(!serialized.contains(forbidden));
    }
    assert!(project::status(&json!({})).is_err());
}

#[test]
fn tracks_session_disconnect_and_source_failure_independently() {
    let mut tracker = Tracker::default();
    let mut snapshot = Snapshot::default();
    let status = |phase, health, generation| {
        project::status(&json!({
            "phase": phase, "health": health, "generation": generation, "connectedAt": T0
        }))
        .unwrap()
    };
    snapshot.set_availability(Availability::Ready, None);
    assert!(tracker.status(&mut snapshot, status("connected", "ok", 4)));
    snapshot.set_availability(Availability::Unavailable, Some(Error::Timeout));
    snapshot.freshness();
    assert_eq!(
        snapshot.status.as_ref().and_then(|s| s.phase),
        Some("connected")
    );
    assert!(snapshot.status_source.stale);
    assert_eq!(
        snapshot.events.back().unwrap().kind,
        EventKind::SourceUnavailable
    );
    snapshot.set_availability(Availability::Ready, None);
    assert!(!tracker.status(&mut snapshot, status("connected", "degraded", 4)));
    assert_eq!(
        snapshot.events.back().unwrap().kind,
        EventKind::StatusChanged
    );
    assert!(tracker.status(&mut snapshot, status("connected", "ok", 5)));
    assert_eq!(
        snapshot.events.back().unwrap().kind,
        EventKind::SessionChanged
    );
    assert!(tracker.status(&mut snapshot, status("disconnected", "unknown", 5)));
    assert_eq!(
        snapshot.events.back().unwrap().kind,
        EventKind::Disconnected
    );
}

#[test]
fn reports_resets_only_across_comparable_totals() {
    let mut tracker = Tracker::default();
    let mut snapshot = Snapshot::default();
    let traffic = |generation, split, down| {
        project::traffic(&json!({
            "state": "ok", "generation": generation, "now": T0+1000, "since": T0, "split": split,
            "totals": {"down": down, "directDown": 25}, "samples": [{"t": T0+1000, "down": down}]
        }))
        .unwrap()
    };
    tracker.traffic(&mut snapshot, traffic(1, true, 200));
    assert_eq!(snapshot.history.len(), 1);
    assert_eq!(snapshot.traffic_totals.unwrap().direct_down, Some(25));
    tracker.traffic(&mut snapshot, traffic(1, true, 1));
    assert_eq!(
        snapshot.events.back().unwrap().kind,
        EventKind::CountersReset
    );
    tracker.gap(&mut snapshot);
    tracker.gap(&mut snapshot);
    tracker.traffic(&mut snapshot, traffic(2, false, 0));
    assert_eq!(snapshot.traffic_totals.unwrap().direct_down, None);
    assert_eq!(snapshot.events.len(), 2);
    assert_eq!(
        snapshot.events.back().unwrap().kind,
        EventKind::MeasurementGap
    );
    tracker.status(
        &mut snapshot,
        project::status(&json!({"phase":"connected","generation":3})).unwrap(),
    );
    tracker.traffic(&mut snapshot, traffic(2, true, 3));
    assert!(snapshot.traffic_totals.is_none());
}

#[test]
fn journal_is_bounded_deduplicated_and_never_exposes_addresses() {
    let mut journal = project::Journal::default();
    let mut snapshot = Snapshot::default();
    let rows = (0..350)
        .map(|id| {
            json!({
                "id": id, "at": T0 + id, "route": "vpn", "host": "private.invalid",
                "error": "connection reset while calling https://private.invalid"
            })
        })
        .collect::<Vec<_>>();
    let batch = json!({"enabled":true, "events":rows,"matched":400});
    journal.ingest(&batch, false, &mut snapshot).unwrap();
    assert_eq!(snapshot.routes.len(), 300);
    let diagnostics = snapshot.diagnostics.len();
    journal.ingest(&batch, false, &mut snapshot).unwrap();
    assert_eq!(snapshot.routes.len(), 300);
    assert_eq!(snapshot.diagnostics.len(), diagnostics);
    assert!(snapshot.connection_log.uncertain);
    let unkeyed =
        json!({"events":[{"at":T0, "route":"dns"}, {"id":349, "at":T0+349, "route":"dns"}]});
    journal.ingest(&unkeyed, true, &mut snapshot).unwrap();
    assert_eq!(snapshot.dns_log.received, 1);
    assert!(snapshot.dns_log.uncertain);
    let output = serde_json::to_string(&snapshot).unwrap();
    assert!(!output.contains("private.invalid"));
    assert!(output.contains("connection_reset"));
}

#[test]
fn absent_installation_is_neutral() {
    let absent = std::env::temp_dir().join(format!("NetScope-test-missing-{}", std::process::id()));
    assert!(install::discover_in([Some(absent), None]).is_none());
    let mut snapshot = Snapshot::default();
    snapshot.set_availability(Availability::NotInstalled, None);
    assert!(snapshot.events.is_empty());
    assert!(snapshot.status.is_none());
}

#[test]
fn categorizes_only_diagnostic_log_lines() {
    for (line, expected) in [
        ("[Warn] dns: timed out", Some(DiagnosticKind::DnsTimeout)),
        (
            "[ERROR] DNS empty response for private.invalid",
            Some(DiagnosticKind::DnsEmptyResponse),
        ),
        (
            "[ERROR] connection reset",
            Some(DiagnosticKind::ConnectionReset),
        ),
        ("[Warning] EOF", Some(DiagnosticKind::Eof)),
        (
            "ERROR transport error",
            Some(DiagnosticKind::TransportError),
        ),
        (
            "[Warn] reconnecting worker; reconnect scheduled",
            Some(DiagnosticKind::Reconnect),
        ),
        (
            "[error] unrecognized: https://private.invalid",
            Some(DiagnosticKind::Unknown),
        ),
        ("[info] ordinary log entry", None),
    ] {
        assert_eq!(logs::classify(line.as_bytes()), expected);
    }
}

#[cfg(windows)]
#[test]
#[ignore = "requires an installed and running StealthSurf; passive local status only"]
fn installed_cli_smoke() {
    runtime().block_on(async {
        let path = install::discover()
            .and_then(|item| item.executable)
            .expect("installed CLI");
        let mut client = mcp::Mcp::start(&path).await.expect("direct CLI handshake");
        let status = client
            .measure(&Reading::Status)
            .await
            .expect("direct status");
        let Measurement::Status(status) = status else {
            panic!("wrong measurement");
        };
        eprintln!(
            "Direct MCP {}, phase={:?}, health={:?}, engine={:?}, mode={:?}",
            client.version, status.phase, status.health, status.engine, status.mode
        );
        client.close().await;
    });
}

#[cfg(windows)]
#[test]
#[ignore = "65-second passive observation with an installed and running StealthSurf"]
fn installed_adapter_observation() {
    let engine = Engine::start();
    let deadline = Instant::now() + Duration::from_secs(65);
    let mut stamps: [Vec<(Instant, f64)>; 5] = Default::default();
    let mut missing = 0;
    let mut max_history = 0;
    let mut max_routes = 0;
    while Instant::now() < deadline {
        let snapshot = engine.snapshot();
        if snapshot.availability != Availability::Ready {
            missing += 1;
        }
        max_history = max_history.max(snapshot.history.len());
        max_routes = max_routes.max(snapshot.routes.len());
        for (target, source) in stamps.iter_mut().zip([
            snapshot.status_source,
            snapshot.traffic_source,
            snapshot.settings_source,
            snapshot.connection_source,
            snapshot.dns_source,
        ]) {
            if let (Some(timestamp), Some(cost), None) =
                (source.last_success, source.duration_ms, source.error)
                && target
                    .last()
                    .is_none_or(|(previous, _)| *previous != timestamp)
            {
                target.push((timestamp, cost));
            }
        }
        thread::sleep(Duration::from_millis(125));
    }
    let snapshot = engine.snapshot();
    engine.stop();
    for (label, samples) in ["status", "traffic", "settings", "routes", "dns"]
        .into_iter()
        .zip(stamps)
    {
        let intervals = samples
            .windows(2)
            .map(|pair| (pair[1].0 - pair[0].0).as_secs_f64() * 1000.0)
            .collect::<Vec<_>>();
        let durations = samples.iter().map(|(_, cost)| *cost).collect::<Vec<_>>();
        let summary = |values: &[f64]| {
            (!values.is_empty()).then(|| {
                (
                    values.iter().sum::<f64>() / values.len() as f64,
                    values.iter().copied().fold(f64::INFINITY, f64::min),
                    values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                )
            })
        };
        eprintln!(
            "{label}: n={}, call(ms)={:.3?}, interval(ms)={:.3?}",
            samples.len(),
            summary(&durations),
            summary(&intervals)
        );
    }
    eprintln!(
        "Not ready observations={missing}; history max={max_history}; journal buffer max={max_routes}; local files={}",
        snapshot.local_logs_readable
    );
    eprintln!(
        "MCP={:?}; last errors={:?}; journal rows/matched/possible gaps={:?}",
        snapshot.mcp_version,
        [
            snapshot.mcp_error,
            snapshot.status_source.error,
            snapshot.traffic_source.error,
            snapshot.settings_source.error,
            snapshot.connection_source.error,
            snapshot.dns_source.error
        ],
        [&snapshot.connection_log, &snapshot.dns_log].map(|log| (
            log.received,
            log.matched,
            log.uncertain
        ))
    );
    let status = snapshot.status.expect("observed direct VPN status");
    assert!(snapshot.availability == Availability::Ready);
    eprintln!(
        "Observed phase={:?}; health={:?}; core={:?}; mode={:?}; client={:?}; connectedAt present={}; generation present={}; active transport present={}; active MTU present={}; active TUN stack present={}; blocking present={}",
        status.phase,
        status.health,
        status.engine,
        status.mode,
        status.client_version,
        status.connected_at_ms.is_some(),
        status.generation.is_some(),
        status.transport.is_some(),
        status.mtu.is_some(),
        status.tun_stack.is_some(),
        status.kill_switch_blocking.is_some()
    );
    if let Some(totals) = snapshot.traffic_totals {
        eprintln!(
            "Traffic split={:?}, fields present={:?}",
            snapshot.traffic_split,
            [totals.down, totals.up, totals.direct_down, totals.direct_up]
                .map(|value| value.is_some())
        );
    }
    if let Some(settings) = snapshot.settings {
        eprintln!(
            "Saved MTU={:?}; auto MTU={:?}; stack={:?}; Kill Switch={:?}",
            settings.mtu, settings.mtu_auto, settings.tun_stack, settings.kill_switch
        );
    }
}
