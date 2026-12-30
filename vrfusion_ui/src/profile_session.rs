//! Offline revocable profile/session authorization. No network, filesystem, or hardware.
//! Route and install identity are evidence, not authentication. Each operation captures
//! its own deadline; later fresh polls cannot extend already-issued permits.
use crate::profile_store::{Pair, Selection};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Default)]
struct Gate {
    epoch: u64,
    binding_revision: u64,
    deadline: Option<Instant>,
    exhausted: bool,
}

/// Private capability for an explicit optical operation or bounded phone setting. No IDs in Debug.
#[derive(Clone)]
pub(crate) struct Permit {
    gate: Arc<Mutex<Gate>>,
    epoch: u64,
    deadline: Instant,
    // Non-optical settings have a separate, bounded binding-only authorization.
    binding_issued: Option<Instant>,
}
impl std::fmt::Debug for Permit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Permit(<redacted>)")
    }
}
impl PartialEq for Permit {
    fn eq(&self, other: &Self) -> bool {
        self.same_epoch(other) && self.deadline == other.deadline
    }
}
impl Eq for Permit {}
impl Permit {
    pub(crate) fn valid_at(&self, now: Instant) -> bool {
        if now >= self.deadline {
            return false;
        }
        self.gate.lock().ok().is_some_and(|gate| {
            self.valid_locked(&gate,now)
        })
    }
    /// Runtime checks sample time only after acquiring the gate, so waiting
    /// for revocation/commit cannot make a pre-lock timestamp stale.
    pub(crate) fn valid_now(&self) -> bool {
        self.gate.lock().ok().is_some_and(|gate| {
            let now = Instant::now();
            self.valid_locked(&gate,now)
        })
    }
    fn valid_locked(&self,gate:&Gate,now:Instant)->bool {
        !gate.exhausted&&gate.epoch==self.epoch&&now<self.deadline&&match self.binding_issued {
            Some(issued)=>now>=issued,
            None=>gate.deadline.is_some_and(|deadline|now<deadline),
        }
    }

    /// One explicitly requested action may require a stricter independent
    /// evidence deadline. It cannot extend the primary route permit.
    pub(crate) fn limited(&self,deadline:Instant,now:Instant)->Option<Self>{
        let permit=Self{gate:self.gate.clone(),epoch:self.epoch,deadline:self.deadline.min(deadline),binding_issued:self.binding_issued};
        permit.valid_at(now).then_some(permit)
    }
    pub(crate) fn same_epoch(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.gate, &other.gate) && self.epoch == other.epoch && self.binding_issued.is_some()==other.binding_issued.is_some()
    }
}

/// Storage operations additionally bind the exact shared Selection and permit deadline.
#[derive(Clone)]
pub(crate) struct ProfilePermit {
    permit: Permit,
    selection: Selection,
    current: Arc<Mutex<Option<Selection>>>,
}
impl ProfilePermit {
    pub(crate) fn selection(&self) -> &Selection {
        &self.selection
    }
    pub(crate) fn shared_selection(&self) -> &Mutex<Option<Selection>> {
        &self.current
    }
    pub(crate) fn deadline(&self) -> Instant {
        self.permit.deadline
    }
    /// Check before showing/using completion, even if its disk commit was successful.
    pub(crate) fn valid_at(&self, now: Instant) -> bool {
        self.permit.valid_at(now)
            && self
                .current
                .lock()
                .ok()
                .is_some_and(|selection| selection.as_ref() == Some(&self.selection))
    }
    pub(crate) fn valid_now(&self) -> bool {
        let Ok(gate) = self.permit.gate.lock() else {
            return false;
        };
        let Ok(selection) = self.current.lock() else {
            return false;
        };
        let now = Instant::now();
        !gate.exhausted
            && gate.epoch == self.permit.epoch
            && now < self.permit.deadline
            && gate.deadline.is_some_and(|deadline| now < deadline)
            && selection.as_ref() == Some(&self.selection)
    }
    pub(crate) fn send_permit(&self) -> Permit {
        self.permit.clone()
    }
}

/// Clone held by the telemetry publisher. It can only revoke; never authorize.
#[derive(Clone)]
pub(crate) struct BindingRevoker {
    gate: Arc<Mutex<Gate>>,
    selection: Arc<Mutex<Option<Selection>>>,
}
impl BindingRevoker {
    /// Call before publishing a different bound route (including unbound).
    pub(crate) fn invalidate(&self) -> u64 {
        let Ok(mut gate) = self.gate.lock() else {
            if let Ok(mut selection) = self.selection.lock() {
                *selection = None;
            }
            return u64::MAX;
        };
        gate.deadline = None;
        if let Some(revision) = gate.binding_revision.checked_add(1) {
            gate.binding_revision = revision;
        } else {
            gate.exhausted = true;
        }
        if let Some(epoch) = gate.epoch.checked_add(1) {
            gate.epoch = epoch;
        } else {
            gate.exhausted = true;
        }
        if let Ok(mut selection) = self.selection.lock() {
            *selection = None;
        } else {
            gate.exhausted = true;
        }
        gate.binding_revision
    }
}

