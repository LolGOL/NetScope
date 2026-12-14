mod incident_feed;
mod install;
mod logs;
mod mcp;
mod project;
#[cfg(test)]
mod tests;

use crate::{
    incident::{Category, Engine as IncidentEngine, Source as IncidentSource},
    monitoring,
};
use mcp::Error;
use serde::Serialize;
use serde_json::json;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const STATUS_PERIOD: Duration = Duration::from_secs(2);
const TRAFFIC_PERIOD: Duration = Duration::from_millis(1500);
const LOG_PERIOD: Duration = Duration::from_secs(8);
const LOG_FRESHNESS: Duration = Duration::from_secs(20);
const LOCAL_LOG_PERIOD: Duration = Duration::from_secs(5);
const DISCOVERY_PERIOD: Duration = Duration::from_secs(30);
const MAX_RETRY: Duration = Duration::from_secs(60);
const EVENT_LIMIT: usize = 120;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Availability {
    #[default]
    Checking,
    NotInstalled,
    CliMissing,
    Unavailable,
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum EventKind {
    SessionChanged,
    Disconnected,
    StatusChanged,
    SourceAvailable,
    SourceUnavailable,
    CountersReset,
    MeasurementGap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum DiagnosticKind {
    DnsTimeout,
    DnsEmptyResponse,
    ConnectionReset,
    Eof,
    TransportError,
    Reconnect,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum DiagnosticSource {
    Xray,
    Ferrum,
    SingBoxTun,
    VendorJournal,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    phase: Option<&'static str>,
    health: Option<&'static str>,
    engine: Option<&'static str>,
    client_version: Option<String>,
    engine_version: Option<String>,
    mode: Option<&'static str>,
    transport: Option<&'static str>,
    generation: Option<String>,
    connected_at_ms: Option<u64>,
    mtu: Option<u16>,
    tun_stack: Option<&'static str>,
    kill_switch_blocking: Option<bool>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    mtu: Option<u16>,
    mtu_auto: Option<bool>,
    tun_stack: Option<&'static str>,
    kill_switch: Option<bool>,
}

#[derive(Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Counters {
    #[serde(serialize_with = "serialize_counter")]
    up: Option<u64>,
    #[serde(serialize_with = "serialize_counter")]
    down: Option<u64>,
    #[serde(serialize_with = "serialize_counter")]
    direct_up: Option<u64>,
    #[serde(serialize_with = "serialize_counter")]
    direct_down: Option<u64>,
}

fn serialize_counter<S: serde::Serializer>(
    counter: &Option<u64>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    counter.map(|v| v.to_string()).serialize(serializer)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TrafficPoint {
    at_ms: u64,
    values: Counters,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    at_ms: u64,
    kind: EventKind,
    phase: Option<&'static str>,
    health: Option<&'static str>,
    engine: Option<&'static str>,
    generation: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Diagnostic {
    at_ms: u64,
    source: DiagnosticSource,
    kind: DiagnosticKind,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RouteEntry {
    at_ms: u64,
    route: Option<&'static str>,
    engine: Option<&'static str>,
    error: Option<DiagnosticKind>,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct JournalStatus {
    enabled: Option<bool>,
    received: usize,
    matched: Option<u64>,
    uncertain: bool,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Stamp {
    last_success_at_ms: Option<u64>,
    duration_ms: Option<f64>,
    error: Option<Error>,
    stale: bool,
    #[serde(skip)]
    last_success: Option<Instant>,
}

impl Stamp {
    fn record<T>(&mut self, start: Instant, result: &Result<T, Error>) {
        self.duration_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
        self.error = result.as_ref().err().copied();
        if result.is_ok() {
            self.last_success = Some(Instant::now());
            self.last_success_at_ms = Some(wall_time_ms());
        }
    }

    fn check(&mut self, period: Duration) {
        self.stale =
            self.error.is_some() || self.last_success.is_none_or(|last| last.elapsed() > period);
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    paused: bool,
    availability: Availability,
    mcp_version: Option<&'static str>,
    mcp_error: Option<Error>,
    installed_version: Option<String>,
    status: Option<Status>,
    status_source: Stamp,
    settings: Option<Settings>,
    settings_source: Stamp,
    traffic_source: Stamp,
    traffic_totals: Option<Counters>,
    traffic_since_ms: Option<u64>,
    traffic_split: Option<bool>,
    history: Vec<TrafficPoint>,
    events: VecDeque<Event>,
    diagnostics: Vec<Diagnostic>,
    routes: Vec<RouteEntry>,
    connection_log: JournalStatus,
    connection_source: Stamp,
    dns_log: JournalStatus,
    dns_source: Stamp,
    local_logs_readable: usize,
    #[serde(skip)]
    notices: Option<Vec<incident_feed::Notice>>,
    #[serde(skip)]
    incident_session_initialized: bool,
    #[serde(skip)]
    traffic_generation: Option<String>,
    #[serde(skip)]
    traffic_observed_source_ms: Option<u64>,
    #[serde(skip)]
    resumed_at_ms: Option<u64>,
}

impl Snapshot {
    fn freshness(&mut self) {
        self.status_source.check(Duration::from_secs(6));
        self.traffic_source.check(Duration::from_secs(5));
        self.settings_source.check(Duration::from_secs(120));
        self.connection_source.check(LOG_FRESHNESS);
        self.dns_source.check(LOG_FRESHNESS);
        if self.availability != Availability::Ready {
            self.status_source.stale = true;
            self.traffic_source.stale = true;
            self.settings_source.stale = true;
            self.connection_source.stale = true;
            self.dns_source.stale = true;
        }
    }

    fn event(&mut self, kind: EventKind) {
        let status = self.status.as_ref();
        if self.events.len() >= EVENT_LIMIT {
            self.events.pop_front();
        }
        self.events.push_back(Event {
            at_ms: wall_time_ms(),
            kind,
            phase: status.and_then(|v| v.phase),
            health: status.and_then(|v| v.health),
            engine: status.and_then(|v| v.engine),
            generation: status.and_then(|v| v.generation.clone()),
        });
        let mapped = match kind {
            EventKind::SessionChanged | EventKind::Disconnected => {
                Some((IncidentSource::VpnStatus, Category::VpnSessionChanged))
            }
            EventKind::CountersReset => Some((IncidentSource::VpnTraffic, Category::CounterReset)),
            EventKind::MeasurementGap => {
                Some((IncidentSource::VpnTraffic, Category::MeasurementGap))
            }
            _ => None,
        };
        if let (Some(pending), Some((source, category))) = (&mut self.notices, mapped) {
            pending.push(incident_feed::Notice(
                source,
                category,
                None,
                json!({
                    "kind": kind, "phase": status.and_then(|value| value.phase),
                    "generation": status.and_then(|value| value.generation.as_deref()),
                }),
            ));
        }
    }

    fn diagnostic(&mut self, source: DiagnosticSource, kind: DiagnosticKind, at_ms: u64) {
        self.diagnostics.push(Diagnostic {
            at_ms,
            source,
            kind,
        });
    }

    fn set_availability(&mut self, availability: Availability, error: Option<Error>) {
        let previous = std::mem::replace(&mut self.availability, availability);
        self.mcp_error = error;
        if availability != Availability::Ready {
            self.mcp_version = None;
        }
        if previous != availability {
            if availability == Availability::Ready {
                self.event(EventKind::SourceAvailable);
            } else if previous == Availability::Ready || availability == Availability::Unavailable {
                self.event(EventKind::SourceUnavailable);
            }
        }
    }
}

enum Reading {
    Status,
    Traffic,
    Settings,
    Connections,
    Dns,
}

enum Measurement {
    Status(Status),
    Traffic(Option<project::Traffic>),
    Settings(Settings),
    Connections(serde_json::Value),
    Dns(serde_json::Value),
}

trait VpnTelemetry {
    async fn measure(&mut self, reading: &Reading) -> Result<Measurement, Error>;
}

impl VpnTelemetry for mcp::Mcp {
    async fn measure(&mut self, reading: &Reading) -> Result<Measurement, Error> {
        use mcp::Read;
        Ok(match reading {
            Reading::Status => {
                Measurement::Status(project::status(&self.read(Read::Status).await?)?)
            }
            Reading::Traffic => {
                Measurement::Traffic(project::traffic(&self.read(Read::Traffic).await?)?)
            }
            Reading::Settings => {
                Measurement::Settings(project::settings(&self.read(Read::Settings).await?)?)
            }
            Reading::Connections => Measurement::Connections(self.read(Read::Connections).await?),
            Reading::Dns => Measurement::Dns(self.read(Read::Dns).await?),
        })
    }
}

#[derive(Default)]
struct Tracker {
    previous: Option<(String, u64, Counters)>,
    gap: bool,
    was_connected: bool,
}

impl Tracker {
    fn status(&mut self, snapshot: &mut Snapshot, next: Status) -> bool {
        let previous = snapshot.status.replace(next);
        let next = snapshot.status.as_ref().expect("status set");
        let changed = |a: Option<&str>, b: Option<&str>| a.zip(b).is_some_and(|(a, b)| a != b);
        let connected = next.phase == Some("connected");
        let down = matches!(next.phase, Some("disconnected" | "idle" | "stopped"));
        let disconnected = down && self.was_connected;
        let new_session = (connected && !self.was_connected)
            || previous.as_ref().is_some_and(|old| {
                changed(next.generation.as_deref(), old.generation.as_deref())
                    || next
                        .connected_at_ms
                        .zip(old.connected_at_ms)
                        .is_some_and(|(a, b)| a != b)
                    || changed(next.engine, old.engine)
            });
        if connected || down {
            self.was_connected = connected;
        }
        let status_changed = previous
            .as_ref()
            .is_some_and(|old| changed(next.phase, old.phase) || changed(next.health, old.health));
        if new_session || disconnected {
            self.previous = None;
            snapshot.traffic_totals = None;
            snapshot.traffic_since_ms = None;
            snapshot.traffic_split = None;
            snapshot.history.clear();
            snapshot.settings = None;
            snapshot.settings_source = Stamp::default();
        }
        if disconnected {
            snapshot.event(EventKind::Disconnected);
        } else if new_session {
            snapshot.event(EventKind::SessionChanged);
        } else if status_changed {
            snapshot.event(EventKind::StatusChanged);
        }
        new_session || disconnected
    }

    fn gap(&mut self, snapshot: &mut Snapshot) {
        self.previous = None;
        if !self.gap {
            snapshot.event(EventKind::MeasurementGap);
            self.gap = true;
        }
    }

    fn traffic(&mut self, snapshot: &mut Snapshot, data: Option<project::Traffic>) {
        let Some(data) = data else {
            self.gap(snapshot);
            snapshot.traffic_totals = None;
            snapshot.traffic_split = None;
            snapshot.traffic_since_ms = None;
            snapshot.history.clear();
            return;
        };
        if snapshot
            .status
            .as_ref()
            .and_then(|s| s.generation.as_ref())
            .zip(data.generation.as_ref())
            .is_some_and(|(status, traffic)| status != traffic)
        {
            self.gap(snapshot);
            snapshot.traffic_totals = None;
            snapshot.traffic_split = None;
            snapshot.traffic_since_ms = None;
            snapshot.history.clear();
            return;
        }
        snapshot.traffic_generation = data.generation.clone();
        let baseline = data
            .generation
            .zip(data.since_ms)
            .map(|(generation, since)| (generation, since, data.totals));
        if self
            .previous
            .as_ref()
            .zip(baseline.as_ref())
            .is_some_and(|(old, new)| old.0 == new.0 && (old.1 != new.1 || new.2.decreased(old.2)))
        {
            snapshot.event(EventKind::CountersReset);
        }
        self.previous = baseline;
        self.gap = false;
        snapshot.traffic_observed_source_ms = data.now_ms;
        snapshot.traffic_totals = Some(data.totals);
        snapshot.traffic_since_ms = data.since_ms;
        snapshot.traffic_split = data.split;
        snapshot.history = data.samples;
        if let Some(resumed) = snapshot.resumed_at_ms {
            snapshot.history.retain(|point| point.at_ms >= resumed);
        }
    }
}

pub(crate) struct Engine {
    snapshot: Arc<Mutex<Snapshot>>,
    monitoring: monitoring::Control,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Engine {
    #[cfg(test)]
    pub(crate) fn start() -> Self {
        Self::start_with_incidents(None, false, monitoring::new())
    }

    pub(crate) fn start_with_incidents(
        incidents: Option<IncidentEngine>,
        disabled: bool,
        monitoring: monitoring::Control,
    ) -> Self {
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let control = monitoring.subscribe();
        let mut worker = Worker::new(Arc::clone(&snapshot), incidents);
        if disabled {
            worker
                .snapshot
                .set_availability(Availability::NotInstalled, None);
            worker.publish();
            return Self {
                snapshot,
                monitoring,
                worker: Mutex::new(None),
            };
        }
        let fallback = worker.incidents.clone();
        let worker = thread::Builder::new()
            .name("vpn-sampler".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                if let Ok(runtime) = runtime {
                    runtime.block_on(worker.run(control));
                } else {
                    worker
                        .snapshot
                        .set_availability(Availability::Unavailable, Some(Error::Io));
                    worker.publish();
                }
            })
            .ok();
        if worker.is_none() {
            let mut snapshot = snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snapshot.set_availability(Availability::Unavailable, Some(Error::Io));
            if let Some(incidents) = fallback {
                incident_feed::Feed::default().publish(&incidents, &mut snapshot);
            }
        }
        Self {
            snapshot,
            monitoring,
            worker: Mutex::new(worker),
        }
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        let state = self.monitoring.borrow();
        let mut snapshot = self
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        snapshot.freshness();
        snapshot.paused = state.paused;
        if state.generation > 0 {
            for stamp in [
                &mut snapshot.status_source,
                &mut snapshot.settings_source,
                &mut snapshot.traffic_source,
                &mut snapshot.connection_source,
                &mut snapshot.dns_source,
            ] {
                stamp.stale |= state.paused
                    || state.suspended
                    || stamp.last_success.is_some_and(|at| at < state.changed_at);
            }
            if !state.paused
                && let Some(boundary) = state.changed_at_ms
            {
                snapshot.history.retain(|point| point.at_ms >= boundary);
            }
        }
        snapshot
    }

    pub(crate) fn stop(&self) {
        monitoring::shutdown(&self.monitoring);
        if let Some(worker) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Schedule {
    status: Instant,
    traffic: Instant,
    settings: Instant,
    connections: Instant,
    dns: Instant,
    logs: Instant,
    discover: Instant,
}

impl Schedule {
    fn new(now: Instant) -> Self {
        Self {
            status: now,
            traffic: now,
            settings: now,
            connections: now,
            dns: now + Duration::from_secs(3),
            logs: now,
            discover: now,
        }
    }

    fn next(&self, now: Instant) -> Option<Reading> {
        [
            (self.status, Reading::Status),
            (self.traffic, Reading::Traffic),
            (self.settings, Reading::Settings),
            (self.connections, Reading::Connections),
            (self.dns, Reading::Dns),
        ]
        .into_iter()
        .filter(|(at, _)| *at <= now)
        .min_by_key(|(at, _)| *at)
        .map(|(_, reading)| reading)
    }

    fn wake_at(&self, connected: bool) -> Instant {
        let source = if connected {
            [
                self.status,
                self.traffic,
                self.settings,
                self.connections,
                self.dns,
            ]
            .into_iter()
            .min()
            .expect("sampling deadlines")
        } else {
            self.discover
        };
        self.logs.min(source)
    }
}

struct Worker {
    output: Arc<Mutex<Snapshot>>,
    snapshot: Snapshot,
    tracker: Tracker,
    journal: project::Journal,
    logs: Option<logs::Logs>,
    schedule: Schedule,
    incidents: Option<IncidentEngine>,
    incident_feed: incident_feed::Feed,
}

impl Worker {
    fn new(output: Arc<Mutex<Snapshot>>, incidents: Option<IncidentEngine>) -> Self {
        let snapshot = Snapshot {
            notices: incidents.as_ref().map(|_| Vec::new()),
            ..Snapshot::default()
        };
        Self {
            output,
            snapshot,
            tracker: Tracker::default(),
            journal: project::Journal::default(),
            logs: None,
            schedule: Schedule::new(Instant::now()),
            incidents,
            incident_feed: incident_feed::Feed::default(),
        }
    }

    fn publish(&mut self) {
        if let Some(incidents) = &self.incidents {
            self.incident_feed.publish(incidents, &mut self.snapshot);
        }
        let list = &mut self.snapshot.diagnostics;
        list.sort_by_key(|row| row.at_ms);
        list.drain(..list.len().saturating_sub(EVENT_LIMIT));
        *self.output.lock().unwrap_or_else(|e| e.into_inner()) = self.snapshot.clone();
    }

    async fn run(&mut self, mut control: monitoring::Subscription) {
        let mut client: Option<mcp::Mcp> = None;
        let mut retry = Duration::from_secs(2);
        let mut generation = 0;
        let mut power_generation = 0;
        loop {
            let state = *control.borrow_and_update();
            if state.stopped {
                break;
            }
            if state.paused || state.suspended {
                let _ = control.changed().await;
                continue;
            }
            let reconnect = power_generation != state.power_generation;
            let now = Instant::now();
            {
                let guard = control.borrow();
                if *guard != state {
                    continue;
                }
                if generation != state.generation {
                    generation = state.generation;
                    self.resume(state, now);
                    if reconnect {
                        self.snapshot.set_availability(Availability::Checking, None);
                        self.snapshot.mcp_version = None;
                    }
                }
                if now >= self.schedule.logs {
                    self.poll_logs();
                    self.schedule.logs = now + LOCAL_LOG_PERIOD;
                    self.publish();
                }
            }

            if reconnect {
                power_generation = state.power_generation;
                retry = Duration::from_secs(2);
                if let Some(mut previous) = client.take() {
                    previous.close().await;
                }
                continue;
            }
            if client.is_none() && now >= self.schedule.discover {
                let result = self.connect().await;
                let guard = control.borrow();
                if *guard != state {
                    client = result.ok().flatten();
                    continue;
                }
                match result {
                    Ok(Some(connected)) => {
                        client = Some(connected);
                        self.schedule = Schedule::new(Instant::now());
                    }
                    Ok(None) => {
                        self.schedule.discover = Instant::now() + DISCOVERY_PERIOD;
                        retry = Duration::from_secs(2);
                    }
                    Err(error) => self.backoff(error, &mut retry),
                }
                self.publish();
            } else if let Some(transport) = client.as_mut()
                && let Some(reading) = self.schedule.next(now)
            {
                let status = matches!(reading, Reading::Status);
                let start = Instant::now();
                let measurement = transport.measure(&reading).await;
                let replace_client = {
                    let guard = control.borrow();
                    if *guard != state {
                        measurement.is_err_and(Error::fatal)
                    } else {
                        let replace_client = match self.apply_sample(reading, start, measurement) {
                            Ok(()) if status => {
                                retry = Duration::from_secs(2);
                                self.snapshot.set_availability(Availability::Ready, None);
                                self.snapshot.mcp_version = Some(transport.version);
                                false
                            }
                            Err(error) if error.fatal() || status => {
                                self.backoff(error, &mut retry);
                                true
                            }
                            _ => false,
                        };
                        self.publish();
                        replace_client
                    }
                };
                if replace_client && let Some(mut failed) = client.take() {
                    failed.close().await;
                }
                continue;
            }
            let wait = self
                .schedule
                .wake_at(client.is_some())
                .saturating_duration_since(Instant::now());
            monitoring::wait(&mut control, wait).await;
        }
        if let Some(mut client) = client {
            client.close().await;
        }
    }

    fn resume(&mut self, state: monitoring::State, now: Instant) {
        self.schedule = Schedule::new(now);
        self.snapshot.resumed_at_ms = state.changed_at_ms;
        self.tracker.gap(&mut self.snapshot);
        self.snapshot.history.clear();
        self.incident_feed = incident_feed::Feed::default();
        if self.logs.is_none() {
            self.logs = install::logs().as_deref().map(logs::Logs::new);
        }
        if let Some(logs) = &mut self.logs {
            logs.skip_existing();
        }
        self.snapshot.local_logs_readable = 0;
        for stamp in [
            &mut self.snapshot.status_source,
            &mut self.snapshot.settings_source,
            &mut self.snapshot.traffic_source,
            &mut self.snapshot.connection_source,
            &mut self.snapshot.dns_source,
        ] {
            stamp.last_success = None;
        }
    }

    async fn connect(&mut self) -> Result<Option<mcp::Mcp>, Error> {
        let Some(install) = install::discover() else {
            self.snapshot.installed_version = None;
            self.snapshot
                .set_availability(Availability::NotInstalled, None);
            return Ok(None);
        };
        self.snapshot.installed_version = install.version;
        let Some(executable) = install.executable else {
            self.snapshot
                .set_availability(Availability::CliMissing, None);
            return Ok(None);
        };
        debug_assert_eq!(executable.parent(), Some(install.directory.as_path()));
        mcp::Mcp::start(&executable).await.map(Some)
    }

    fn backoff(&mut self, error: Error, retry: &mut Duration) {
        if self.snapshot.availability == Availability::Ready {
            self.tracker.gap(&mut self.snapshot);
        }
        self.snapshot
            .set_availability(Availability::Unavailable, Some(error));
        self.schedule.discover = Instant::now() + *retry;
        *retry = (*retry * 2).min(MAX_RETRY);
    }

    fn poll_logs(&mut self) {
        if self.logs.is_none() {
            self.logs = install::logs().as_deref().map(logs::Logs::new);
        }
        if let Some(logs) = &mut self.logs {
            let (readable, events) = logs.poll();
            self.snapshot.local_logs_readable = readable;
            let at = wall_time_ms();
            for (source, kind) in events.into_iter().rev().take(EVENT_LIMIT).rev() {
                self.snapshot.diagnostic(source, kind, at);
                if let Some(pending) = &mut self.snapshot.notices {
                    pending.push(incident_feed::Notice(
                        IncidentSource::LocalLogs,
                        Category::DiagnosticError,
                        None,
                        json!({"journal": source, "kind": kind}),
                    ));
                }
            }
        }
    }
    fn apply_sample(
        &mut self,
        reading: Reading,
        start: Instant,
        measurement: Result<Measurement, Error>,
    ) -> Result<(), Error> {
        let result = measurement.and_then(|measurement| {
            match measurement {
                Measurement::Status(status) => {
                    if self.tracker.status(&mut self.snapshot, status) {
                        self.schedule.settings = Instant::now();
                    }
                }
                Measurement::Traffic(data) => self.tracker.traffic(&mut self.snapshot, data),
                Measurement::Settings(settings) => self.snapshot.settings = Some(settings),
                Measurement::Connections(value) => {
                    self.journal.ingest(&value, false, &mut self.snapshot)?
                }
                Measurement::Dns(value) => self.journal.ingest(&value, true, &mut self.snapshot)?,
            }
            Ok(())
        });
        let (stamp, next, period) = match reading {
            Reading::Status => (
                &mut self.snapshot.status_source,
                &mut self.schedule.status,
                STATUS_PERIOD,
            ),
            Reading::Traffic => {
                if result.is_err() {
                    self.tracker.gap(&mut self.snapshot);
                }
                (
                    &mut self.snapshot.traffic_source,
                    &mut self.schedule.traffic,
                    TRAFFIC_PERIOD,
                )
            }
            Reading::Settings => (
                &mut self.snapshot.settings_source,
                &mut self.schedule.settings,
                if result.is_ok() {
                    Duration::from_secs(90)
                } else {
                    Duration::from_secs(15)
                },
            ),
            Reading::Connections => (
                &mut self.snapshot.connection_source,
                &mut self.schedule.connections,
                LOG_PERIOD,
            ),
            Reading::Dns => (
                &mut self.snapshot.dns_source,
                &mut self.schedule.dns,
                LOG_PERIOD,
            ),
        };
        stamp.record(start, &result);
        *next = (start + period).max(Instant::now());
        result
    }
}

fn wall_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| u64::try_from(time.as_millis()).ok())
        .unwrap_or_default()
}
