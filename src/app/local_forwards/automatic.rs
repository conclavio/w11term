use super::{LocalForwardStatus, Origin};
use std::{cell::RefCell, collections::BTreeMap, sync::Arc};
use tokio::sync::watch;
use w11term::ssh::{VerifiedSshPeer, VerifiedSshRoute};

thread_local! {
    // All app windows run on the UI thread. The owning pane keeps the listener.
    static REGISTRY: RefCell<Registry> = RefCell::default();
}

#[derive(Clone)]
pub(super) struct Key {
    local: u16,
    remote: u16,
    route: Arc<VerifiedSshRoute>,
}

impl Key {
    pub(super) fn new(local: u16, remote: u16, route: Arc<VerifiedSshRoute>) -> Self {
        Self {
            local,
            remote,
            route,
        }
    }

    pub(super) fn ports(&self) -> (u16, u16) {
        (self.local, self.remote)
    }

    fn matches(&self, other: &Self) -> bool {
        self.ports() == other.ports()
            && (Arc::ptr_eq(&self.route, &other.route)
                || (same_peer(&self.route.destination, &other.route.destination)
                    && self.route.jump_hosts.len() == other.route.jump_hosts.len()
                    && self
                        .route
                        .jump_hosts
                        .iter()
                        .zip(&other.route.jump_hosts)
                        .all(|(a, b)| same_peer(a, b))))
    }
}

