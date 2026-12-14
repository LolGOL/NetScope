use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn life() -> watch::Sender<Lifecycle> {
    watch::channel(Lifecycle {
        generation: 0,
        paused: false,
        suspended: false,
        stopped: false,
    })
    .0
}

fn scope(country: Option<&str>) -> Scope {
    Scope::Summary {
        window: Window::Day,
        country: country.map(|code| code.to_owned().try_into().unwrap()),
    }
}

fn reply(request: &Request, policy: Policy) -> http::Reply {
    let body = match request {
        Request::Analytics(_) => br#"{"status":true,"statusCode":200,"data":{"window":"24h","totals":{"insufficient_data":false}}}"#.as_slice(),
        Request::Network => br#"{"status":true,"statusCode":200,"data":{"is_datacenter":false}}"#.as_slice(),
    };
    http::Reply {
        data: http::decode(request, body).unwrap(),
        received_at: SystemTime::UNIX_EPOCH,
        server_date: None,
        policy,
        body_bytes: body.len(),
    }
}

async fn settle() {
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
}

async fn advance(duration: Duration) {
    tokio::time::advance(duration).await;
    settle().await;
}

#[tokio::test(start_paused = true)]
async fn incident_cache_respects_policy_without_scheduling_transport() {
    let control = life();
    let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let (radar, worker) = Radar::with_transport(
        control.subscribe(),
        |life| *life,
        move |request| {
            tx.send(request.clone()).unwrap();
            std::future::ready(if request == Request::Analytics(scope(Some("ZZ"))) {
                Err(Error::Transport)
            } else {
                let policy = if request == Request::Analytics(scope(Some("YY"))) {
                    Policy::ViewOnly
                } else {
                    Policy::Reusable {
                        fresh_for: Duration::from_secs(2),
                        allow_stale: true,
                        allow_stale_capture: request == Request::Analytics(scope(None)),
                    }
                };
                Ok(reply(&request, policy))
            })
        },
    );
    assert!(matches!(radar.incident_cache(), IncidentCache::Disabled));
    radar.set_enabled(true);
    assert!(matches!(radar.incident_cache(), IncidentCache::Empty));
    tokio::spawn(worker);
    settle().await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(None))
    );
    let frozen = radar.incident_cache();
    assert!(matches!(&frozen, IncidentCache::Cached { age, stale: false, .. } if age.is_zero()));
    advance(START_INTERVAL).await;
    assert!(matches!(
        radar.incident_cache(),
        IncidentCache::Cached { stale: true, .. }
    ));
    assert!(requests.try_recv().is_err());

    radar.set_scope(scope(Some("XX")));
    assert!(matches!(radar.incident_cache(), IncidentCache::Empty));
    settle().await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("XX")))
    );
    assert!(matches!(
        radar.incident_cache(),
        IncidentCache::Cached { stale: false, .. }
    ));
    advance(START_INTERVAL).await;
    assert!(matches!(radar.incident_cache(), IncidentCache::Expired));
    assert!(requests.try_recv().is_err());

    radar.set_scope(scope(Some("YY")));
    settle().await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("YY")))
    );
    assert!(radar.snapshot().analytics.observation.is_some());
    assert!(matches!(radar.incident_cache(), IncidentCache::ViewOnly));
    assert!(requests.try_recv().is_err());
    radar.set_scope(scope(Some("ZZ")));
    advance(START_INTERVAL).await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("ZZ")))
    );
    assert!(matches!(radar.incident_cache(), IncidentCache::Unavailable));
    assert!(requests.try_recv().is_err());
    assert!(
        matches!(frozen, IncidentCache::Cached { observation, stale: false, .. }
        if observation.requested == Request::Analytics(scope(None)))
    );
}