pub(crate) struct ProfileSession<R> {
    route: Option<R>,
    pair: Option<Pair>,
    gate: Arc<Mutex<Gate>>,
    selection: Arc<Mutex<Option<Selection>>>,
}
impl<R: Eq> Default for ProfileSession<R> {
    fn default() -> Self {
        Self {
            route: None,
            pair: None,
            gate: Arc::new(Mutex::new(Gate::default())),
            selection: Arc::new(Mutex::new(None)),
        }
    }
}
impl<R: Eq> ProfileSession<R> {
    /// Observe only an exact current route and its own expiry, never retained hints.
    /// Identity evidence is optional. Unknown route allows no persistence or auto-apply.
    /// Return true when old queued/draft/preview state must be discarded.
    #[cfg(test)]
    pub(crate) fn observe(
        &mut self,
        route: Option<(R, Instant)>,
        evidence: Option<(Pair, Instant)>,
        now: Instant,
    ) -> bool {
        let revision = self
            .gate
            .lock()
            .ok()
            .map_or(u64::MAX, |gate| gate.binding_revision);
        self.observe_fenced(route, evidence, now, revision)
    }
    pub(crate) fn binding_revoker(&self) -> BindingRevoker {
        BindingRevoker {
            gate: self.gate.clone(),
            selection: self.selection.clone(),
        }
    }
    /// Reject a cloned UI frame if telemetry revoked its binding before observe.
    pub(crate) fn observe_fenced(
        &mut self,
        route: Option<(R, Instant)>,
        evidence: Option<(Pair, Instant)>,
        now: Instant,
        revision: u64,
    ) -> bool {
        let route = route.filter(|(_, deadline)| now < *deadline);
        let evidence = evidence.filter(|(_, deadline)| route.is_some() && now < *deadline);
        let deadline = route.as_ref().map(|(_, route_deadline)| {
            evidence
                .as_ref()
                .map_or(*route_deadline, |(_, id_deadline)| {
                    (*route_deadline).min(*id_deadline)
                })
        });
        let route = route.map(|(route, _)| route);
        let pair = evidence.map(|(pair, _)| pair);
        let Ok(mut gate) = self.gate.lock() else {
            if let Ok(mut selection) = self.selection.lock() {
                *selection = None;
            }
            return true;
        };
        if gate.binding_revision != revision || gate.exhausted {
            return true;
        }
        let Ok(mut selection) = self.selection.lock() else {
            gate.deadline = None;
            gate.exhausted = true;
            return true;
        };
        let expired = gate.deadline.is_some_and(|old| now >= old);
        // If evidence gets a stricter deadline, old storage permits must also
        // fail, even though their captured deadline was longer.
        let shortened = gate
            .deadline
            .zip(deadline)
            .is_some_and(|(old, new)| new < old);
        let reopened = gate.deadline.is_none() && route.is_some();
        let changed = self.route != route || self.pair != pair || expired || shortened || reopened;
        if changed {
            *selection = None;
            gate.deadline = None;
            match gate.epoch.checked_add(1) {
                Some(epoch) => gate.epoch = epoch,
                None => gate.exhausted = true,
            }
        }
        self.route = route;
        self.pair = pair;
        if gate.exhausted {
            *selection = None;
            return true;
        }
        gate.deadline = deadline;
        if changed {
            *selection = self
                .pair
                .as_ref()
                .and_then(|pair| Selection::new(pair.clone(), gate.epoch).ok());
        }
        changed
    }
    /// Explicit same-address reselection, Stop, or shutdown invalidates the epoch.
    pub(crate) fn revoke(&mut self) {
        if let Ok(mut gate) = self.gate.lock() {
            gate.deadline = None;
            match gate.epoch.checked_add(1) {
                Some(epoch) => gate.epoch = epoch,
                None => gate.exhausted = true,
            }
            if let Ok(mut selection) = self.selection.lock() {
                *selection = None;
            }
        } else if let Ok(mut selection) = self.selection.lock() {
            *selection = None;
        }
        self.route = None;
        self.pair = None;
    }
    /// A separately verified explicit phone-setting action may queue only for
    /// this observed binding revision/epoch for 500 ms. Never grants optics or
    /// profile authority, and cannot be extended by a later receipt.
    pub(crate) fn binding_send_permit(&self,revision:u64,now:Instant)->Option<Permit> {
        let gate=self.gate.lock().ok()?;
        if gate.exhausted||gate.binding_revision!=revision{return None;}
        let deadline=now.checked_add(std::time::Duration::from_millis(500))?;
        Some(Permit{gate:self.gate.clone(),epoch:gate.epoch,deadline,binding_issued:Some(now)})
    }

    /// Caller invokes only after an explicit manual optics action. No profile writes.
    pub(crate) fn manual_permit(&self, now: Instant) -> Option<Permit> {
        let gate = self.gate.lock().ok()?;
        let deadline = gate.deadline?;
        if gate.exhausted || now >= deadline || self.route.is_none() {
            return None;
        }
        Some(Permit {
            gate: self.gate.clone(),
            epoch: gate.epoch,
            deadline,
            binding_issued:None,
        })
    }
    /// Caller invokes only on explicit profile load/apply/save/import/rollback action.
    pub(crate) fn profile_permit(&self, now: Instant) -> Option<ProfilePermit> {
        let permit = self.manual_permit(now)?;
        let selection = self.selection.lock().ok()?.clone()?;
        let result = ProfilePermit {
            permit,
            selection,
            current: self.selection.clone(),
        };
        result.valid_at(now).then_some(result)
    }
}
impl<R> Drop for ProfileSession<R> {
    fn drop(&mut self) {
        // Worker permits must fail after the owning UI disappears, even before TTL.
        if let Ok(mut gate) = self.gate.lock() {
            gate.deadline = None;
            gate.exhausted = true;
            if let Ok(mut selection) = self.selection.lock() {
                *selection = None;
            }
        } else if let Ok(mut selection) = self.selection.lock() {
            *selection = None;
        }
    }
}
