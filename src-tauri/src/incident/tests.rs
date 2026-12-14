use super::*;

#[tokio::test]
async fn optional_radar_does_not_change_full_local_coverage() {
    let control = crate::monitoring::new();
    let (radar, _worker) = Radar::new(control.subscribe(), |state| netscope::radar::Lifecycle {
        generation: state.generation,
        paused: state.paused,
        suspended: state.suspended,
        stopped: state.stopped,
    });
    let radar = Arc::new(radar);
    for (enabled, status) in [(false, "disabled"), (true, "no_cache")] {
        radar.set_enabled(enabled);
        let mut engine = Engine::new(Some(radar.clone()));
        engine.epoch -= Duration::from_millis(BEFORE);
        engine.observe(|batch| {
            for source in SOURCES {
                batch.source(source, Availability::Available, Value::Null);
            }
        });
        let id = engine.start("", "", None).unwrap();
        // Changing the settings during follow-up must not replace the marker context.
        radar.set_enabled(!enabled);
        let (mut recorder, mut time) = engine.lock();
        time.monotonic_ms += AFTER;
        recorder.finish_due(time);
        drop(recorder);
        let incident = engine.get(&id).unwrap();
        assert_eq!(incident.phase, Phase::Completed);
        assert!(incident.incomplete.is_empty());
        assert_eq!(
            serde_json::to_value(incident).unwrap()["externalRadarContext"]["status"],
            status
        );
    }
}

#[test]
fn interrupted_capture_is_marked_until_saved_and_history_restarts() {
    let engine = Engine::new(None);
    engine.observe(|batch| {
        batch.row(
            Source::Interfaces,
            Category::Snapshot,
            None,
            json!({"1": "up"}),
        );
    });
    let id = engine.start("", "", None).unwrap();
    engine.power_boundary(true);
    engine.power_boundary(false);
    let capture = engine.get(&id).unwrap();
    assert_eq!(capture.phase, Phase::Partial);
    assert!(
        capture
            .incomplete
            .iter()
            .any(|reason| reason == "system_sleep")
    );
    assert_eq!(engine.status().history_ms, 0);
    assert!(engine.has_unsaved_capture());
    engine.mark_saved(&id, true);
    assert!(!engine.has_unsaved_capture());
    engine.mark_saved(&id, false);
    assert!(engine.has_unsaved_capture());
}

#[test]
fn history_coverage_restarts_with_first_successful_system_sample() {
    let mut history = History::default();
    assert_eq!(history.coverage(70_000), BEFORE);
    history.resumed_at = Some(75_000);
    assert_eq!(history.coverage(79_000), 0);
    history.first_sample_after_resume = Some(78_000);
    assert_eq!(history.coverage(79_000), 1000);
    assert_eq!(history.coverage(150_000), BEFORE);
}

pub(super) fn time(monotonic_ms: u64) -> Time {
    Time {
        monotonic_ms,
        observed_at_ms: Some(1_800_000_000_000 + monotonic_ms),
    }
}

pub(super) fn start(recorder: &mut Recorder, time: Time) -> String {
    recorder
        .start(
            time,
            "00000000000000000000000000000001-00000001",
            "Private title",
            "https://private.invalid/?token=do-not-save",
            None,
            IncidentCache::Disabled,
        )
        .unwrap()
}

fn measurement(recorder: &mut Recorder, time: Time, receive: f64) {
    recorder.record(
        time,
        Source::Interfaces,
        Category::InterfaceMeasurement,
        None,
        json!({"interface": 1, "rates":{"receiveBytesPerSecond": receive}}),
    );
}

fn all_available(recorder: &mut Recorder, time: Time) {
    for source in SOURCES {
        recorder.availability(time, source, Availability::Available, Value::Null);
    }
}

#[test]
fn rolling_history_preserves_baseline_and_bounds_time_count_and_bytes() {
    let mut recorder = Recorder::default();
    recorder.record(
        time(5),
        Source::Routes,
        Category::Snapshot,
        None,
        json!({"entries": 10}),
    );
    measurement(&mut recorder, time(10), 100.0);
    measurement(&mut recorder, time(60_020), 100.0);
    assert_eq!(recorder.history.rows.len(), 1);
    assert_eq!(
        recorder.history.baseline[&(Source::Routes, Category::Snapshot)].data,
        json!({"entries": 10})
    );
    for _ in 0..HISTORY_ROWS + 10 {
        recorder.record(
            time(60_030),
            Source::Interfaces,
            Category::MeasurementGap,
            None,
            Value::Null,
        );
    }
    assert_eq!(recorder.history.rows.len(), HISTORY_ROWS);
    assert!(recorder.history.limited_at.is_some());
    for _ in 0..600 {
        recorder.record(
            time(60_060),
            Source::Interfaces,
            Category::MeasurementGap,
            None,
            json!("x".repeat(9000)),
        );
    }
    assert!(recorder.history.bytes <= HISTORY_BYTES);
    assert!(recorder.history.rows.len() < HISTORY_ROWS);
    recorder.history.trim(120_061);
    assert_eq!(recorder.history.rows.len(), 0);
    assert_eq!(recorder.history.limited_at, None);
}

