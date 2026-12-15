//! Connections kept between exchanges. [`Pool`] decides which connection a
//! request may use; this module holds the sockets it speaks of.
//!
//! Nothing runs between exchanges: an idle connection is looked at only when a later
//! exchange uses the pool. The lock is never held across an await.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::future::Future;
use core::num::{NonZeroU32, NonZeroU64, NonZeroUsize};
use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::time::Instant;

use super::link::Link;
use crate::executor::Tick;
use crate::pool::{Lease, Pool, PoolConfig, PoolKey};

/// Bounds on kept connections, for [`Connector::pooled`](super::Connector::pooled). None has a
/// default. HTTP/1.1 carries one request at a time on each connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolLimits {
    /// Open connections per [`PoolKey`], busy and idle.
    pub max_per_key: NonZeroUsize,
    /// Open connections in all, busy and idle; the table is allocated once at this size.
    pub max_connections: NonZeroUsize,
    /// Milliseconds a connection may sit idle and still be used. Set it below the server's own
    /// keep-alive timeout: a server that closes while a request is on its way leaves that
    /// request's certainty `Unknown`.
    pub idle_expiry: NonZeroU64,
}

struct State {
    pool: Pool,
    /// Idle connections, by pool slot.
    idle: Vec<Option<Link>>,
    /// Exchanges waiting for a connection. Each is a future the consumer is polling, and it
    /// holds nothing here but its waker.
    waiting: BTreeMap<u64, Waker>,
    next: u64,
}

/// The pool every clone of a connector shares.
pub(super) struct Shared {
    limits: PoolLimits,
    epoch: Instant,
    state: Mutex<State>,
}

impl fmt::Debug for Shared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shared")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl Shared {
    pub(super) fn new(limits: PoolLimits) -> Self {
        let pool = Pool::new(PoolConfig {
            max_per_key: limits.max_per_key,
            max_in_flight: NonZeroU32::MIN,
            idle_expiry: limits.idle_expiry,
            max_connections: limits.max_connections,
        });
        Self {
            limits,
            epoch: Instant::now(),
            state: Mutex::new(State {
                pool,
                idle: Vec::new(),
                waiting: BTreeMap::new(),
                next: 0,
            }),
        }
    }

    pub(super) const fn max_connections(&self) -> usize {
        self.limits.max_connections.get()
    }

    /// Resolves once the pool grants `key` a connection. The caller bounds the wait.
    pub(super) const fn lease<'a>(self: &'a Arc<Self>, key: &'a PoolKey) -> Waiting<'a> {
        Waiting {
            shared: self,
            key,
            id: None,
        }
    }

    fn now(&self) -> Tick {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(Tick::MAX)
    }

    /// Each critical section leaves the state whole, so a poisoned lock still guards a valid one.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends a use: keeps `link` if there is one, else the connection is gone. Wakes every
    /// waiter, since any of them may now be served.
    fn release(&self, lease: Lease, link: Option<Link>) {
        let now = self.now();
        let mut state = self.lock();
        let ended = state.pool.checkin(lease, now, link.is_some());
        debug_assert!(ended.is_ok(), "a lease is released once");
        if let Some(slot) = state.idle.get_mut(lease.conn.get()) {
            *slot = link;
        }
        let waiting = core::mem::take(&mut state.waiting);
        drop(state);
        waiting.into_values().for_each(Waker::wake);
    }
}

impl State {
    /// A lease and the idle connection it names, if it names one.
    fn grant(&mut self, key: &PoolKey, now: Tick) -> Option<(Lease, Option<Link>)> {
        let mut closed = Vec::new();
        self.pool.expire(now, &mut closed);
        for (id, _) in closed {
            self.close(id.get());
        }
        let lease = match self.pool.checkout(key) {
            Ok(lease) => lease,
            Err(_) => {
                // Idle connections for other keys may be all that is in the way.
                let evicted = self.pool.evict_idle(key)?;
                self.close(evicted.get());
                self.pool.checkout(key).ok()?
            }
        };
        let slot = lease.conn.get();
        if self.idle.len() <= slot {
            self.idle.resize_with(slot.saturating_add(1), || None);
        }
        let link = self.idle.get_mut(slot).and_then(Option::take);
        debug_assert_eq!(link.is_none(), lease.fresh, "a kept lease has its socket");
        Some((lease, link))
    }

    fn close(&mut self, slot: usize) {
        if let Some(link) = self.idle.get_mut(slot) {
            *link = None;
        }
    }
}

/// Waits for a connection. Dropping it leaves the queue.
pub(super) struct Waiting<'a> {
    shared: &'a Arc<Shared>,
    key: &'a PoolKey,
    id: Option<u64>,
}

impl Future for Waiting<'_> {
    type Output = Leased;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Leased> {
        let shared = self.shared;
        let now = shared.now();
        let mut state = shared.lock();
        if let Some((lease, link)) = state.grant(self.key, now) {
            return Poll::Ready(Leased {
                shared: Arc::clone(shared),
                lease: Some(lease),
                link,
            });
        }
        let id = self.id.unwrap_or(state.next);
        if self.id.is_none() {
            state.next = state.next.wrapping_add(1);
        }
        let _replaced = state.waiting.insert(id, cx.waker().clone());
        drop(state);
        self.id = Some(id);
        Poll::Pending
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            let _waker = self.shared.lock().waiting.remove(&id);
        }
    }
}

/// The right to use one connection. Dropping it without [`keep`](Self::keep) gives up the
/// connection, so a failed or dropped exchange never returns one to the pool.
pub(super) struct Leased {
    shared: Arc<Shared>,
    lease: Option<Lease>,
    link: Option<Link>,
}

impl Leased {
    /// The kept connection; `None` means the caller opens one.
    pub(super) const fn take(&mut self) -> Option<Link> {
        self.link.take()
    }

    /// Returns a connection that another exchange may use.
    pub(super) fn keep(mut self, link: Link) {
        if let Some(lease) = self.lease.take() {
            self.shared.release(lease, Some(link));
        }
    }
}

impl Drop for Leased {
    fn drop(&mut self) {
        if let Some(lease) = self.lease.take() {
            self.shared.release(lease, None);
        }
    }
}
