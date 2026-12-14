mod contract;
mod http;

pub use contract::*;

use serde::Serialize;
use std::{
    collections::VecDeque,
    future::Future,
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::{
    sync::watch,
    time::{Instant, sleep_until},
};

use http::{Policy, REFRESH, STALE, TIMEOUT};

const START_INTERVAL: Duration = Duration::from_secs(2);
const CACHE_KEYS: usize = 4;
const CACHE_BODY_BUDGET: usize = 2 * 1024 * 1024;
const MAX_BACKOFF: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Analytics(Scope),
    Network,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    StealthSurfRadar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Error {
    Contract,
    BodyLimit,
    Timeout,
    Transport,
    Http {
        status: u16,
        #[serde(skip_serializing)]
        retry_after: Option<Duration>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Disabled,
    Waiting,
    Loading,
    Available,
    Insufficient,
    Stale,
    Unavailable,
    Paused,
    Stopped,
    ContractError,
}

#[derive(Debug)]
pub struct Observation {
    pub source: Source,
    pub requested: Request,
    /// Typed data also carries the server's returned scope and calculation timestamp.
    pub data: Data,
    pub received_at: SystemTime,
    pub server_date: Option<SystemTime>,
    arrived: Instant,
    policy: Policy,
    body_bytes: usize,
}

#[derive(Clone, Debug)]
pub struct View {
    pub status: Status,
    pub observation: Option<Arc<Observation>>,
    pub age: Option<Duration>,
    pub http_fresh: Option<bool>,
    pub last_error: Option<Error>,
    pub refreshing: bool,
    pub stale: bool,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub scope: Scope,
    pub analytics: View,
    pub network: View,
    pub network_pending: bool,
    pub refresh_pending: bool,
    pub backoff_remaining: Option<Duration>,
}

/// The active analytics cache only. Reading it never schedules a request.
pub enum IncidentCache {
    Disabled,
    Empty,
    Unavailable,
    ViewOnly,
    Expired,
    Cached {
        observation: Arc<Observation>,
        age: Duration,
        stale: bool,
        refresh_failed: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lifecycle {
    pub generation: u64,
    pub paused: bool,
    pub suspended: bool,
    pub stopped: bool,
}

#[derive(Clone)]
struct Settings {
    enabled: bool,
    scope: Scope,
    revision: u64,
    cache_epoch: u64,
    network: Option<Action>,
    refresh: Option<Action>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Action {
    sequence: u64,
    generation: u64,
    revision: u64,
}

#[derive(Clone, Default)]
struct Slot {
    observation: Option<Arc<Observation>>,
    error: Option<Error>,
    loading: bool,
    restored: bool,
}

impl Slot {
    fn view(&self, override_status: Option<Status>, now: Instant) -> View {
        let age = self.observation.as_ref().map(|item| now - item.arrived);
        let http_fresh = self
            .observation
            .as_ref()
            .and_then(|item| match item.policy {
                Policy::Reusable { fresh_for, .. } => Some(now - item.arrived < fresh_for),
                Policy::ViewOnly => None,
            });
        let observation = self.observation.as_ref().filter(|item| {
            !matches!(
                item.policy,
                Policy::Reusable {
                    allow_stale: false,
                    ..
                }
            ) || http_fresh != Some(false)
        });
        let stale = age.is_some_and(|age| age >= STALE)
            || ((self.restored || observation.is_none()) && http_fresh == Some(false));
        let status = override_status.unwrap_or_else(|| {
            if matches!(
                self.error,
                Some(Error::Contract | Error::BodyLimit | Error::Http { status: 400, .. })
            ) {
                Status::ContractError
            } else if stale {
                Status::Stale
            } else if let Some(item) = observation {
                match item.data.analytics().map(|data| data.totals.sufficiency()) {
                    Some(Sufficiency::Insufficient) => Status::Insufficient,
                    _ => Status::Available,
                }
            } else if self.loading {
                Status::Loading
            } else if self.error.is_some() {
                Status::Unavailable
            } else {
                Status::Waiting
            }
        });
        View {
            status,
            observation: observation.cloned(),
            age: observation.and(age),
            http_fresh,
            last_error: self.error,
            refreshing: self.loading && override_status.is_none(),
            stale,
        }
    }
}

#[derive(Clone, Default)]
struct Published {
    revision: u64,
    generation: u64,
    network_done: Option<Action>,
    refresh_done: Option<Action>,
    analytics: Slot,
    network: Slot,
    backoff: Option<Backoff>,
}

pub struct Radar<L> {
    settings: watch::Sender<Settings>,
    lifecycle: watch::Receiver<L>,
    project: fn(&L) -> Lifecycle,
    published: watch::Receiver<Published>,
}

impl<L: Send + Sync + 'static> Radar<L> {
    /// The caller runs the returned worker on its async runtime.
    pub fn new(
        lifecycle: watch::Receiver<L>,
        project: fn(&L) -> Lifecycle,
    ) -> (Self, impl Future<Output = ()> + Send + 'static) {
        let mut client = None;
        Self::with_transport(lifecycle, project, move |request| {
            let client = client.get_or_insert_with(http::client).clone();
            async move { http::fetch(&client?, &request).await }
        })
    }

    fn with_transport<F, Fut>(
        lifecycle: watch::Receiver<L>,
        project: fn(&L) -> Lifecycle,
        fetch: F,
    ) -> (Self, impl Future<Output = ()> + Send + 'static)
    where
        F: FnMut(Request) -> Fut + Send + 'static,
        Fut: Future<Output = Result<http::Reply, Error>> + Send + 'static,
    {
        let (settings, config) = watch::channel(Settings {
            enabled: false,
            scope: Scope::default(),
            revision: 0,
            cache_epoch: 0,
            network: None,
            refresh: None,
        });
        let (output, published) = watch::channel(Published::default());
        (
            Self {
                settings,
                lifecycle: lifecycle.clone(),
                project,
                published,
            },
            run(config, lifecycle, project, output, fetch),
        )
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.update(Some(enabled), None);
    }

    pub fn set_scope(&self, scope: Scope) {
        self.update(None, Some(scope));
    }

    /// Apply both preferences at the same revision.
    pub fn configure(&self, enabled: bool, scope: Scope) {
        self.update(Some(enabled), Some(scope));
    }

    fn update(&self, enabled: Option<bool>, scope: Option<Scope>) {
        self.settings.send_if_modified(|settings| {
            let enabled = enabled.unwrap_or(settings.enabled);
            let scope_changed = scope.as_ref().is_some_and(|scope| scope != &settings.scope);
            if settings.enabled == enabled && !scope_changed {
                return false;
            }
            if settings.enabled && !enabled {
                settings.cache_epoch += 1;
            }
            settings.enabled = enabled;
            if let Some(scope) = scope {
                settings.scope = scope;
            }
            settings.revision += 1;
            settings.network = None;
            settings.refresh = None;
            true
        });
    }

    /// Queue one explicit lookup. It never changes the analytics filters.
    pub fn request_network(&self) -> bool {
        self.request_action(true)
    }

    /// Queue a refresh through the same worker, spacing and backoff.
    pub fn request_refresh(&self) -> bool {
        self.request_action(false)
    }

    fn request_action(&self, network: bool) -> bool {
        let lifecycle = self.lifecycle.borrow();
        let life = (self.project)(&lifecycle);
        self.settings.send_if_modified(|settings| {
            if inactive(settings, life).is_some() {
                return false;
            }
            let published = self.published.borrow();
            let valid =
                published.revision == settings.revision && published.generation == life.generation;
            let (action, done, slot) = if network {
                (
                    &mut settings.network,
                    published.network_done,
                    &published.network,
                )
            } else {
                (
                    &mut settings.refresh,
                    published.refresh_done,
                    &published.analytics,
                )
            };
            if (valid && (slot.loading || (!network && rejected(slot))))
                || pending(*action, done, life).is_some()
            {
                return false;
            }
            *action = Some(Action {
                sequence: action.map_or(1, |action| action.sequence + 1),
                generation: life.generation,
                revision: settings.revision,
            });
            true
        })
    }

    pub fn incident_cache(&self) -> IncidentCache {
        let lifecycle = self.lifecycle.borrow();
        let life = (self.project)(&lifecycle);
        let settings = self.settings.borrow();
        if !settings.enabled {
            return IncidentCache::Disabled;
        }
        if inactive(&settings, life).is_some() {
            return IncidentCache::Unavailable;
        }
        let published = self.published.borrow();
        if published.revision != settings.revision || published.generation != life.generation {
            return IncidentCache::Empty;
        }
        let slot = &published.analytics;
        let Some(item) = slot.observation.as_ref() else {
            return if slot.error.is_some() {
                IncidentCache::Unavailable
            } else {
                IncidentCache::Empty
            };
        };
        match item.policy {
            Policy::ViewOnly => IncidentCache::ViewOnly,
            Policy::Reusable {
                fresh_for,
                allow_stale_capture,
                ..
            } => {
                let age = item.arrived.elapsed();
                let stale = age >= fresh_for;
                if stale && !allow_stale_capture {
                    return IncidentCache::Expired;
                }
                IncidentCache::Cached {
                    observation: Arc::clone(item),
                    age,
                    stale,
                    refresh_failed: slot.error.is_some(),
                }
            }
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let lifecycle = self.lifecycle.borrow();
        let life = (self.project)(&lifecycle);
        let settings = self.settings.borrow();
        let published = self.published.borrow();
        let valid = settings.enabled
            && !life.stopped
            && published.revision == settings.revision
            && published.generation == life.generation;
        let override_status = inactive(&settings, life);
        let empty = Slot::default();
        let now = Instant::now();
        Snapshot {
            scope: settings.scope.clone(),
            analytics: (if valid { &published.analytics } else { &empty })
                .view(override_status, now),
            network: (if valid
                && (published.network_done == settings.network || published.network.loading)
            {
                &published.network
            } else {
                &empty
            })
            .view(override_status, now),
            network_pending: override_status.is_none()
                && pending(settings.network, published.network_done, life).is_some(),
            refresh_pending: override_status.is_none()
                && pending(settings.refresh, published.refresh_done, life).is_some(),
            backoff_remaining: published
                .backoff
                .map(|value| value.remaining(now))
                .filter(|delay| !delay.is_zero()),
        }
    }
}

fn pending(action: Option<Action>, done: Option<Action>, life: Lifecycle) -> Option<Action> {
    action.filter(|action| action.generation == life.generation && Some(*action) != done)
}

fn rejected(slot: &Slot) -> bool {
    matches!(slot.error, Some(Error::Http { status: 400, .. }))
}

fn inactive(settings: &Settings, life: Lifecycle) -> Option<Status> {
    if life.stopped {
        Some(Status::Stopped)
    } else if !settings.enabled {
        Some(Status::Disabled)
    } else if life.paused || life.suspended {
        Some(Status::Paused)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
struct Backoff {
    started: Instant,
    delay: Duration,
    failures: u32,
}

impl Backoff {
    fn remaining(self, now: Instant) -> Duration {
        self.delay.saturating_sub(now - self.started)
    }

    fn next(error: Error, previous: Option<Self>, now: Instant) -> Option<Self> {
        let retry_after = match error {
            Error::Timeout | Error::Transport => None,
            Error::Http {
                status: 429 | 500..=599,
                retry_after,
            } => retry_after,
            _ => return None,
        };
        let failures = previous.map_or(1, |previous| previous.failures.saturating_add(1));
        let base = 60_000_u64 << failures.saturating_sub(1).min(5);
        let low = base.min((MAX_BACKOFF * 4 / 5).as_millis() as u64);
        let high = low + low / 4;
        let delay =
            Duration::from_millis(fastrand::u64(low..=high)).max(retry_after.unwrap_or_default());
        Some(Self {
            started: now,
            delay,
            failures,
        })
    }
}

async fn invalidated<L>(
    config: &mut watch::Receiver<Settings>,
    lifecycle: &mut watch::Receiver<L>,
    revision: u64,
) {
    loop {
        tokio::select! {
            biased;
            _ = lifecycle.changed() => return,
            changed = config.changed() => {
                if changed.is_err() || config.borrow().revision != revision { return; }
            }
        }
    }
}

async fn run<L, F, Fut>(
    mut config: watch::Receiver<Settings>,
    mut lifecycle: watch::Receiver<L>,
    project: fn(&L) -> Lifecycle,
    output: watch::Sender<Published>,
    mut fetch: F,
) where
    L: Send + Sync,
    F: FnMut(Request) -> Fut,
    Fut: Future<Output = Result<http::Reply, Error>>,
{
    let mut current = Published::default();
    let mut cache: VecDeque<(Scope, Arc<Observation>)> = VecDeque::with_capacity(CACHE_KEYS);
    let mut cache_epoch = 0;
    let mut next_refresh = None;
    let mut last_start = None;

    loop {
        let life = project(&lifecycle.borrow_and_update());
        let settings = config.borrow_and_update().clone();
        if life.stopped {
            return;
        }
        if cache_epoch != settings.cache_epoch {
            cache.clear();
            cache_epoch = settings.cache_epoch;
        }
        let scope_changed = current.revision != settings.revision;
        if scope_changed || current.generation != life.generation {
            let observation = settings
                .enabled
                .then(|| cache.iter().find(|(scope, _)| scope == &settings.scope))
                .flatten()
                .map(|(_, item)| Arc::clone(item));
            if scope_changed {
                next_refresh = observation.as_ref().map(|item| item.arrived + REFRESH);
            }
            current.revision = settings.revision;
            current.generation = life.generation;
            current.analytics = Slot {
                observation,
                error: (!scope_changed)
                    .then_some(current.analytics.error)
                    .flatten(),
                restored: true,
                ..Slot::default()
            };
            current.network = Slot::default();
            current.network_done = None;
            current.refresh_done = None;
        }

        let network = pending(settings.network, current.network_done, life);
        let refresh = pending(settings.refresh, current.refresh_done, life);
        let now = Instant::now();
        let timer = (inactive(&settings, life).is_none()
            && (network.is_some() || !rejected(&current.analytics)))
        .then(|| {
            let scheduled = if network.is_some() || refresh.is_some() {
                now
            } else {
                next_refresh.unwrap_or(now)
            };
            let spacing = last_start.map_or(now, |started| started + START_INTERVAL);
            // A huge Retry-After stays in force; wake periodically without overflowing Instant.
            let retry = current
                .backoff
                .map_or(now, |backoff| now + backoff.remaining(now).min(MAX_BACKOFF));
            scheduled.max(spacing).max(retry)
        });
        if timer.is_none_or(|deadline| deadline > now) {
            output.send_replace(current.clone());
            tokio::select! {
                biased;
                result = lifecycle.changed() => if result.is_err() { return; },
                result = config.changed() => if result.is_err() { return; },
                _ = async {
                    match timer {
                        Some(deadline) => sleep_until(deadline).await,
                        None => std::future::pending().await,
                    }
                } => {}
            }
            continue;
        }

        let request = if network.is_some() {
            Request::Network
        } else {
            Request::Analytics(settings.scope.clone())
        };
        if network.is_some() {
            current.network = Slot::default();
        } else if current
            .analytics
            .observation
            .as_ref()
            .is_some_and(|item| matches!(item.policy, Policy::ViewOnly))
        {
            current.analytics.observation = None;
        }
        let slot = if network.is_some() {
            &mut current.network
        } else {
            &mut current.analytics
        };
        slot.loading = true;
        if slot.observation.is_none() {
            slot.error = None;
        }
        output.send_replace(current.clone());

        let result = tokio::select! {
            biased;
            _ = invalidated(&mut config, &mut lifecycle, settings.revision) => {
                current.network.loading = false;
                current.analytics.loading = false;
                // A closed watch must not turn into a busy loop.
                if config.has_changed().is_err() || lifecycle.has_changed().is_err() { return; }
                continue;
            },
            result = async {
                last_start = Some(Instant::now());
                tokio::time::timeout(TIMEOUT, fetch(request.clone())).await.unwrap_or(Err(Error::Timeout))
            } => result,
        };

        // Hold both read guards through publication so a concurrent boundary cannot
        // publish a superseded result between the check and the write.
        let life_guard = lifecycle.borrow();
        let config_guard = config.borrow();
        if project(&life_guard) != life || config_guard.revision != settings.revision {
            continue;
        }

        let now = Instant::now();
        if network.is_some() {
            current.network_done = network;
        } else {
            current.refresh_done = refresh;
            next_refresh = Some(now + REFRESH);
        }
        let slot = if network.is_some() {
            &mut current.network
        } else {
            &mut current.analytics
        };
        slot.loading = false;
        match result {
            Ok(reply) => {
                slot.error = None;
                current.backoff = None;
                let observation = Arc::new(Observation {
                    source: Source::StealthSurfRadar,
                    requested: request,
                    data: reply.data,
                    received_at: reply.received_at,
                    server_date: reply.server_date,
                    arrived: now,
                    policy: reply.policy,
                    body_bytes: reply.body_bytes,
                });
                if network.is_none() {
                    cache.retain(|(scope, _)| scope != &settings.scope);
                    if matches!(observation.policy, Policy::Reusable { .. }) {
                        let mut bytes = cache
                            .iter()
                            .map(|(_, entry)| entry.body_bytes)
                            .sum::<usize>()
                            + observation.body_bytes;
                        while cache.len() == CACHE_KEYS || bytes > CACHE_BODY_BUDGET {
                            let (_, evicted) = cache.pop_front().expect("one response fits cache");
                            bytes -= evicted.body_bytes;
                        }
                        cache.push_back((settings.scope, Arc::clone(&observation)));
                    }
                }
                slot.observation = Some(observation);
                slot.restored = false;
            }
            Err(error) => {
                if let Some(backoff) = Backoff::next(error, current.backoff, now) {
                    current.backoff = Some(backoff);
                    if network.is_none() {
                        next_refresh = Some(now);
                    }
                }
                if network.is_none() && matches!(error, Error::Http { status: 400, .. }) {
                    current.refresh_done = config_guard.refresh;
                }
                slot.error = Some(error);
            }
        }
        output.send_replace(current.clone());
    }
}

#[cfg(test)]
mod tests;