#[test]
fn captures_observation_window_with_monotonic_boundary_and_clock_rollback() {
    let mut recorder = Recorder::default();
    all_available(&mut recorder, time(0));
    measurement(&mut recorder, time(9_999), 1.0);
    measurement(&mut recorder, time(10_000), 2.0);
    start(&mut recorder, time(70_000));
    measurement(
        &mut recorder,
        Time {
            monotonic_ms: 99_999,
            observed_at_ms: Some(1),
        },
        3.0,
    );
    measurement(
        &mut recorder,
        Time {
            monotonic_ms: 100_000,
            observed_at_ms: Some(2),
        },
        4.0,
    );
    let incident = &recorder.recent[0];
    assert_eq!(incident.phase, Phase::Completed);
    assert_eq!(incident.history_ms, BEFORE);
    assert_eq!(incident.followup_ms, AFTER);
    assert_eq!(
        incident
            .rows
            .iter()
            .map(|row| row.time.monotonic_ms)
            .collect::<Vec<_>>(),
        [10_000, 70_000, 99_999]
    );
    assert!(incident.rows.last().unwrap().time.observed_at_ms < incident.marker.observed_at_ms);
    assert_eq!(incident.baseline.len(), SOURCES.len());
}

#[test]
fn early_stop_short_history_and_next_capture() {
    let mut recorder = Recorder::default();
    measurement(&mut recorder, time(5), 2.0);
    let first = start(&mut recorder, time(20));
    assert!(
        recorder
            .start(time(40), "", "", "", None, IncidentCache::Disabled)
            .is_err()
    );
    recorder.finish(time(50), true);
    let incident = &recorder.recent[0];
    assert_eq!(incident.phase, Phase::Partial);
    assert_eq!((incident.history_ms, incident.followup_ms), (20, 30));
    for flag in ["stopped_early", "short_history"] {
        assert!(incident.incomplete.iter().any(|reason| reason == flag));
    }
    assert_ne!(start(&mut recorder, time(51)), first);
    recorder.finish_due(time(30_050));
    assert!(recorder.active.is_some());
    recorder.finish_due(time(30_051));
    assert!(recorder.active.is_none());
}

#[test]
fn unavailable_vpn_keeps_system_evidence_and_gap_is_referenced() {
    let mut recorder = Recorder::default();
    recorder.availability(
        time(100),
        Source::VpnStatus,
        Availability::Absent,
        Value::Null,
    );
    recorder.availability(
        time(100),
        Source::Interfaces,
        Availability::Available,
        Value::Null,
    );
    measurement(&mut recorder, time(65_000), 100.0);
    start(&mut recorder, time(70_000));
    recorder.record(
        time(72_000),
        Source::Interfaces,
        Category::MeasurementGap,
        None,
        json!({"reason":"poll_failed"}),
    );
    recorder.finish_due(time(100_000));
    let incident = &recorder.recent[0];
    assert_eq!(incident.phase, Phase::Partial);
    assert_eq!(incident.sources[&Source::VpnStatus], Availability::Absent);
    assert_eq!(
        incident.sources[&Source::Interfaces],
        Availability::Available
    );
    let observation = &incident.observations[0];
    assert_eq!(observation.category, "measurement_gap");
    assert_eq!(observation.evidence, [incident.rows.last().unwrap().id]);
}

#[test]
fn summary_compares_two_positive_rates_and_uses_concrete_evidence() {
    let mut recorder = Recorder {
        interface_ids: vec![1],
        ..Recorder::default()
    };
    measurement(&mut recorder, time(100), 90.0);
    start(&mut recorder, time(200));
    measurement(&mut recorder, time(300), 40.0);
    recorder.finish(time(400), true);
    let observations = &recorder.recent[0].observations;
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].category, "interface_rate_decreased");
    assert_eq!(observations[0].evidence, [1, 3]);
    start(&mut recorder, time(600));
    measurement(&mut recorder, time(800), 0.0);
    recorder.finish(time(900), true);
    assert!(recorder.recent[0].observations.is_empty());
}

#[test]
fn identical_states_are_deduplicated_and_source_recovery_is_recorded() {
    let mut recorder = Recorder::default();
    for (time_ms, state) in [
        (0, Availability::Available),
        (1, Availability::Available),
        (2, Availability::Unavailable),
        (3, Availability::Unavailable),
        (4, Availability::Available),
    ] {
        recorder.availability(time(time_ms), Source::Routes, state, Value::Null);
    }
    assert_eq!(
        recorder
            .history
            .rows
            .iter()
            .map(|row| row.category)
            .collect::<Vec<_>>(),
        [
            Category::SourceState,
            Category::SourceState,
            Category::SourceUnavailable,
            Category::SourceState,
            Category::SourceAvailable,
        ]
    );
}

#[test]
fn counts_limit_capture_and_keep_prior_evidence() {
    let mut recorder = Recorder::default();
    measurement(&mut recorder, time(100), 2.0);
    start(&mut recorder, time(200));
    for _ in 0..350 {
        recorder.record(
            time(300),
            Source::Interfaces,
            Category::MeasurementGap,
            None,
            json!("x".repeat(23_000)),
        );
    }
    let pending = recorder.active.as_ref().unwrap();
    assert!(pending.bytes <= CAPTURE_BYTES);
    assert!(pending.truncated);
    recorder.finish(time(400), true);
    assert_eq!(
        recorder.recent[0].rows[0].category,
        Category::InterfaceMeasurement
    );
    assert!(
        recorder.recent[0]
            .incomplete
            .iter()
            .any(|reason| reason == "capture_limit")
    );
}

#[test]
fn no_telemetry_has_failed_state() {
    let mut recorder = Recorder::default();
    start(&mut recorder, time(50));
    recorder.finish_due(time(30_050));
    assert_eq!(recorder.recent[0].phase, Phase::Failed);
}
