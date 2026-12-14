use super::{Category, Incident, Source, Time, millis, storage::wire};
use netscope::radar::{
    self, Country, Data, Field, Health, IncidentCache, NetworkFilter, NetworkType, Rate,
    RegionCode, Scope, Sufficiency, Window,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt::Write, num::NonZeroU32, time::UNIX_EPOCH};

#[cfg(test)]
mod tests;

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(super) enum Context {
    Disabled,
    NoCache,
    Unavailable,
    ViewOnly,
    Expired,
    Cached { snapshot: Box<Snapshot> },
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    requested_scope: ScopeView,
    returned_scope: ScopeView,
    location_redacted: bool,
    window: Window,
    updated_at_ms: Option<u64>,
    #[serde(flatten)]
    cache: CacheMetadata,
    sufficiency: Sufficiency,
    min_reporters: Option<NonZeroU32>,
    health: Option<Health>,
    totals: Option<Metrics>,
    alignment: Alignment,
    buckets: Vec<Bucket>,
    dpi: Option<Dpi>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CacheMetadata {
    received_at_ms: Option<u64>,
    http_date_ms: Option<u64>,
    cache_age_ms: u64,
    stale: bool,
    refresh_failed: bool,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ScopeKind {
    Summary,
    Region,
    Isp,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScopeView {
    kind: ScopeKind,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    country: Field<Country>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    region: Field<RegionCode>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    asn: Field<NonZeroU32>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    net_type: Field<NetworkType>,
}

impl ScopeView {
    fn new(kind: ScopeKind) -> Self {
        Self {
            kind,
            country: Field::Missing,
            region: Field::Missing,
            asn: Field::Missing,
            net_type: Field::Missing,
        }
    }

    fn redact(&mut self) {
        self.country = Field::Missing;
        self.region = Field::Missing;
        self.asn = Field::Missing;
    }
}

fn scope_views(scope: &Scope, data: &Data) -> Option<(ScopeView, ScopeView, bool)> {
    fn filter<T: Clone>(value: &Option<T>) -> Field<T> {
        value.clone().map_or(Field::Null, Field::Value)
    }

    let (requested, returned, confirmed) = match (scope, data) {
        (Scope::Summary { country, .. }, Data::Summary(data)) => {
            let mut requested = ScopeView::new(ScopeKind::Summary);
            let mut returned = requested.clone();
            requested.country = filter(country);
            returned.country = data.country_code.clone();
            let confirmed = requested.country == returned.country;
            (requested, returned, confirmed)
        }
        (
            Scope::Region {
                region,
                asn,
                net_type,
                ..
            },
            Data::Region(data),
        ) => {
            let mut requested = ScopeView::new(ScopeKind::Region);
            let mut returned = requested.clone();
            requested.region = Field::Value(region.clone());
            requested.asn = filter(asn);
            requested.net_type = Field::Value(match net_type {
                NetworkFilter::All => NetworkType::All,
                NetworkFilter::Mobile => NetworkType::Mobile,
                NetworkFilter::Fixed => NetworkType::Fixed,
            });
            returned.country = data.region.country_code.clone();
            returned.region = Field::Value(data.region.region_code.clone());
            returned.asn = data.asn.clone();
            returned.net_type = data.net_type.clone();
            let confirmed = requested.region == returned.region
                && requested.asn == returned.asn
                && requested.net_type == returned.net_type;
            (requested, returned, confirmed)
        }
        (
            Scope::Isp {
                asn,
                country,
                region,
                ..
            },
            Data::Isp(data),
        ) => {
            let mut requested = ScopeView::new(ScopeKind::Isp);
            let mut returned = requested.clone();
            requested.asn = Field::Value(*asn);
            requested.country = filter(country);
            requested.region = filter(region);
            returned.asn = Field::Value(data.isp.asn);
            returned.country = data.country_code.clone();
            returned.region = data.region_code.clone();
            let confirmed = requested.asn == returned.asn
                && requested.country == returned.country
                && requested.region == returned.region;
            (requested, returned, confirmed)
        }
        _ => return None,
    };
    Some((requested, returned, confirmed))
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
struct Count(u64);

impl TryFrom<String> for Count {
    type Error = std::num::ParseIntError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse().map(Self)
    }
}

impl From<Count> for String {
    fn from(value: Count) -> Self {
        value.0.to_string()
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Metrics {
    samples: Option<Count>,
    reporters: Option<Count>,
    success_rate_pct: Option<Rate>,
    p50_latency_ms: Option<f64>,
}

fn value<T: Copy>(field: &Field<T>) -> Option<T> {
    match field {
        Field::Value(value) => Some(*value),
        _ => None,
    }
}

impl From<&radar::Metrics> for Metrics {
    fn from(metrics: &radar::Metrics) -> Self {
        Self {
            samples: value(&metrics.samples).map(Count),
            reporters: value(&metrics.reporters).map(Count),
            success_rate_pct: value(&metrics.success_rate),
            p50_latency_ms: value(&metrics.p50_latency_ms)
                .filter(|latency| latency.is_finite() && *latency >= 0.0),
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Alignment {
    SampleUnconfirmed,
    ScopeUnconfirmed,
    LocalTimeUncertain,
    NoOverlap,
    Overlap,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Bucket {
    start_ms: u64,
    end_ms: u64,
    metrics: Metrics,
    local_event_count: usize,
    local_event_ids: Vec<u64>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Dpi {
    semantics: DpiSemantics,
    symptoms: Vec<DpiSymptom>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum DpiSemantics {
    UnconfirmedWindowScopeAndThreshold,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DpiSymptom {
    symptom: Symptom,
    count: Count,
    share_pct: Rate,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Symptom {
    Timeout,
    Other,
    UdpFailure,
    TlsSniReset,
}

impl Symptom {
    const KNOWN: [(Self, &'static str); 4] = [
        (Self::Timeout, "timeout"),
        (Self::Other, "other"),
        (Self::UdpFailure, "udp_failure"),
        (Self::TlsSniReset, "tls_sni_reset"),
    ];
}

impl Context {
    pub(super) fn capture(cache: IncidentCache, marker: Time, history_ms: u64) -> Self {
        match cache {
            IncidentCache::Disabled => Self::Disabled,
            IncidentCache::Empty => Self::NoCache,
            IncidentCache::Unavailable => Self::Unavailable,
            IncidentCache::ViewOnly => Self::ViewOnly,
            IncidentCache::Expired => Self::Expired,
            IncidentCache::Cached {
                observation,
                age,
                stale,
                refresh_failed,
            } => {
                let radar::Request::Analytics(scope) = &observation.requested else {
                    return Self::Unavailable;
                };
                let utc_ms =
                    |time: std::time::SystemTime| time.duration_since(UNIX_EPOCH).ok().map(millis);
                Snapshot::project(
                    scope,
                    &observation.data,
                    CacheMetadata {
                        received_at_ms: utc_ms(observation.received_at),
                        http_date_ms: observation.server_date.and_then(utc_ms),
                        cache_age_ms: millis(age),
                        stale,
                        refresh_failed,
                    },
                    marker,
                    history_ms,
                )
                .map_or(Self::Unavailable, |snapshot| Self::Cached {
                    snapshot: Box::new(snapshot),
                })
            }
        }
    }

    pub(super) fn redact(&mut self) {
        if let Self::Cached { snapshot } = self {
            snapshot.requested_scope.redact();
            snapshot.returned_scope.redact();
            snapshot.location_redacted = true;
        }
    }
}

pub(super) fn match_local_events(incident: &mut Incident) {
    let Some(Context::Cached { snapshot }) = &mut incident.external_radar_context else {
        return;
    };
    if snapshot.buckets.is_empty() {
        return;
    }
    let marker = incident.marker;
    let utc = marker
        .observed_at_ms
        .expect("aligned buckets require a UTC marker");
    let lower = marker.monotonic_ms.saturating_sub(incident.history_ms);
    let history = incident
        .rows
        .iter()
        .filter(|row| (lower..=marker.monotonic_ms).contains(&row.time.monotonic_ms));
    if history.clone().any(|row| {
        row.time.observed_at_ms.is_some_and(|observed| {
            utc.saturating_sub(marker.monotonic_ms - row.time.monotonic_ms)
                .abs_diff(observed)
                > 1000
        })
    }) {
        snapshot.alignment = Alignment::LocalTimeUncertain;
        snapshot.buckets.clear();
        return;
    }
    for bucket in &mut snapshot.buckets {
        for event in history.clone().filter(|row| {
            row.source != Source::User
                && !matches!(
                    row.category,
                    Category::SourceState
                        | Category::Snapshot
                        | Category::InterfaceMeasurement
                        | Category::VpnCounters
                )
                && row
                    .time
                    .observed_at_ms
                    .is_some_and(|time| (bucket.start_ms..bucket.end_ms).contains(&time))
        }) {
            bucket.local_event_count += 1;
            if bucket.local_event_ids.len() < 32 {
                bucket.local_event_ids.push(event.id);
            }
        }
    }
}

impl Snapshot {
    fn project(
        scope: &Scope,
        data: &Data,
        cache: CacheMetadata,
        marker: Time,
        history_ms: u64,
    ) -> Option<Self> {
        let (requested_scope, returned_scope, confirmed) = scope_views(scope, data)?;
        let analytics = data.analytics()?;
        let sufficiency = analytics.totals.sufficiency();
        let sufficient = sufficiency == Sufficiency::ReportedSufficient;
        let dpi = match (&analytics.dpi_profile, sufficient) {
            (Field::Value(profile), true) => Some(Dpi {
                semantics: DpiSemantics::UnconfirmedWindowScopeAndThreshold,
                symptoms: Symptom::KNOWN
                    .into_iter()
                    .filter_map(|(symptom, name)| {
                        let mut rows = profile.rows.iter().filter(|row| row.symptom == name);
                        let row = rows.next()?;
                        rows.next().is_none().then_some(DpiSymptom {
                            symptom,
                            count: Count(row.count),
                            share_pct: row.share_pct,
                        })
                    })
                    .collect(),
            }),
            _ => None,
        };
        let mut snapshot = Self {
            requested_scope,
            returned_scope,
            location_redacted: false,
            window: analytics.window,
            updated_at_ms: value(&analytics.updated_at).and_then(|secs| secs.checked_mul(1000)),
            cache,
            sufficiency,
            min_reporters: value(&analytics.min_reporters),
            health: analytics.totals.effective_health(),
            totals: sufficient.then(|| Metrics::from(&analytics.totals.metrics)),
            alignment: if !sufficient {
                Alignment::SampleUnconfirmed
            } else if !confirmed {
                Alignment::ScopeUnconfirmed
            } else {
                Alignment::NoOverlap
            },
            buckets: Vec::new(),
            dpi,
        };
        if snapshot.alignment == Alignment::NoOverlap {
            snapshot.select_buckets(analytics, marker, history_ms);
        }
        Some(snapshot)
    }

    fn select_buckets(&mut self, analytics: &radar::Analytics, marker: Time, history_ms: u64) {
        let (Some(marker_utc), Some(received)) = (marker.observed_at_ms, self.cache.received_at_ms)
        else {
            self.alignment = Alignment::LocalTimeUncertain;
            return;
        };
        let Field::Value(timeline) = &analytics.timeline else {
            return;
        };
        let cutoff = [
            Some(marker_utc),
            Some(received),
            self.cache.http_date_ms,
            self.updated_at_ms,
        ]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(marker_utc);
        let width = match self.window {
            Window::Hour | Window::SixHours => 900_000,
            _ => 3_600_000,
        };
        let lower = marker_utc.saturating_sub(history_ms);
        let mut unique = BTreeMap::new();
        for row in timeline {
            let Some(start_ms) = row.bucket_start.checked_mul(1000) else {
                continue;
            };
            let Some(end_ms) = start_ms.checked_add(width) else {
                continue;
            };
            if start_ms % width != 0 || start_ms >= marker_utc || end_ms > cutoff || end_ms <= lower
            {
                continue;
            }
            unique
                .entry(start_ms)
                .and_modify(|entry| *entry = None)
                .or_insert_with(|| {
                    Some(Bucket {
                        start_ms,
                        end_ms,
                        metrics: (&row.metrics).into(),
                        local_event_count: 0,
                        local_event_ids: Vec::new(),
                    })
                });
        }
        self.buckets.extend(unique.into_values().flatten());
        if !self.buckets.is_empty() {
            self.alignment = Alignment::Overlap;
        }
    }
}

pub(super) fn write_markdown(out: &mut String, context: Option<&Context>) {
    fn shown(value: Option<impl ToString>) -> String {
        value.map_or_else(|| "—".into(), |value| value.to_string())
    }

    fn metrics(values: &Metrics) -> String {
        format!(
            "{} samples · {} reporters · {} success (%) · {} median latency (ms)",
            shown(values.samples.map(String::from)),
            shown(values.reporters.map(String::from)),
            shown(values.success_rate_pct.map(Rate::percent)),
            shown(values.p50_latency_ms),
        )
    }

    out.push_str("\n## External Radar Context\n\n");
    let snapshot = match context {
        Some(Context::Cached { snapshot }) => snapshot,
        other => {
            let status = match other {
                None => "External Radar context was unavailable in this incident schema.",
                Some(Context::Disabled) => "Radar was off at capture.",
                Some(Context::NoCache) => {
                    "No Radar snapshot for the selected scope was cached at capture."
                }
                Some(Context::Unavailable) => "Radar was unavailable at capture.",
                Some(Context::ViewOnly) => {
                    "Server cache policy restricted the snapshot to the Dashboard."
                }
                Some(Context::Expired) => {
                    "Server cache policy prevented reuse of the expired snapshot."
                }
                Some(Context::Cached { .. }) => unreachable!(),
            };
            writeln!(out, "{status}").unwrap();
            return;
        }
    };
    writeln!(
        out,
        "- Requested / returned scope: `{}` / `{}`\n- Requested / returned network type: {} / {}\n- Aggregation: `{}`\n- Snapshot at capture: {}{} (cache age {} ms)\n- Received / HTTP Date / server updated_at (Unix UTC ms): {} / {} / {}\n- Sample: `{}` · minimum reporters {}",
        wire(snapshot.requested_scope.kind), wire(snapshot.returned_scope.kind),
        shown(value(&snapshot.requested_scope.net_type).map(wire)),
        shown(value(&snapshot.returned_scope.net_type).map(wire)), wire(snapshot.window),
        if snapshot.cache.stale { "stale" } else { "fresh copy" },
        if snapshot.cache.refresh_failed { ", last refresh failed" } else { "" },
        snapshot.cache.cache_age_ms,
        shown(snapshot.cache.received_at_ms), shown(snapshot.cache.http_date_ms), shown(snapshot.updated_at_ms),
        wire(snapshot.sufficiency), shown(snapshot.min_reporters),
    )
    .unwrap();
    if snapshot.location_redacted {
        out.push_str("- Country, region and ASN omitted for export privacy. Aggregates and times can still be identifying.\n");
    }
    if let Some(totals) = &snapshot.totals {
        writeln!(
            out,
            "- Aggregates: {} · health {}",
            metrics(totals),
            shown(snapshot.health.map(wire)),
        )
        .unwrap();
    }
    writeln!(out, "- Time alignment: `{}`", wire(snapshot.alignment)).unwrap();
    for bucket in &snapshot.buckets {
        let ids = bucket
            .local_event_ids
            .iter()
            .map(|id| format!("#{id}"))
            .collect::<Vec<_>>();
        writeln!(
            out,
            "- UTC bucket `[{}, {})` ms · {} · {} local events{}",
            bucket.start_ms,
            bucket.end_ms,
            metrics(&bucket.metrics),
            bucket.local_event_count,
            if ids.is_empty() {
                String::new()
            } else {
                format!(" (records {})", ids.join(", "))
            },
        )
        .unwrap();
    }
    out.push_str("\nAn overlap compares observed times for the selected Radar scope. The local network's membership and the cause of the incident are unknown.\n");
    if let Some(dpi) = &snapshot.dpi {
        out.push_str("\n### DPI symptoms\n\nRadar reports these symptoms with unconfirmed aggregation window, scope and threshold.\n");
        for row in &dpi.symptoms {
            writeln!(
                out,
                "- `{}` · {} · {}%",
                wire(row.symptom),
                row.count.0,
                row.share_pct.percent(),
            )
            .unwrap();
        }
    }
}
