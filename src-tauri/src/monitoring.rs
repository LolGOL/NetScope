use crate::incident;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct State {
    pub paused: bool,
    pub suspended: bool,
    pub stopped: bool,
    pub generation: u64,
    pub power_generation: u64,
    pub changed_at: Instant,
    pub changed_at_ms: Option<u64>,
}

pub(crate) type Control = watch::Sender<State>;
pub(crate) type Subscription = watch::Receiver<State>;

pub(crate) fn new() -> Control {
    watch::channel(State {
        paused: false,
        suspended: false,
        stopped: false,
        generation: 0,
        power_generation: 0,
        changed_at: Instant::now(),
        changed_at_ms: None,
    })
    .0
}

pub(crate) fn set_paused(
    control: &Control,
    incidents: &incident::Engine,
    paused: bool,
) -> Result<(), &'static str> {
    let mut result = Ok(());
    control.send_if_modified(|state| {
        if state.paused == paused || state.stopped {
            return false;
        }
        result = incidents.set_paused(paused);
        if result.is_err() {
            return false;
        }
        state.paused = paused;
        mark_boundary(state);
        true
    });
    result
}

fn mark_boundary(state: &mut State) {
    state.generation += 1;
    state.changed_at = Instant::now();
    state.changed_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| time.as_millis().try_into().ok());
}

#[cfg(any(windows, test))]
pub(crate) fn power_change(control: &Control, incidents: &incident::Engine, suspended: bool) {
    control.send_if_modified(|state| {
        if state.stopped || (suspended && state.suspended) {
            return false;
        }
        incidents.power_boundary(suspended);
        state.suspended = suspended;
        if !suspended {
            state.power_generation += 1;
        }
        mark_boundary(state);
        true
    });
}

pub(crate) fn shutdown(control: &Control) {
    control.send_if_modified(|state| {
        let changed = !state.stopped;
        state.stopped = true;
        changed
    });
}

pub(crate) async fn wait(control: &mut Subscription, delay: Duration) {
    let _ = tokio::time::timeout(delay, control.changed()).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_is_rejected_during_capture_and_blocks_new_captures() {
        let control = new();
        let incidents = incident::Engine::new(None);
        incidents.start("", "", None).unwrap();
        assert!(set_paused(&control, &incidents, true).is_err());
        assert_eq!(control.borrow().generation, 0);
        incidents.stop().unwrap();
        set_paused(&control, &incidents, true).unwrap();
        set_paused(&control, &incidents, true).unwrap();
        assert_eq!(control.borrow().generation, 1);
        assert!(incidents.start("", "", None).is_err());
        set_paused(&control, &incidents, false).unwrap();
        assert_eq!(control.borrow().generation, 2);
        incidents.start("", "", None).unwrap();
    }

    #[test]
    fn power_boundaries_interrupt_capture_and_preserve_user_pause() {
        let control = new();
        let incidents = incident::Engine::new(None);
        let id = incidents.start("", "", None).unwrap();
        power_change(&control, &incidents, true);
        assert!(control.borrow().suspended);
        assert!(!incidents.is_capturing());
        assert!(incidents.has_unsaved_capture());
        assert!(incidents.start("", "", None).is_err());
        power_change(&control, &incidents, true);
        assert_eq!(control.borrow().generation, 1);
        power_change(&control, &incidents, false);
        assert!(!control.borrow().suspended);
        assert_eq!(control.borrow().power_generation, 1);
        assert!(incidents.get(&id).is_some());

        set_paused(&control, &incidents, true).unwrap();
        power_change(&control, &incidents, true);
        power_change(&control, &incidents, false);
        assert!(control.borrow().paused);
        assert!(incidents.start("", "", None).is_err());
    }
}
