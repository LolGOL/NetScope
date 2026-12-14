use crate::monitoring;
use serde::{Serialize, Serializer};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

mod incident_feed;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as source;

const COUNTER_PERIOD: Duration = Duration::from_secs(1);
const TOPOLOGY_PERIOD: Duration = Duration::from_secs(10);
const MAX_RATE_INTERVAL: Duration = Duration::from_secs(3);
const HISTORY_WINDOW: Duration = Duration::from_secs(60);
const HISTORY_LIMIT: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Counter(u64);

impl Serialize for Counter {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Direction {
    bytes: Counter,
    unicast_packets: Counter,
    non_unicast_packets: Counter,
    errors: Counter,
    discards: Counter,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Interface {
    id: String,
    luid: String,
    index: u32,
    name: String,
    description: String,
    interface_type: u32,
    kind: &'static str,
    status: &'static str,
    mtu: Option<u32>,
    receive_link_bps: Option<Counter>,
    transmit_link_bps: Option<Counter>,
    receive: Direction,
    transmit: Direction,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Adapter {
    luid: String,
    name: String,
    status: &'static str,
    addresses: Vec<String>,
    dns_servers: Vec<String>,
}

#[derive(Clone, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
struct Route {
    family: &'static str,
    destination: String,
    prefix_length: u8,
    next_hop: Option<String>,
    interface_luid: String,
    interface_index: u32,
    route_metric: u32,
    interface_metric: Option<u32>,
    is_default: bool,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct SourceError {
    operation: &'static str,
    code: Option<u32>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Source<T> {
    data: Option<T>,
    last_success_at_ms: Option<u64>,
    poll_duration_ms: Option<f64>,
    error: Option<SourceError>,
    stale: bool,
    #[serde(skip)]
    updated: Option<Instant>,
}

impl<T> Default for Source<T> {
    fn default() -> Self {
        Self {
            data: None,
            last_success_at_ms: None,
            poll_duration_ms: None,
            error: None,
            stale: false,
            updated: None,
        }
    }
}

impl<T> Source<T> {
    fn record(&mut self, result: Result<T, SourceError>, start: Instant, end: Instant) {
        self.poll_duration_ms = Some(milliseconds(end.duration_since(start)));
        match result {
            Ok(data) => {
                self.data = Some(data);
                self.last_success_at_ms = wall_time_ms();
                self.updated = Some(end);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn check_freshness(&mut self, now: Instant, max_age: Duration) {
        self.stale = self
            .updated
            .is_some_and(|updated| self.error.is_some() || now.duration_since(updated) >= max_age);
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Rates {
    receive_bytes_per_second: Option<f64>,
    transmit_bytes_per_second: Option<f64>,
}

#[derive(Default)]
struct RateCalculator {
    previous: HashMap<String, [u64; 2]>,
    measured_at: Option<Instant>,
}

impl RateCalculator {
    fn update(
        &mut self,
        now: Instant,
        counters: impl IntoIterator<Item = (String, [u64; 2])>,
    ) -> BTreeMap<String, Rates> {
        let elapsed = self.measured_at.replace(now).and_then(|previous| {
            now.checked_duration_since(previous)
                .filter(|duration| !duration.is_zero() && *duration <= MAX_RATE_INTERVAL)
        });
        let current: HashMap<_, _> = counters.into_iter().collect();
        let rates = current
            .iter()
            .map(|(id, &[receive, transmit])| {
                let rates = elapsed
                    .zip(self.previous.get(id))
                    .map(|(elapsed, &[old_receive, old_transmit])| Rates {
                        receive_bytes_per_second: rate(receive, old_receive, elapsed),
                        transmit_bytes_per_second: rate(transmit, old_transmit, elapsed),
                    })
                    .unwrap_or_default();
                (id.clone(), rates)
            })
            .collect();
        self.previous = current;
        rates
    }
}

fn rate(current: u64, previous: u64, elapsed: Duration) -> Option<f64> {
    current
        .checked_sub(previous)
        .map(|delta| delta as f64 / elapsed.as_secs_f64())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Sample {
    captured_at_ms: Option<u64>,
    monotonic_ms: f64,
    interval_ms: Option<f64>,
    rates: BTreeMap<String, Rates>,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NetworkSnapshot {
    paused: bool,
    interfaces: Source<Vec<Interface>>,
    adapters: Source<Vec<Adapter>>,
    routes: Source<Vec<Route>>,
    history: VecDeque<Sample>,
    monotonic_ms: f64,
}

impl NetworkSnapshot {
    fn prune_history(&mut self, now_ms: f64) {
        while self.history.len() > HISTORY_LIMIT
            || self
                .history
                .front()
                .is_some_and(|sample| now_ms - sample.monotonic_ms >= milliseconds(HISTORY_WINDOW))
        {
            self.history.pop_front();
        }
    }

    fn record_interfaces(
        &mut self,
        calculator: &mut RateCalculator,
        epoch: Instant,
        start: Instant,
        end: Instant,
        result: Result<Vec<Interface>, SourceError>,
    ) {
        let monotonic_ms = milliseconds(end.duration_since(epoch));
        let interval_ms = self
            .history
            .back()
            .map(|previous| monotonic_ms - previous.monotonic_ms);
        let rates = match &result {
            Ok(interfaces) => calculator.update(
                end,
                interfaces.iter().map(|interface| {
                    (
                        interface.id.clone(),
                        [interface.receive.bytes.0, interface.transmit.bytes.0],
                    )
                }),
            ),
            Err(_) => {
                *calculator = RateCalculator::default();
                BTreeMap::new()
            }
        };
        self.interfaces.record(result, start, end);
        self.history.push_back(Sample {
            captured_at_ms: wall_time_ms(),
            monotonic_ms,
            interval_ms,
            rates,
        });
        self.prune_history(monotonic_ms);
    }
}

pub(crate) struct NetworkEngine {
    epoch: Instant,
    snapshot: Arc<Mutex<NetworkSnapshot>>,
    monitoring: monitoring::Control,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl NetworkEngine {
    pub(crate) fn start(
        incidents: crate::incident::Engine,
        monitoring: monitoring::Control,
    ) -> std::io::Result<Self> {
        let epoch = Instant::now();
        let snapshot = Arc::new(Mutex::new(NetworkSnapshot::default()));
        let shared = Arc::clone(&snapshot);
        let receiver = monitoring.subscribe();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        let worker = thread::Builder::new()
            .name("netscope-sampler".into())
            .spawn(move || runtime.block_on(sample_loop(epoch, &shared, receiver, &incidents)))?;
        Ok(Self {
            epoch,
            snapshot,
            monitoring,
            worker: Mutex::new(Some(worker)),
        })
    }

    pub(crate) fn snapshot(&self) -> NetworkSnapshot {
        let state = self.monitoring.borrow();
        let mut snapshot = self.snapshot.lock().unwrap().clone();
        snapshot.paused = state.paused;
        let now = Instant::now();
        snapshot.monotonic_ms = milliseconds(if state.paused {
            state.changed_at.duration_since(self.epoch)
        } else {
            now.duration_since(self.epoch)
        });
        snapshot.prune_history(snapshot.monotonic_ms);
        snapshot.interfaces.check_freshness(now, MAX_RATE_INTERVAL);
        let max_topology_age = TOPOLOGY_PERIOD * 2;
        snapshot.adapters.check_freshness(now, max_topology_age);
        snapshot.routes.check_freshness(now, max_topology_age);
        if state.generation > 0 {
            let old = |updated: Option<Instant>| {
                state.paused || state.suspended || updated.is_some_and(|at| at < state.changed_at)
            };
            snapshot.interfaces.stale |= old(snapshot.interfaces.updated);
            snapshot.adapters.stale |= old(snapshot.adapters.updated);
            snapshot.routes.stale |= old(snapshot.routes.updated);
        }
        snapshot
    }

    pub(crate) fn stop(&self) {
        monitoring::shutdown(&self.monitoring);
        if let Some(worker) = self.worker.lock().unwrap().take() {
            let _ = worker.join();
        }
    }
}

impl Drop for NetworkEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

async fn sample_loop(
    epoch: Instant,
    snapshot: &Mutex<NetworkSnapshot>,
    mut control: monitoring::Subscription,
    incidents: &crate::incident::Engine,
) {
    let mut feed = incident_feed::Feed::default();
    let mut calculator = RateCalculator::default();
    let mut next_topology = epoch;
    let mut generation = 0;
    loop {
        let state = *control.borrow_and_update();
        if state.stopped {
            break;
        }
        if state.paused || state.suspended {
            let _ = control.changed().await;
            continue;
        }
        let guard = control.borrow();
        if *guard != state {
            continue;
        }
        let resumed = generation != state.generation;
        if resumed {
            generation = state.generation;
            calculator = RateCalculator::default();
            next_topology = Instant::now();
        }
        let start = Instant::now();
        let interfaces = source::interfaces();
        let end = Instant::now();
        {
            let mut snapshot = snapshot.lock().unwrap();
            let previous = if resumed {
                Source::default()
            } else {
                snapshot.interfaces.clone()
            };
            snapshot.record_interfaces(&mut calculator, epoch, start, end, interfaces);
            if resumed {
                snapshot.history.back_mut().unwrap().interval_ms = None;
            }
            feed.interfaces(
                incidents,
                &previous,
                &snapshot.interfaces,
                snapshot.history.back().unwrap(),
            );
        }

        if end >= next_topology {
            let start = Instant::now();
            let adapters = source::adapters();
            let end = Instant::now();
            {
                let mut snapshot = snapshot.lock().unwrap();
                let previous = (!resumed)
                    .then_some(snapshot.adapters.data.as_deref())
                    .flatten();
                feed.adapters(incidents, previous, &adapters);
                snapshot.adapters.record(adapters, start, end);
            }

            let start = Instant::now();
            let routes = source::routes();
            let end = Instant::now();
            {
                let mut snapshot = snapshot.lock().unwrap();
                let previous = (!resumed)
                    .then_some(snapshot.routes.data.as_deref())
                    .flatten();
                feed.routes(incidents, previous, &routes);
                snapshot.routes.record(routes, start, end);
            }
            next_topology = start + TOPOLOGY_PERIOD;
        }

        // Skip overdue ticks without running concurrent or catch-up polls.
        let elapsed = start.elapsed();
        let wait = COUNTER_PERIOD
            .checked_sub(elapsed)
            .unwrap_or(COUNTER_PERIOD);
        drop(guard);
        monitoring::wait(&mut control, wait).await;
    }
}

#[cfg(not(windows))]
mod source {
    use super::*;

    fn unsupported<T>() -> Result<T, SourceError> {
        Err(SourceError {
            operation: "Windows IP Helper",
            code: None,
        })
    }

    pub(super) fn interfaces() -> Result<Vec<Interface>, SourceError> {
        unsupported()
    }
    pub(super) fn adapters() -> Result<Vec<Adapter>, SourceError> {
        unsupported()
    }
    pub(super) fn routes() -> Result<Vec<Route>, SourceError> {
        unsupported()
    }
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn wall_time_ms() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}

#[cfg(test)]
mod tests;