#[tokio::test(start_paused = true)]
async fn disabled_is_quiet_and_explicit_network_is_coalesced_and_never_polled() {
    let control = life();
    let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let (radar, worker) = Radar::with_transport(
        control.subscribe(),
        |life| *life,
        move |request| {
            tx.send(request.clone()).unwrap();
            std::future::ready(Ok(reply(&request, Policy::ViewOnly)))
        },
    );
    let worker = tokio::spawn(worker);
    radar.set_scope(scope(Some("zz")));
    assert!(!radar.request_network());
    advance(STALE).await;
    assert!(requests.try_recv().is_err());
    assert_eq!(radar.snapshot().analytics.status, Status::Disabled);

    radar.set_enabled(true);
    settle().await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("ZZ")))
    );
    assert_eq!(radar.snapshot().analytics.status, Status::Available);
    assert!(radar.request_network());
    assert!(!radar.request_network());
    advance(START_INTERVAL - Duration::from_millis(1)).await;
    assert!(requests.try_recv().is_err());
    advance(Duration::from_millis(1)).await;
    assert_eq!(requests.try_recv().unwrap(), Request::Network);
    assert_eq!(radar.snapshot().network.status, Status::Available);
    advance(REFRESH).await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("ZZ")))
    );
    assert!(requests.try_recv().is_err());
    radar.set_enabled(false);
    advance(STALE).await;
    assert!(requests.try_recv().is_err());
    assert_eq!(radar.snapshot().network.status, Status::Disabled);
    assert!(radar.snapshot().analytics.observation.is_none());
    drop(radar);
    worker.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn cache_reuses_keys_expires_and_discards_view_only_and_disabled_entries() {
    let control = life();
    let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let (radar, worker) = Radar::with_transport(
        control.subscribe(),
        |life| *life,
        move |request| {
            tx.send(request.clone()).unwrap();
            let policy = if request == Request::Analytics(scope(Some("YY"))) {
                Policy::ViewOnly
            } else {
                Policy::Reusable {
                    fresh_for: STALE,
                    allow_stale: true,
                    allow_stale_capture: true,
                }
            };
            std::future::ready(Ok(reply(&request, policy)))
        },
    );
    tokio::spawn(worker);
    radar.set_enabled(true);
    settle().await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(None))
    );
    radar.set_scope(scope(Some("YY")));
    advance(START_INTERVAL).await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("YY")))
    );
    radar.set_scope(scope(None));
    settle().await;
    assert_eq!(radar.snapshot().analytics.status, Status::Available);
    assert!(requests.try_recv().is_err());
    radar.set_scope(scope(Some("YY")));
    settle().await;
    assert!(radar.snapshot().analytics.observation.is_none());
    advance(START_INTERVAL).await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("YY")))
    );

    control.send_modify(|life| {
        life.paused = true;
        life.generation += 1;
    });
    advance(STALE).await;
    assert_eq!(radar.snapshot().analytics.status, Status::Paused);
    // A coalesced off/on transition still invalidates the cache.
    radar.set_enabled(false);
    radar.set_enabled(true);
    radar.set_scope(scope(None));
    settle().await;
    assert!(radar.snapshot().analytics.observation.is_none());
    control.send_modify(|life| {
        life.paused = false;
        life.generation += 1;
    });
    settle().await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(None))
    );
}

struct DropRequest(Arc<AtomicUsize>);

impl Drop for DropRequest {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test(start_paused = true)]
async fn scope_disable_pause_suspend_resume_and_shutdown_abort_inflight_work() {
    let control = life();
    let canceled = Arc::new(AtomicUsize::new(0));
    let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let (radar, worker) = Radar::with_transport(control.subscribe(), |life| *life, {
        let canceled = canceled.clone();
        move |request| {
            tx.send(request).unwrap();
            let guard = DropRequest(canceled.clone());
            async move {
                let _guard = guard;
                std::future::pending().await
            }
        }
    });
    let worker = tokio::spawn(worker);
    radar.set_enabled(true);
    settle().await;
    assert_eq!(radar.snapshot().analytics.status, Status::Loading);
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(None))
    );
    assert!(radar.request_network());

    radar.set_scope(scope(Some("ZZ")));
    advance(START_INTERVAL).await;
    assert_eq!(canceled.load(Ordering::SeqCst), 1);
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("ZZ")))
    );
    radar.set_scope(scope(Some("zz")));
    settle().await;
    assert_eq!(canceled.load(Ordering::SeqCst), 1);

    control.send_modify(|life| {
        life.paused = true;
        life.generation += 1;
    });
    settle().await;
    assert_eq!(canceled.load(Ordering::SeqCst), 2);
    assert_eq!(radar.snapshot().analytics.status, Status::Paused);
    assert!(!radar.request_network());
    advance(STALE).await;
    assert!(requests.try_recv().is_err());
    control.send_modify(|life| {
        life.paused = false;
        life.generation += 1;
    });
    settle().await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("ZZ")))
    );

    control.send_modify(|life| {
        life.suspended = true;
        life.generation += 1;
    });
    settle().await;
    assert_eq!(canceled.load(Ordering::SeqCst), 3);
    control.send_modify(|life| {
        life.suspended = false;
        life.generation += 1;
    });
    advance(START_INTERVAL).await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("ZZ")))
    );
    radar.set_enabled(false);
    settle().await;
    assert_eq!(canceled.load(Ordering::SeqCst), 4);
    radar.set_enabled(true);
    advance(START_INTERVAL).await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("ZZ")))
    );
    control.send_modify(|life| life.stopped = true);
    worker.await.unwrap();
    assert_eq!(canceled.load(Ordering::SeqCst), 5);
    assert_eq!(radar.snapshot().analytics.status, Status::Stopped);
}

