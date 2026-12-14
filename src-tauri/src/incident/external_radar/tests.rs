use super::*;
use crate::incident::{AFTER, BEFORE, Recorder};
use serde_json::{Value, json};

const BOUNDARY: u64 = 1_800_000_000_000;

fn time(offset_ms: i64) -> Time {
    Time {
        monotonic_ms: 60_000_u64.checked_add_signed(offset_ms).unwrap(),
        observed_at_ms: BOUNDARY.checked_add_signed(offset_ms),
    }
}

fn summary() -> Value {
    json!({
        "window": "1h", "country_code": "XX", "updated_at": BOUNDARY / 1000 + 18,
        "min_reporters": 10,
        "totals": {
            "insufficient_data": false, "status": "healthy", "samples": 9007199254740993_u64,
            "reporters": 12, "success_rate": 0, "p50_latency_ms": 24.5
        },
        "timeline": [
            {"bucket_start": BOUNDARY / 1000 - 1800, "samples": 98},
            {"bucket_start": BOUNDARY / 1000 - 900, "samples": 32, "reporters": 11,
                "success_rate": 87.5, "by_family": {"sensitive-family-id": {"samples": 32}}},
            {"bucket_start": BOUNDARY / 1000, "samples": 21},
            {"bucket_start": BOUNDARY / 1000 - 899, "samples": 999}
        ],
        "profiles": [{"profile_id": "sensitive-profile-id"}],
        "dpi_profile": [
            {"symptom": "timeout", "count": 6, "share_pct": 50, "ip": "192.0.2.42"},
            {"symptom": "sensitive-symptom", "count": 1, "share_pct": 1}
        ],
        "anomalies": [{"started_at": BOUNDARY / 1000 - 5, "id": "sensitive-anomaly-id"}],
        "sender_ip": "192.0.2.42"
    })
}

fn project(input: Value, marker: Time, stale: bool) -> Snapshot {
    let scope = Scope::Summary {
        country: Some("XX".to_owned().try_into().unwrap()),
        window: Window::Hour,
    };
    Snapshot::project(
        &scope,
        &Data::Summary(serde_json::from_value(input).unwrap()),
        CacheMetadata {
            received_at_ms: Some(BOUNDARY + 19_000),
            http_date_ms: Some(BOUNDARY + 19_000),
            cache_age_ms: if stale { 1_800_000 } else { 1000 },
            stale,
            refresh_failed: stale,
        },
        marker,
        BEFORE,
    )
    .unwrap()
}

#[test]
fn projection_keeps_only_confirmed_aggregates_and_nominal_elapsed_buckets() {
    let snapshot = project(summary(), time(20_000), false);
    let json = serde_json::to_value(snapshot).unwrap();
    assert_eq!(json["requestedScope"]["country"], "XX");
    assert_eq!(json["returnedScope"]["country"], "XX");
    assert_eq!(json["window"], "1h");
    assert_eq!(json["receivedAtMs"], BOUNDARY + 19_000);
    assert_eq!(json["httpDateMs"], BOUNDARY + 19_000);
    assert_eq!(json["updatedAtMs"], BOUNDARY + 18_000);
    assert_eq!(json["cacheAgeMs"], 1000);
    assert_eq!(json["totals"]["samples"], "9007199254740993");
    assert_eq!(json["totals"]["successRatePct"], 0.0);
    assert_eq!(json["alignment"], "overlap");
    assert_eq!(json["buckets"].as_array().unwrap().len(), 1);
    assert_eq!(json["buckets"][0]["startMs"], BOUNDARY - 900_000);
    assert_eq!(json["buckets"][0]["endMs"], BOUNDARY);
    assert_eq!(
        json["dpi"]["semantics"],
        "unconfirmed_window_scope_and_threshold"
    );
    assert_eq!(
        json["dpi"]["symptoms"],
        json!([{"symptom":"timeout","count":"6","sharePct":50.0}])
    );
    for private in [
        "sensitive-",
        "192.0.2.42",
        "sender_ip",
        "anomalies",
        "profiles",
    ] {
        assert!(!json.to_string().contains(private));
    }
}

#[test]
fn refuses_alignment_for_nonoverlap_partial_duplicate_or_unconfirmed_intervals() {
    // The end of the bucket equals the beginning of the observed history.
    let no_overlap = project(summary(), time(60_000), true);
    assert!(no_overlap.alignment == Alignment::NoOverlap);
    assert!(no_overlap.cache.stale && no_overlap.cache.refresh_failed);

    let mut early = summary();
    early["updated_at"] = json!(BOUNDARY / 1000 - 1);
    assert!(project(early, time(20_000), false).buckets.is_empty());

    let mut duplicate = summary();
    let timeline = duplicate["timeline"].as_array_mut().unwrap();
    timeline.push(timeline[1].clone());
    assert!(project(duplicate, time(20_000), false).buckets.is_empty());

    let mut unconfirmed_scope = summary();
    unconfirmed_scope
        .as_object_mut()
        .unwrap()
        .remove("country_code");
    let unconfirmed = project(unconfirmed_scope, time(20_000), false);
    assert!(unconfirmed.alignment == Alignment::ScopeUnconfirmed);
    assert!(unconfirmed.returned_scope.country.is_missing());
    assert!(unconfirmed.buckets.is_empty());

    for status in [json!(true), Value::Null] {
        let mut insufficient = summary();
        insufficient["totals"]["insufficient_data"] = status;
        let snapshot = project(insufficient, time(20_000), false);
        assert!(snapshot.alignment == Alignment::SampleUnconfirmed);
        assert!(snapshot.health.is_none());
        assert!(snapshot.totals.is_none());
        assert!(snapshot.buckets.is_empty());
        assert!(snapshot.dpi.is_none());
    }
}

#[test]
fn matches_local_observations_in_half_open_buckets_and_rejects_clock_jumps() {
    for clock_jump in [false, true] {
        let mut recorder = Recorder::default();
        let mut before = time(-10_000);
        if clock_jump {
            before.observed_at_ms = Some(BOUNDARY - 15_000);
        }
        for at in [before, time(0), time(10_000)] {
            recorder.record(
                at,
                Source::Routes,
                Category::RouteChanged,
                Some(BOUNDARY),
                Value::Null,
            );
        }
        let marker = time(20_000);
        crate::incident::tests::start(&mut recorder, marker);
        let snapshot = project(summary(), marker, false);
        recorder
            .active
            .as_mut()
            .unwrap()
            .incident
            .external_radar_context = Some(Context::Cached {
            snapshot: Box::new(snapshot),
        });
        recorder.finish_due(time(20_000 + AFTER as i64));
        let incident = recorder.recent.pop_front().unwrap();
        let Some(Context::Cached { snapshot }) = incident.external_radar_context else {
            panic!("missing saved Radar snapshot");
        };
        if clock_jump {
            assert!(snapshot.alignment == Alignment::LocalTimeUncertain);
            assert!(snapshot.buckets.is_empty());
        } else {
            assert_eq!(snapshot.buckets[0].local_event_count, 1);
            assert_eq!(snapshot.buckets[0].local_event_ids, [1]);
        }
    }
}
