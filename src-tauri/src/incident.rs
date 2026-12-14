mod external_radar;
mod storage;
#[cfg(test)]
mod tests;

pub(crate) use storage::{Export, Format, Listing, Store};

use netscope::radar::{IncidentCache, Radar};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(crate) const BEFORE: u64 = 60_000;
pub(crate) const AFTER: u64 = 30_000;
const HISTORY_ROWS: usize = 12_000;
const HISTORY_BYTES: usize = 3 * 1024 * 1024;
const CAPTURE_ROWS: usize = 18_000;
const CAPTURE_BYTES: usize = 5 * 1024 * 1024;
const MAX_ROW: usize = 24 * 1024;
const RECENT_LIMIT: usize = 4;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Source {
    Interfaces,
    Routes,
    Dns,
    VpnStatus,
    VpnTraffic,
    VpnJournal,
    VpnDnsJournal,
    LocalLogs,
    User,
}

const SOURCES: [Source; 8] = [
    Source::Interfaces,
    Source::Routes,
    Source::Dns,
    Source::VpnStatus,
    Source::VpnTraffic,
    Source::VpnJournal,
    Source::VpnDnsJournal,
    Source::LocalLogs,
];

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Category {
    SourceState,
    Snapshot,
    InterfaceMeasurement,
    VpnCounters,
    StealthSurfEvent,
    InterfaceStateChanged,
    InterfaceAdded,
    InterfaceRemoved,
    RouteChanged,
    DnsConfigurationChanged,
    VpnSessionChanged,
    VpnPhaseChanged,
    VpnHealthChanged,
    SourceAvailable,
    SourceUnavailable,
    MeasurementGap,
    CounterReset,
    DiagnosticError,
    UserMarker,
}