#[tokio::test(start_paused = true)]
async fn timeout_and_retry_after_gate_all_scopes_and_cached_view_becomes_stale() {
    let control = life();
    let calls = Arc::new(AtomicUsize::new(0));
    let (radar, worker) = Radar::with_transport(control.subscribe(), |life| *life, {
        let calls = calls.clone();
        move |request| {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            async move {
                match call {
                    0 => Ok(reply(
                        &request,
                        Policy::Reusable {
                            fresh_for: STALE,
                            allow_stale: true,
                            allow_stale_capture: true,
                        },
                    )),
                    1 => std::future::pending().await,
                    _ => Err(Error::Http {
                        status: 429,
                        retry_after: Some(Duration::from_secs(3600)),
                    }),
                }
            }
        }
    });
    tokio::spawn(worker);
    radar.set_enabled(true);
    settle().await;
    advance(REFRESH).await;
    advance(TIMEOUT).await;
    let snap = radar.snapshot();
    assert_eq!(snap.analytics.last_error, Some(Error::Timeout));
    let delay = snap.backoff_remaining.unwrap();
    assert!((Duration::from_secs(60)..=Duration::from_secs(75)).contains(&delay));
    advance(delay).await;
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    advance(REFRESH).await;
    assert_eq!(radar.snapshot().analytics.status, Status::Stale);
    assert_eq!(
        radar.snapshot().analytics.age,
        Some(REFRESH * 2 + TIMEOUT + delay)
    );
    radar.set_scope(scope(Some("ZZ")));
    assert!(radar.request_network());
    settle().await;
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let remaining = radar.snapshot().backoff_remaining.unwrap();
    assert!(remaining > MAX_BACKOFF);
    advance(remaining).await;
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}

#[tokio::test(start_paused = true)]
async fn capture_preserves_cached_refresh_failure_until_success() {
    let control = life();
    let (success, complete) = tokio::sync::oneshot::channel();
    let mut complete = Some(complete);
    let mut calls = 0;
    let (radar, worker) = Radar::with_transport(
        control.subscribe(),
        |life| *life,
        move |request| {
            let call = calls;
            calls += 1;
            let complete = (call == 2).then(|| complete.take().unwrap());
            async move {
                if call == 1 {
                    return Err(Error::Transport);
                }
                if let Some(complete) = complete {
                    complete.await.unwrap();
                }
                Ok(reply(
                    &request,
                    Policy::Reusable {
                        fresh_for: STALE,
                        allow_stale: true,
                        allow_stale_capture: true,
                    },
                ))
            }
        },
    );
    tokio::spawn(worker);
    radar.set_enabled(true);
    settle().await;
    advance(REFRESH).await;
    advance(radar.snapshot().backoff_remaining.unwrap()).await;
    assert!(radar.snapshot().analytics.refreshing);
    assert!(matches!(
        radar.incident_cache(),
        IncidentCache::Cached {
            refresh_failed: true,
            ..
        }
    ));

    success.send(()).unwrap();
    settle().await;
    assert!(matches!(
        radar.incident_cache(),
        IncidentCache::Cached {
            refresh_failed: false,
            ..
        }
    ));
}

#[tokio::test(start_paused = true)]
async fn resume_keeps_refresh_deadline_and_bad_filters_wait_for_a_new_scope() {
    let control = life();
    let calls = Arc::new(AtomicUsize::new(0));
    let (radar, worker) = Radar::with_transport(control.subscribe(), |life| *life, {
        let calls = calls.clone();
        move |request| {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            std::future::ready(if call == 1 {
                Err(Error::Http {
                    status: 400,
                    retry_after: None,
                })
            } else {
                Ok(reply(&request, Policy::ViewOnly))
            })
        }
    });
    tokio::spawn(worker);
    radar.set_enabled(true);
    settle().await;
    control.send_modify(|life| {
        life.paused = true;
        life.generation += 1;
    });
    advance(START_INTERVAL).await;
    control.send_modify(|life| {
        life.paused = false;
        life.generation += 1;
    });
    settle().await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    advance(REFRESH - START_INTERVAL).await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(radar.snapshot().analytics.status, Status::ContractError);
    advance(STALE).await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    radar.set_scope(scope(Some("ZZ")));
    settle().await;
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(radar.snapshot().analytics.status, Status::Available);
}

