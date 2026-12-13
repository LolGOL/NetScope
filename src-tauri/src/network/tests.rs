use super::*;

fn rates(
    calculator: &mut RateCalculator,
    now: Instant,
    counters: &[(&str, [u64; 2])],
) -> BTreeMap<String, Rates> {
    calculator.update(
        now,
        counters.iter().map(|(id, count)| ((*id).into(), *count)),
    )
}

#[test]
fn first_measurement_needs_a_baseline() {
    let first = rates(
        &mut RateCalculator::default(),
        Instant::now(),
        &[("a", [7, 9])],
    );
    assert_eq!(first["a"], Rates::default());
}

#[test]
fn calculates_independent_directions_and_interfaces() {
    let now = Instant::now();
    let mut calc = RateCalculator::default();
    rates(&mut calc, now, &[("a", [100, 10]), ("b", [10, 100])]);
    let next = rates(
        &mut calc,
        now + Duration::from_secs(2),
        &[("a", [500, 60]), ("b", [30, 500])],
    );
    assert_eq!(next["a"].receive_bytes_per_second, Some(200.0));
    assert_eq!(next["a"].transmit_bytes_per_second, Some(25.0));
    assert_eq!(next["b"].receive_bytes_per_second, Some(10.0));
    assert_eq!(next["b"].transmit_bytes_per_second, Some(200.0));
}

#[test]
fn unchanged_counters_are_measured_zero() {
    let now = Instant::now();
    let mut calc = RateCalculator::default();
    let values = [("a", [u64::MAX, 42])];
    rates(&mut calc, now, &values);
    let next = rates(&mut calc, now + COUNTER_PERIOD, &values);
    assert_eq!(next["a"].receive_bytes_per_second, Some(0.0));
    assert_eq!(next["a"].transmit_bytes_per_second, Some(0.0));
}

#[test]
fn resetting_one_direction_preserves_the_other_and_rebases() {
    let now = Instant::now();
    let mut calc = RateCalculator::default();
    rates(&mut calc, now, &[("a", [500, 500])]);
    let reset = rates(&mut calc, now + COUNTER_PERIOD, &[("a", [0, 600])]);
    assert_eq!(reset["a"].receive_bytes_per_second, None);
    assert_eq!(reset["a"].transmit_bytes_per_second, Some(100.0));
    let next = rates(&mut calc, now + COUNTER_PERIOD * 2, &[("a", [30, 700])]);
    assert_eq!(next["a"].receive_bytes_per_second, Some(30.0));
}

#[test]
fn zero_and_backwards_intervals_are_unavailable() {
    let earlier = Instant::now();
    let now = earlier + COUNTER_PERIOD;
    let mut calc = RateCalculator::default();
    rates(&mut calc, now, &[("a", [1, 2])]);
    assert_eq!(
        rates(&mut calc, now, &[("a", [2, 3])])["a"],
        Rates::default()
    );
    assert_eq!(
        rates(&mut calc, earlier, &[("a", [3, 4])])["a"],
        Rates::default()
    );
}

#[test]
fn uses_actual_intervals_and_rebases_after_a_long_gap() {
    let now = Instant::now();
    let mut calc = RateCalculator::default();
    rates(&mut calc, now, &[("a", [0, 0])]);
    let short = rates(
        &mut calc,
        now + Duration::from_millis(500),
        &[("a", [100, 0])],
    );
    let long = rates(&mut calc, now + Duration::from_secs(2), &[("a", [400, 0])]);
    assert_eq!(short["a"].receive_bytes_per_second, Some(200.0));
    assert_eq!(long["a"].receive_bytes_per_second, Some(200.0));
    assert_eq!(
        rates(&mut calc, now + Duration::from_secs(8), &[("a", [500, 0])])["a"],
        Rates::default()
    );
}

#[test]
fn disappearing_interface_loses_its_baseline() {
    let now = Instant::now();
    let mut calc = RateCalculator::default();
    rates(&mut calc, now, &[("a", [10, 20])]);
    assert!(rates(&mut calc, now + COUNTER_PERIOD, &[]).is_empty());
    let returned = rates(&mut calc, now + COUNTER_PERIOD * 2, &[("a", [30, 40])]);
    assert_eq!(returned["a"], Rates::default());
}

#[test]
fn history_is_bounded_by_age_and_count() {
    let epoch = Instant::now();
    let mut snapshot = NetworkSnapshot::default();
    let mut calc = RateCalculator::default();
    for tick in 0..100 {
        let now = epoch + Duration::from_millis(tick * 100);
        snapshot.record_interfaces(&mut calc, epoch, now, now, Ok(Vec::new()));
    }
    assert_eq!(snapshot.history.len(), HISTORY_LIMIT);
    assert_eq!(snapshot.history.front().unwrap().monotonic_ms, 4000.0);
    snapshot.prune_history(64000.0);
    assert_eq!(snapshot.history.len(), HISTORY_LIMIT - 1);
    snapshot.prune_history(70000.0);
    assert!(snapshot.history.is_empty());
}

#[test]
fn unavailable_source_marks_retained_data_stale_and_resets_baselines() {
    let now = Instant::now();
    let mut snapshot = NetworkSnapshot::default();
    let mut calc = RateCalculator::default();
    let failure = SourceError {
        operation: "test",
        code: Some(5),
    };
    snapshot.record_interfaces(&mut calc, now, now, now, Err(failure));
    assert!(snapshot.interfaces.data.is_none());
    let next = now + COUNTER_PERIOD;
    snapshot.record_interfaces(&mut calc, now, next, next, Ok(Vec::new()));
    rates(&mut calc, next, &[("a", [10, 20])]);
    let failed = next + COUNTER_PERIOD;
    snapshot.record_interfaces(&mut calc, now, failed, failed, Err(failure));
    snapshot
        .interfaces
        .check_freshness(failed, MAX_RATE_INTERVAL);
    assert!(snapshot.interfaces.stale);
    assert!(snapshot.interfaces.data.is_some());
    assert_eq!(snapshot.interfaces.error, Some(failure));
    assert!(snapshot.history.back().unwrap().rates.is_empty());
    let recovered = failed + COUNTER_PERIOD;
    assert_eq!(
        rates(&mut calc, recovered, &[("a", [30, 40])])["a"],
        Rates::default()
    );
    snapshot.record_interfaces(&mut calc, now, recovered, recovered, Ok(Vec::new()));
    snapshot
        .interfaces
        .check_freshness(recovered, MAX_RATE_INTERVAL);
    assert!(!snapshot.interfaces.stale);
    assert_eq!(snapshot.interfaces.error, None);
    snapshot
        .interfaces
        .check_freshness(recovered + MAX_RATE_INTERVAL, MAX_RATE_INTERVAL);
    assert!(snapshot.interfaces.stale);
}