fn same_peer(a: &VerifiedSshPeer, b: &VerifiedSshPeer) -> bool {
    a.host == b.host
        && a.user == b.user
        && a.port == b.port
        && a.key_fingerprint == b.key_fingerprint
        && a.authentication == b.authentication
        && a.host_key_alias == b.host_key_alias
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Owner {
    pub(super) origin: Origin,
    pub(super) id: u64,
    pub(super) name: Option<String>,
}

pub(super) struct Ready {
    pub(super) owner: Owner,
    pub(super) local: u16,
    pub(super) remote: u16,
    pub(super) status: LocalForwardStatus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Decision {
    TryBind,
    Shared,
    Releasing,
    Suppressed,
}

struct Claim {
    key: Key,
    owner: Owner,
    status: watch::Receiver<LocalForwardStatus>,
    stopping: bool,
}

impl Claim {
    fn running(&self) -> bool {
        self.status.has_changed().is_ok() && self.status.borrow().running
    }
}

#[derive(Default)]
struct Registry {
    claims: BTreeMap<u16, Claim>,
    // Include established transports whose pane has yet to reconcile.
    stopped_through: BTreeMap<u16, u64>,
    revision: watch::Sender<()>,
}

impl Registry {
    fn lookup(&self, key: &Key) -> Option<Ready> {
        let claim = self.claims.get(&key.local)?;
        if claim.stopping || !claim.key.matches(key) {
            return None;
        }
        let status = claim.status.borrow().clone();
        (status.running && claim.status.has_changed().is_ok()).then(|| Ready {
            owner: claim.owner.clone(),
            local: claim.key.local,
            remote: claim.key.remote,
            status,
        })
    }

    fn decide(&self, key: &Key, transport: u64) -> Decision {
        if let Some(claim) = self.claims.get(&key.local)
            && claim.key.matches(key)
            && claim.running()
        {
            return if claim.stopping {
                Decision::Releasing
            } else {
                Decision::Shared
            };
        }
        if self
            .stopped_through
            .get(&key.local)
            .is_some_and(|&cutoff| transport <= cutoff)
        {
            Decision::Suppressed
        } else {
            Decision::TryBind
        }
    }

    fn claim(
        &mut self,
        key: Key,
        owner: Owner,
        status: watch::Receiver<LocalForwardStatus>,
    ) -> bool {
        if self
            .claims
            .get(&key.local)
            .is_some_and(|active| active.key.matches(&key) && active.running())
        {
            return false;
        }
        self.claims.insert(
            key.local,
            Claim {
                key,
                owner,
                status,
                stopping: false,
            },
        );
        self.revision.send_replace(());
        true
    }

    fn stop(&mut self, local: u16, id: u64, authenticated_through: u64) -> bool {
        let Some(claim) = self
            .claims
            .get_mut(&local)
            .filter(|claim| claim.owner.id == id)
        else {
            return false;
        };
        let cutoff = self.stopped_through.entry(local).or_default();
        if claim.stopping && *cutoff >= authenticated_through {
            return false;
        }
        claim.stopping = true;
        *cutoff = (*cutoff).max(authenticated_through);
        self.revision.send_replace(());
        true
    }

    fn reap(&mut self) -> bool {
        let previous = self.claims.len();
        self.claims.retain(|_, claim| claim.running());
        let changed = self.claims.len() != previous;
        if changed {
            self.revision.send_replace(());
        }
        changed
    }
}

pub(super) fn lookup(key: &Key) -> Option<Ready> {
    REGISTRY.with_borrow(|registry| registry.lookup(key))
}

pub(super) fn decide(key: &Key, transport: u64) -> Decision {
    REGISTRY.with_borrow(|registry| registry.decide(key, transport))
}

pub(super) fn claim(key: Key, owner: Owner, status: watch::Receiver<LocalForwardStatus>) -> bool {
    REGISTRY.with_borrow_mut(|registry| registry.claim(key, owner, status))
}

pub(super) fn stop(local: u16, id: u64, authenticated_through: u64) -> bool {
    REGISTRY.with_borrow_mut(|registry| registry.stop(local, id, authenticated_through))
}

pub(super) fn reap() -> bool {
    REGISTRY.with_borrow_mut(Registry::reap)
}

pub(super) fn subscribe() -> watch::Receiver<()> {
    REGISTRY.with_borrow(|registry| registry.revision.subscribe())
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::{InitialSshAlgorithms, VerifiedSshAuthentication};

    fn route() -> VerifiedSshRoute {
        let peer = |host: &str| VerifiedSshPeer {
            host: host.into(),
            user: "operator".into(),
            port: 22,
            key_fingerprint: format!("SHA256:{host}"),
            authentication: VerifiedSshAuthentication::Password,
            host_key_alias: None,
            initial_algorithms: None,
        };
        VerifiedSshRoute {
            destination: peer("destination"),
            jump_hosts: vec![peer("first"), peer("second")],
        }
    }

    fn owner(pane: u64, id: u64) -> Owner {
        Owner {
            origin: Origin {
                pane,
                generation: 7,
            },
            id,
            name: Some("Development server".into()),
        }
    }

    fn listener() -> (
        watch::Sender<LocalForwardStatus>,
        watch::Receiver<LocalForwardStatus>,
    ) {
        watch::channel(LocalForwardStatus {
            running: true,
            active_clients: 0,
            last_error: None,
        })
    }

    #[test]
    fn matching_uses_verified_peers_in_route_order_and_both_ports() {
        let route = route();
        let expected = Key::new(15432, 5432, Arc::new(route.clone()));
        let mut other = route.clone();
        other.destination.initial_algorithms = Some(InitialSshAlgorithms {
            key_exchange: "different key exchange".into(),
            host_key: "different host algorithm".into(),
            cipher: "different cipher".into(),
            strict_key_exchange: true,
        });
        assert!(expected.matches(&Key::new(15432, 5432, Arc::new(other))));

        let changes: [fn(&mut VerifiedSshRoute); 9] = [
            |route| route.destination.host = "other".into(),
            |route| route.destination.user = "other".into(),
            |route| route.destination.port = 2222,
            |route| route.destination.key_fingerprint = "SHA256:other".into(),
            |route| {
                route.destination.authentication = VerifiedSshAuthentication::KeyboardInteractive
            },
            |route| route.destination.host_key_alias = Some("other".into()),
            |route| route.jump_hosts[0].key_fingerprint = "SHA256:other".into(),
            |route| route.jump_hosts.swap(0, 1),
            |route| route.jump_hosts.clear(),
        ];
        for change in changes {
            let mut other = route.clone();
            change(&mut other);
            assert!(!expected.matches(&Key::new(15432, 5432, Arc::new(other))));
        }
        assert!(!expected.matches(&Key::new(15433, 5432, Arc::new(route.clone()))));
        assert!(!expected.matches(&Key::new(15432, 5433, Arc::new(route))));
    }

    #[test]
    fn shares_the_claim_until_release_and_notifies_only_on_registry_changes() {
        let key = Key::new(8080, 80, Arc::new(route()));
        let conflict = Key::new(8080, 81, Arc::new(route()));
        let mut registry = Registry::default();
        let mut changes = registry.revision.subscribe();
        assert!(!changes.has_changed().unwrap());
        assert_eq!(registry.decide(&key, 1), Decision::TryBind);

        let (first, status) = listener();
        assert!(registry.claim(key.clone(), owner(10, 1), status));
        assert!(changes.has_changed().unwrap());
        changes.borrow_and_update();
        let (second, status) = listener();
        assert!(!registry.claim(key.clone(), owner(11, 2), status.clone()));
        assert_eq!(registry.decide(&key, 2), Decision::Shared);
        assert_eq!(registry.decide(&conflict, 2), Decision::TryBind);
        assert!(registry.lookup(&conflict).is_none());
        let ready = registry.lookup(&key).unwrap();
        assert_eq!(ready.owner, owner(10, 1));
        assert_eq!((ready.local, ready.remote), (8080, 80));

        first.send_modify(|status| status.active_clients = 1);
        assert_eq!(registry.lookup(&key).unwrap().status.active_clients, 1);
        assert!(!registry.reap());
        assert!(!changes.has_changed().unwrap());
        first.send_modify(|status| status.running = false);
        assert!(registry.reap());
        assert!(changes.has_changed().unwrap());
        changes.borrow_and_update();
        assert!(!registry.reap());
        assert!(!changes.has_changed().unwrap());
        assert_eq!(registry.decide(&key, 2), Decision::TryBind);
        assert!(registry.claim(key.clone(), owner(11, 2), status));
        assert_eq!(registry.lookup(&key).unwrap().owner, owner(11, 2));
        drop(second);
        assert!(registry.reap());
        assert!(registry.lookup(&key).is_none());
    }

    #[test]
    fn explicit_stop_suppresses_older_transports_for_only_the_stopped_port() {
        let route = Arc::new(route());
        let key = Key::new(8080, 80, Arc::clone(&route));
        let incompatible = Key::new(8080, 81, Arc::clone(&route));
        let other_port = Key::new(8081, 80, route);
        let mut registry = Registry::default();
        let (first, status) = listener();
        assert!(registry.claim(key.clone(), owner(1, 10), status));
        let mut changes = registry.revision.subscribe();
        assert!(!registry.stop(8080, 9, 100));
        assert!(!changes.has_changed().unwrap());
        assert!(registry.stop(8080, 10, 2));
        assert!(changes.has_changed().unwrap());
        changes.borrow_and_update();
        assert!(!registry.stop(8080, 10, 1));
        assert!(!changes.has_changed().unwrap());
        assert_eq!(registry.decide(&key, 3), Decision::Releasing);
        assert!(registry.lookup(&key).is_none());
        assert_eq!(registry.decide(&incompatible, 2), Decision::Suppressed);
        assert_eq!(registry.decide(&incompatible, 3), Decision::TryBind);
        assert_eq!(registry.decide(&other_port, 1), Decision::TryBind);

        first.send_modify(|status| status.running = false);
        assert!(registry.reap());
        assert_eq!(registry.decide(&key, 1), Decision::Suppressed);
        assert_eq!(registry.decide(&key, 2), Decision::Suppressed);
        assert_eq!(registry.decide(&key, 3), Decision::TryBind);

        let (fresh, status) = listener();
        assert!(registry.claim(key.clone(), owner(2, 11), status));
        assert!(!registry.stop(8080, 10, 100));
        assert_eq!(registry.decide(&key, 2), Decision::Shared);
        assert_eq!(registry.decide(&incompatible, 2), Decision::Suppressed);
        assert_eq!(registry.decide(&incompatible, 3), Decision::TryBind);
        fresh.send_modify(|status| status.running = false);
        assert!(registry.reap());
        assert_eq!(registry.decide(&key, 2), Decision::Suppressed);
        assert_eq!(registry.decide(&key, 3), Decision::TryBind);
    }

    #[test]
    fn a_successful_bind_can_replace_a_completed_claim_before_reaping() {
        let key = Key::new(8080, 80, Arc::new(route()));
        let mut registry = Registry::default();
        let (first, status) = listener();
        assert!(registry.claim(key.clone(), owner(1, 10), status));
        first.send_modify(|status| status.running = false);
        let (_fresh, status) = listener();
        assert!(registry.claim(key.clone(), owner(2, 11), status));
        assert!(!registry.reap());
        assert_eq!(registry.lookup(&key).unwrap().owner, owner(2, 11));
    }
}