#[tokio::test]
#[ignore = "explicit opt-in sends test filters and the current route's IP to StealthSurf"]
async fn live_smoke() {
    let control = life();
    let (radar, worker) = Radar::new(control.subscribe(), |life| *life);
    let worker = tokio::spawn(worker);
    let country = Some("RU".to_owned().try_into().unwrap());
    let region = "RU-MOW".to_owned().try_into().unwrap();
    let asn = 8359.try_into().unwrap();
    radar.set_scope(Scope::Summary {
        window: Window::Day,
        country: country.clone(),
    });
    radar.set_enabled(true);
    let mut scopes = [
        Scope::Region {
            window: Window::Day,
            region,
            asn: Some(asn),
            net_type: NetworkFilter::Mobile,
        },
        Scope::Isp {
            window: Window::Day,
            asn,
            country,
            region: None,
        },
    ]
    .into_iter();
    for label in ["summary", "region", "isp"] {
        await_live(&radar, label).await;
        if let Some(scope) = scopes.next() {
            radar.set_scope(scope);
        }
    }
    control.send_modify(|life| life.stopped = true);
    worker.await.unwrap();
}

#[tokio::test]
#[ignore = "explicit opt-in sends the current route's IP to StealthSurf"]
async fn live_smoke_default() {
    let control = life();
    let (radar, worker) = Radar::new(control.subscribe(), |life| *life);
    let worker = tokio::spawn(worker);
    radar.set_enabled(true);
    await_live(&radar, "summary default").await;
    control.send_modify(|life| life.stopped = true);
    worker.await.unwrap();
}

async fn await_live(radar: &Radar<Lifecycle>, label: &str) {
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(19), async {
        loop {
            let view = radar.snapshot().analytics;
            assert!(view.last_error.is_none(), "{label}: {:?}", view.last_error);
            if let Some(item) = view.observation {
                let analytics = item.data.analytics().unwrap();
                println!(
                    "{label}: {:?}, {:?}, {:.2}s",
                    view.status,
                    analytics.totals.sufficiency(),
                    started.elapsed().as_secs_f64()
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{label}: smoke deadline"));
}

#[tokio::test(start_paused = true)]
async fn manual_refresh_shares_spacing_and_backoff_and_cancels_on_pause() {
    let control = life();
    let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let (radar, worker) = Radar::with_transport(control.subscribe(), |life| *life, {
        let mut calls = 0;
        move |request| {
            calls += 1;
            tx.send(request.clone()).unwrap();
            std::future::ready(if calls == 2 {
                Err(Error::Http {
                    status: 429,
                    retry_after: Some(Duration::from_secs(90)),
                })
            } else {
                Ok(reply(&request, Policy::ViewOnly))
            })
        }
    });
    let worker = tokio::spawn(worker);
    assert!(!radar.request_refresh());
    radar.configure(true, scope(Some("ZZ")));
    settle().await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("ZZ")))
    );
    assert!(radar.request_refresh());
    assert!(!radar.request_refresh());
    assert!(radar.snapshot().refresh_pending);
    advance(START_INTERVAL - Duration::from_millis(1)).await;
    assert!(requests.try_recv().is_err());
    advance(Duration::from_millis(1)).await;
    assert_eq!(
        requests.try_recv().unwrap(),
        Request::Analytics(scope(Some("ZZ")))
    );
    assert_eq!(
        radar.snapshot().backoff_remaining,
        Some(Duration::from_secs(90))
    );
    assert!(radar.request_refresh());
    advance(Duration::from_secs(89)).await;
    assert!(requests.try_recv().is_err());

    control.send_modify(|life| {
        life.paused = true;
        life.generation += 1;
    });
    assert!(!radar.request_refresh());
    assert!(!radar.snapshot().refresh_pending);
    advance(Duration::from_secs(2)).await;
    assert!(requests.try_recv().is_err());
    assert_eq!(radar.snapshot().analytics.status, Status::Paused);
    drop(radar);
    worker.await.unwrap();
}
