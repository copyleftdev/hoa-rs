//! The pool's transitions.

use alloc::vec::Vec;

use super::{CloseReason, Conn, ConnId, Lease, Pool, PoolConfig, PoolError, PoolKey};
use crate::executor::Tick;

impl Pool {
    /// A pool. Allocates its table once, here.
    #[must_use]
    pub fn new(config: PoolConfig) -> Self {
        Self {
            config,
            conns: Vec::with_capacity(config.max_connections.get()),
        }
    }

    /// Closes every connection idle for `idle_expiry` ticks at `now`, writing each to `closed`.
    pub fn expire(&mut self, now: Tick, closed: &mut Vec<(ConnId, CloseReason)>) {
        let expiry = self.config.idle_expiry.get();
        for (i, conn) in self.conns.iter_mut().enumerate() {
            let stale = conn
                .idle_since
                .is_some_and(|since| now.saturating_sub(since) >= expiry);
            if conn.open && stale {
                conn.open = false;
                closed.push((ConnId(i), CloseReason::Idle));
            }
        }
    }

    /// A lease for `key`: the lowest open connection with room that may carry it, else a new
    /// one within the bounds. Call [`expire`](Self::expire) first at the same tick.
    ///
    /// # Errors
    /// `Saturated` when no connection may carry it and none may be opened.
    pub fn checkout(&mut self, key: &PoolKey) -> Result<Lease, PoolError> {
        let room = self.config.max_in_flight.get();
        let reuse = self
            .conns
            .iter()
            .position(|c| c.open && c.fit && c.in_flight < room && c.key.reusable_for(key));
        if let Some(i) = reuse {
            return self.take(i, false);
        }
        let same_key = self
            .conns
            .iter()
            .filter(|c| c.open && c.key.reusable_for(key))
            .count();
        if same_key >= self.config.max_per_key.get() {
            return Err(PoolError::Saturated);
        }
        if let Some(i) = self.conns.iter().position(|c| !c.open) {
            let slot = self.conns.get_mut(i).ok_or(PoolError::UnknownLease)?;
            *slot = Conn {
                key: key.clone(),
                in_flight: 0,
                idle_since: None,
                open: true,
                fit: true,
            };
            return self.take(i, true);
        }
        if self.conns.len() >= self.config.max_connections.get() {
            return Err(PoolError::Saturated);
        }
        self.conns.push(Conn {
            key: key.clone(),
            in_flight: 0,
            idle_since: None,
            open: true,
            fit: true,
        });
        self.take(self.conns.len() - 1, true)
    }

    /// Closes the connection idle longest, so that a full table has a slot for `key`. Does
    /// nothing when `key` is at its own limit, since no other key's connection stands in its way.
    #[cfg(feature = "http1")]
    pub(crate) fn evict_idle(&mut self, key: &PoolKey) -> Option<ConnId> {
        let same_key = self
            .conns
            .iter()
            .filter(|c| c.open && c.key.reusable_for(key))
            .count();
        if same_key >= self.config.max_per_key.get() {
            return None;
        }
        let (i, conn) = self
            .conns
            .iter_mut()
            .enumerate()
            .filter(|(_, c)| c.open && c.idle_since.is_some())
            .min_by_key(|(_, c)| c.idle_since)?;
        debug_assert_eq!(conn.in_flight, 0, "an idle connection carries nothing");
        conn.open = false;
        Some(ConnId(i))
    }

    /// Ends a use. An unfit use stops the connection taking new requests; it closes when its
    /// last request returns. The last use of a fit one starts its idle time at `now`. Returns
    /// the reason if it closed.
    ///
    /// # Errors
    /// `UnknownLease` if the lease names no open connection in use.
    pub fn checkin(
        &mut self,
        lease: Lease,
        now: Tick,
        fit: bool,
    ) -> Result<Option<CloseReason>, PoolError> {
        let conn = self
            .conns
            .get_mut(lease.conn.0)
            .ok_or(PoolError::UnknownLease)?;
        if !conn.open || conn.in_flight == 0 {
            return Err(PoolError::UnknownLease);
        }
        conn.in_flight -= 1;
        conn.fit &= fit;
        if conn.in_flight > 0 {
            return Ok(None);
        }
        if !conn.fit {
            conn.open = false;
            return Ok(Some(CloseReason::Unfit));
        }
        conn.idle_since = Some(now);
        Ok(None)
    }

    /// Open connections now.
    #[must_use]
    pub fn open_connections(&self) -> usize {
        self.conns.iter().filter(|c| c.open).count()
    }

    fn take(&mut self, i: usize, fresh: bool) -> Result<Lease, PoolError> {
        let conn = self.conns.get_mut(i).ok_or(PoolError::UnknownLease)?;
        debug_assert!(conn.open, "only an open connection is leased");
        conn.in_flight += 1;
        conn.idle_since = None;
        Ok(Lease {
            conn: ConnId(i),
            fresh,
        })
    }
}