impl Category {
    fn distinct(self) -> bool {
        matches!(self, Self::SourceState | Self::Snapshot)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Availability {
    Unknown,
    Available,
    Unavailable,
    Absent,
    Disabled,
    Limited,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Time {
    monotonic_ms: u64,
    observed_at_ms: Option<u64>,
}

fn millis(duration: Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}

fn utc_now() -> Option<u64> {
    Some(millis(SystemTime::now().duration_since(UNIX_EPOCH).ok()?))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    id: u64,
    time: Time,
    source_at_ms: Option<u64>,
    source: Source,
    category: Category,
    data: Value,
    #[serde(skip)]
    bytes: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Idle,
    Capturing,
    Completed,
    Partial,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Observation {
    category: String,
    count: usize,
    evidence: Vec<u64>,
    detail: Option<Value>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Incident {
    schema_version: u32,
    id: String,
    netscope_version: String,
    trigger: String,
    title: String,
    description: Option<String>,
    marker: Time,
    marker_event_id: u64,
    finished: Time,
    history_ms: u64,
    followup_ms: u64,
    phase: Phase,
    selected_interface: Option<u32>,
    sources: BTreeMap<Source, Availability>,
    incomplete: Vec<String>,
    baseline: Vec<Row>,
    rows: Vec<Row>,
    observations: Vec<Observation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    external_radar_context: Option<external_radar::Context>,
}

impl Incident {
    fn remove_user_text(&mut self) {
        self.title = "Network incident".into();
        self.description = None;
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    phase: Phase,
    history_ms: u64,
    buffer_rows: usize,
    buffer_bytes: usize,
    buffer_limited: bool,
    remaining_ms: u64,
    interface_ids: Vec<u32>,
    recent: Vec<Overview>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Overview {
    id: String,
    title: String,
    marker: Time,
    phase: Phase,
}

impl From<&Incident> for Overview {
    fn from(incident: &Incident) -> Self {
        Self {
            id: incident.id.clone(),
            title: incident.title.clone(),
            marker: incident.marker,
            phase: incident.phase,
        }
    }
}

struct Pending {
    incident: Incident,
    bytes: usize,
    truncated: bool,
}

impl Pending {
    fn add(&mut self, row: &Row) {
        if self.incident.rows.len() >= CAPTURE_ROWS || self.bytes + row.bytes > CAPTURE_BYTES {
            self.truncated = true;
        } else {
            self.bytes += row.bytes;
            self.incident.rows.push(row.clone());
        }
    }
}

type StateKey = (Source, Category);

#[derive(Default)]
struct History {
    rows: VecDeque<Row>,
    bytes: usize,
    baseline: BTreeMap<StateKey, Row>,
    limited_at: Option<u64>,
    resumed_at: Option<u64>,
    first_sample_after_resume: Option<u64>,
}

impl History {
    fn trim(&mut self, now: u64) {
        let first = now.saturating_sub(BEFORE);
        while let Some(row) = self.rows.front() {
            let over_limit = self.rows.len() > HISTORY_ROWS || self.bytes > HISTORY_BYTES;
            if !over_limit && row.time.monotonic_ms >= first {
                break;
            }
            let row = self.rows.pop_front().unwrap();
            self.bytes -= row.bytes;
            if over_limit && row.time.monotonic_ms >= first {
                self.limited_at = Some(row.time.monotonic_ms);
            }
            if row.category.distinct() {
                self.baseline.insert((row.source, row.category), row);
            }
        }
        if self.limited_at.is_some_and(|at| at < first) {
            self.limited_at = None;
        }
    }

    fn coverage(&self, now: u64) -> u64 {
        let since_resume = if self.resumed_at.is_some() {
            self.first_sample_after_resume
                .map_or(0, |at| now.saturating_sub(at))
        } else {
            BEFORE
        };
        now.min(BEFORE)
            .min(self.limited_at.map_or(BEFORE, |at| now.saturating_sub(at)))
            .min(since_resume)
    }

    fn bytes(&self) -> usize {
        self.bytes + self.baseline.values().map(|row| row.bytes).sum::<usize>()
    }
}

#[derive(Default)]
struct Recorder {
    history: History,
    states: BTreeMap<StateKey, Value>,
    active: Option<Pending>,
    recent: VecDeque<Incident>,
    saved: BTreeSet<String>,
    phase: Option<Phase>,
    last_id: u64,
    serial: u64,
    interface_ids: Vec<u32>,
    paused: bool,
    suspended: bool,
}

impl Recorder {
    fn next_row_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    fn record(
        &mut self,
        time: Time,
        source: Source,
        category: Category,
        source_at_ms: Option<u64>,
        data: Value,
    ) {
        self.finish_due(time);
        let key = (source, category);
        if category.distinct() && self.states.get(&key) == Some(&data) {
            return;
        }
        let mut row = Row {
            id: self.next_row_id(),
            time,
            source_at_ms,
            source,
            category,
            data,
            bytes: 0,
        };
        row.bytes = serde_json::to_vec(&row).map_or(MAX_ROW + 1, |bytes| bytes.len() + 1);
        if row.bytes > MAX_ROW {
            self.mark_limited(time);
            return;
        }
        if category.distinct() {
            self.states.insert(key, row.data.clone());
        }
        if let Some(active) = &mut self.active {
            active.add(&row);
        }
        self.history.bytes += row.bytes;
        self.history.rows.push_back(row);
        self.history.trim(time.monotonic_ms);
    }

    fn mark_limited(&mut self, time: Time) {
        self.history.trim(time.monotonic_ms);
        self.history.limited_at = Some(time.monotonic_ms);
        if let Some(active) = &mut self.active {
            active.truncated = true;
        }
    }

    fn availability(&mut self, time: Time, source: Source, state: Availability, detail: Value) {
        let data = json!({"availability": state, "detail": detail});
        let previous = self
            .states
            .get(&(source, Category::SourceState))
            .and_then(|data| {
                serde_json::from_value::<Availability>(data["availability"].clone()).ok()
            });
        self.record(time, source, Category::SourceState, None, data.clone());
        if let Some(previous) = previous.filter(|previous| *previous != state) {
            let category = if state == Availability::Available {
                Some(Category::SourceAvailable)
            } else if previous == Availability::Available {
                Some(Category::SourceUnavailable)
            } else {
                None
            };
            if let Some(category) = category {
                self.record(time, source, category, None, data);
            }
        }
    }

    fn start(
        &mut self,
        time: Time,
        run: &str,
        title: &str,
        description: &str,
        selected: Option<u32>,
        radar: IncidentCache,
    ) -> Result<String, &'static str> {
        self.finish_due(time);
        if self.suspended {
            return Err("Monitoring is waiting for Windows to resume.");
        }
        if self.paused {
            return Err("Resume monitoring before starting a capture.");
        }
        if self.active.is_some() {
            return Err("A capture is already running.");
        }
        self.history.trim(time.monotonic_ms);
        self.serial += 1;
        let id = format!("{run}-{:016x}", self.serial);
        let description: String = description.trim().chars().take(1000).collect();
        let mut title: String = title.trim().chars().take(100).collect();
        if title.is_empty() {
            title = "Network incident".into();
        }
        let mut baseline: Vec<_> = self.history.baseline.values().cloned().collect();
        baseline.sort_by_key(|row| row.id);
        let history_ms = self.history.coverage(time.monotonic_ms);
        let mut pending = Pending {
            bytes: baseline.iter().map(|row| row.bytes).sum(),
            truncated: false,
            incident: Incident {
                schema_version: 2,
                id: id.clone(),
                netscope_version: env!("CARGO_PKG_VERSION").into(),
                trigger: "manual".into(),
                title,
                description: (!description.is_empty()).then_some(description),
                marker: time,
                marker_event_id: self.last_id + 1,
                finished: time,
                history_ms,
                followup_ms: 0,
                phase: Phase::Capturing,
                selected_interface: selected
                    .filter(|id| self.interface_ids.contains(id))
                    .or_else(|| self.interface_ids.first().copied()),
                sources: BTreeMap::new(),
                incomplete: Vec::new(),
                baseline,
                rows: Vec::new(),
                observations: Vec::new(),
                external_radar_context: Some(external_radar::Context::capture(
                    radar, time, history_ms,
                )),
            },
        };
        if pending.incident.history_ms < BEFORE {
            pending.incident.incomplete.push("short_history".into());
        }
        if self
            .history
            .resumed_at
            .is_some_and(|at| time.monotonic_ms - at < BEFORE)
        {
            pending.incident.incomplete.push("monitoring_gap".into());
        }
        if self.history.limited_at.is_some() {
            pending.incident.incomplete.push("history_limit".into());
        }
        for row in &self.history.rows {
            pending.add(row);
        }
        self.active = Some(pending);
        self.phase = Some(Phase::Capturing);
        self.record(time, Source::User, Category::UserMarker, None, Value::Null);
        Ok(id)
    }

    fn finish_due(&mut self, now: Time) {
        if self
            .active
            .as_ref()
            .is_some_and(|active| now.monotonic_ms >= active.incident.marker.monotonic_ms + AFTER)
        {
            self.finish(now, false);
        }
    }

    fn finish(&mut self, now: Time, stopped: bool) {
        let Some(Pending {
            mut incident,
            truncated,
            ..
        }) = self.active.take()
        else {
            return;
        };
        let elapsed = now
            .monotonic_ms
            .saturating_sub(incident.marker.monotonic_ms);
        incident.finished = now;
        incident.followup_ms = elapsed.min(AFTER);
        if stopped {
            incident.incomplete.push("stopped_early".into());
        }
        if elapsed > AFTER + 1000 {
            incident.incomplete.push("completion_delayed".into());
        }
        if truncated {
            incident.incomplete.push("capture_limit".into());
        }

        incident.sources = SOURCES
            .into_iter()
            .map(|source| (source, Availability::Unknown))
            .collect();
        let mut affected = BTreeMap::new();
        for row in incident.baseline.iter().chain(&incident.rows) {
            if row.category == Category::SourceState
                && let Ok(state) =
                    serde_json::from_value::<Availability>(row.data["availability"].clone())
            {
                incident.sources.insert(row.source, state);
                if state != Availability::Available && state != Availability::Unknown {
                    affected.insert(row.source, ());
                }
            }
            if row.category == Category::MeasurementGap {
                affected.insert(row.source, ());
            }
        }
        for (source, state) in &incident.sources {
            if *state != Availability::Available {
                affected.insert(*source, ());
            }
        }
        for source in affected.keys() {
            let name = serde_json::to_value(source).unwrap();
            incident
                .incomplete
                .push(format!("coverage_{}", name.as_str().unwrap()));
        }

        let observed = incident.rows.iter().any(|row| row.source != Source::User)
            || incident
                .baseline
                .iter()
                .any(|row| row.category == Category::Snapshot);
        incident.phase = if !observed {
            incident.incomplete.push("no_telemetry".into());
            Phase::Failed
        } else if incident.incomplete.is_empty() {
            Phase::Completed
        } else {
            Phase::Partial
        };
        incident.observations = summarize(&incident);
        external_radar::match_local_events(&mut incident);
        self.phase = Some(incident.phase);
        self.recent.push_front(incident);
        if self.recent.len() > RECENT_LIMIT
            && let Some(expired) = self.recent.pop_back()
        {
            self.saved.remove(&expired.id);
        }
    }
}

fn summarize(incident: &Incident) -> Vec<Observation> {
    let mut groups = BTreeMap::<Category, Vec<u64>>::new();
    for row in &incident.rows {
        if matches!(
            row.category,
            Category::InterfaceStateChanged
                | Category::InterfaceAdded
                | Category::InterfaceRemoved
                | Category::RouteChanged
                | Category::DnsConfigurationChanged
                | Category::VpnSessionChanged
                | Category::VpnPhaseChanged
                | Category::VpnHealthChanged
                | Category::SourceUnavailable
                | Category::DiagnosticError
                | Category::MeasurementGap
                | Category::CounterReset
        ) {
            groups.entry(row.category).or_default().push(row.id);
        }
    }
    let mut observations: Vec<_> = groups
        .into_iter()
        .map(|(category, evidence)| Observation {
            category: serde_json::to_value(category)
                .unwrap()
                .as_str()
                .unwrap()
                .into(),
            count: evidence.len(),
            evidence,
            detail: None,
        })
        .collect();

    for direction in ["receive", "transmit"] {
        let key = format!("{direction}BytesPerSecond");
        let rate = |row: &Row| row.data["rates"][&key].as_f64().map(|rate| (row.id, rate));
        let selected = |row: &&Row| {
            row.category == Category::InterfaceMeasurement
                && row.data["interface"].as_u64() == incident.selected_interface.map(u64::from)
        };
        let before = incident
            .rows
            .iter()
            .filter(selected)
            .filter(|row| row.id < incident.marker_event_id)
            .filter_map(rate)
            .next_back();
        let after = incident
            .rows
            .iter()
            .filter(selected)
            .filter(|row| row.id > incident.marker_event_id)
            .filter_map(rate)
            .next_back();
        if let Some(((first_id, first), (last_id, last))) = before.zip(after)
            && last > 0.0
            && last < first
        {
            observations.push(Observation {
                category: "interface_rate_decreased".into(), count: 1, evidence: vec![first_id, last_id],
                detail: Some(json!({"direction": direction, "beforeBytesPerSecond": first, "afterBytesPerSecond": last})),
            });
        }
    }
    observations
}

#[derive(Clone)]
pub(crate) struct Engine {
    epoch: Instant,
    run: String,
    recorder: Arc<Mutex<Recorder>>,
    radar: Option<Arc<Radar<crate::monitoring::State>>>,
}

impl Engine {
    pub(crate) fn new(radar: Option<Arc<Radar<crate::monitoring::State>>>) -> Self {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        Self {
            epoch: Instant::now(),
            run: format!("{time:032x}-{:08x}", std::process::id()),
            recorder: Arc::default(),
            radar,
        }
    }

    fn lock(&self) -> (MutexGuard<'_, Recorder>, Time) {
        let recorder = self
            .recorder
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let time = Time {
            monotonic_ms: millis(self.epoch.elapsed()),
            observed_at_ms: utc_now(),
        };
        (recorder, time)
    }

    pub(crate) fn observe(&self, write: impl FnOnce(&mut Batch<'_>)) {
        let (mut recorder, time) = self.lock();
        recorder.finish_due(time);
        write(&mut Batch {
            recorder: &mut recorder,
            time,
        });
    }

    pub(crate) fn start(
        &self,
        title: &str,
        description: &str,
        selected: Option<u32>,
    ) -> Result<String, &'static str> {
        // Monitoring boundaries take the lifecycle lock before the recorder lock.
        let radar = self
            .radar
            .as_ref()
            .map_or(IncidentCache::Disabled, |radar| radar.incident_cache());
        let (mut recorder, time) = self.lock();
        recorder.start(time, &self.run, title, description, selected, radar)
    }

    pub(crate) fn set_paused(&self, paused: bool) -> Result<(), &'static str> {
        let (mut recorder, now) = self.lock();
        recorder.finish_due(now);
        if recorder.active.is_some() {
            return Err("Stop the current capture before pausing monitoring.");
        }
        recorder.paused = paused;
        recorder.interface_ids.clear();
        if !paused {
            recorder.history.resumed_at = Some(now.monotonic_ms);
            recorder.history.first_sample_after_resume = None;
        }
        for source in SOURCES {
            recorder.availability(now, source, Availability::Unknown, Value::Null);
        }
        recorder.record(
            now,
            Source::Interfaces,
            Category::MeasurementGap,
            None,
            json!({"reason": if paused { "monitoring_paused" } else { "monitoring_resumed" }}),
        );
        Ok(())
    }

    #[cfg(any(windows, test))]
    pub(crate) fn power_boundary(&self, suspended: bool) {
        let (mut recorder, now) = self.lock();
        recorder.suspended = suspended;
        if let Some(active) = &mut recorder.active {
            active.incident.incomplete.push("system_sleep".into());
            recorder.finish(now, false);
        }
        recorder.interface_ids.clear();
        recorder.history.resumed_at = Some(now.monotonic_ms);
        recorder.history.first_sample_after_resume = None;
        for source in SOURCES {
            recorder.availability(now, source, Availability::Unknown, Value::Null);
        }
        recorder.record(
            now,
            Source::Interfaces,
            Category::MeasurementGap,
            None,
            json!({"reason": if suspended { "system_suspended" } else { "system_resumed" }}),
        );
    }

    pub(crate) fn stop(&self) -> Result<(), &'static str> {
        let (mut recorder, time) = self.lock();
        recorder.finish_due(time);
        if recorder.active.is_none() {
            return Err("No capture is running.");
        }
        recorder.finish(time, true);
        Ok(())
    }

    pub(crate) fn status(&self) -> Status {
        let (mut recorder, now) = self.lock();
        recorder.finish_due(now);
        recorder.history.trim(now.monotonic_ms);
        let remaining_ms = recorder.active.as_ref().map_or(0, |active| {
            (active.incident.marker.monotonic_ms + AFTER).saturating_sub(now.monotonic_ms)
        });
        Status {
            phase: recorder.phase.unwrap_or(Phase::Idle),
            remaining_ms,
            history_ms: if recorder.paused {
                0
            } else {
                recorder.history.coverage(now.monotonic_ms)
            },
            buffer_rows: recorder.history.rows.len() + recorder.history.baseline.len(),
            buffer_bytes: recorder.history.bytes(),
            buffer_limited: recorder.history.limited_at.is_some(),
            interface_ids: recorder.interface_ids.clone(),
            recent: recorder.recent.iter().map(Overview::from).collect(),
        }
    }

    pub(crate) fn is_capturing(&self) -> bool {
        let (mut recorder, now) = self.lock();
        recorder.finish_due(now);
        recorder.active.is_some()
    }

    pub(crate) fn has_unsaved_capture(&self) -> bool {
        let (mut recorder, now) = self.lock();
        recorder.finish_due(now);
        recorder.active.is_some()
            || recorder
                .recent
                .iter()
                .any(|capture| !recorder.saved.contains(&capture.id))
    }

    pub(crate) fn mark_saved(&self, id: &str, saved: bool) {
        let (mut recorder, _) = self.lock();
        if saved && recorder.recent.iter().any(|capture| capture.id == id) {
            recorder.saved.insert(id.to_owned());
        } else {
            recorder.saved.remove(id);
        }
    }

    pub(crate) fn completed_with_full_coverage(&self) -> bool {
        self.lock().0.phase == Some(Phase::Completed)
    }

    pub(crate) fn get(&self, id: &str) -> Option<Incident> {
        let (mut recorder, time) = self.lock();
        recorder.finish_due(time);
        recorder
            .recent
            .iter()
            .find(|incident| incident.id == id)
            .cloned()
    }
}

pub(crate) struct Batch<'a> {
    recorder: &'a mut Recorder,
    time: Time,
}

impl Batch<'_> {
    pub(crate) fn system_sample(&mut self) {
        let history = &mut self.recorder.history;
        if history.resumed_at.is_some() {
            history
                .first_sample_after_resume
                .get_or_insert(self.time.monotonic_ms);
        }
    }

    pub(crate) fn row(
        &mut self,
        source: Source,
        category: Category,
        source_at_ms: Option<u64>,
        data: Value,
    ) {
        self.recorder
            .record(self.time, source, category, source_at_ms, data);
    }

    pub(crate) fn source(&mut self, source: Source, state: Availability, detail: Value) {
        self.recorder.availability(self.time, source, state, detail);
    }

    pub(crate) fn interfaces(&mut self, ids: Vec<u32>) {
        self.recorder.interface_ids = ids;
    }

    pub(crate) fn limited(&mut self) {
        self.recorder.mark_limited(self.time);
    }
}
