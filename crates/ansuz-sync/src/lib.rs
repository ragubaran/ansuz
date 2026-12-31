//! Opt-in offline mutation queueing and deterministic conflict resolution (`ansuz-sync`).
//!
//! Plugs into [`ansuz_core::App`] as a custom effect payload (`Effect::Custom(SyncEffect<...>)`).
//! Apps that do not need multi-device sync never depend on this crate.

use ansuz_core::time::InstantMillis;
use std::fmt::Write as _;

/// Monotonic Lamport-style logical clock combined with a node identifier for deterministic
/// Last-Write-Wins (LWW) conflict resolution.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HlcTimestamp {
    /// Physical or monotonic millisecond timestamp.
    pub wall_millis: InstantMillis,
    /// Logical counter incremented on same-millisecond events.
    pub logical_counter: u32,
    /// Deterministic tie-breaker node identifier.
    pub node_id: String,
}

impl HlcTimestamp {
    /// Creates a new hybrid logical clock timestamp.
    #[must_use]
    pub const fn new(wall_millis: InstantMillis, logical_counter: u32, node_id: String) -> Self {
        Self {
            wall_millis,
            logical_counter,
            node_id,
        }
    }
}

/// A remote timestamp is further ahead of this node's clock than the configured drift allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClockDrift {
    /// Wall time claimed by the remote timestamp.
    pub remote_wall: InstantMillis,
    /// This node's host time when it arrived.
    pub now: InstantMillis,
    /// The largest lead, in milliseconds, that is accepted.
    pub max_drift_ms: u64,
}

/// Issues monotonic [`HlcTimestamp`]s for one node, so a clock that stalls or runs backwards
/// never produces a timestamp that sorts before an earlier one.
///
/// Remote timestamps further ahead of host time than `max_drift_ms` are refused: accepting one
/// would drag every later local timestamp, and every last-write-wins merge, into that future.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlcClock {
    node_id: String,
    max_drift_ms: u64,
    last_wall: InstantMillis,
    last_counter: u32,
}

impl HlcClock {
    /// Creates a clock for `node_id` that accepts remote timestamps at most `max_drift_ms` ahead of
    /// host time.
    #[must_use]
    pub const fn new(node_id: String, max_drift_ms: u64) -> Self {
        Self {
            node_id,
            max_drift_ms,
            last_wall: InstantMillis::from_millis(0),
            last_counter: 0,
        }
    }

    /// Timestamp for a local event at host time `now`.
    pub fn tick(&mut self, now: InstantMillis) -> HlcTimestamp {
        let wall = now.max(self.last_wall);
        let seen = (wall == self.last_wall).then_some(self.last_counter);
        self.issue(wall, seen)
    }

    /// Checks `remote` against the drift limit without changing the clock. Call it before
    /// [`LwwRegister::merge`]: an unchecked far-future timestamp wins every merge forever.
    ///
    /// # Errors
    ///
    /// Returns [`ClockDrift`] if `remote` is ahead of `now` by more than the limit.
    pub fn admit(&self, remote: &HlcTimestamp, now: InstantMillis) -> Result<(), ClockDrift> {
        let limit = now.as_millis().saturating_add(self.max_drift_ms);
        if remote.wall_millis.as_millis() > limit {
            return Err(ClockDrift {
                remote_wall: remote.wall_millis,
                now,
                max_drift_ms: self.max_drift_ms,
            });
        }
        Ok(())
    }

    /// Timestamp for the event of receiving `remote` at host time `now`; it sorts after the remote
    /// timestamp and everything this node issued before.
    ///
    /// # Errors
    ///
    /// Returns [`ClockDrift`], leaving the clock unchanged, if `remote` fails [`Self::admit`].
    pub fn observe(
        &mut self,
        remote: &HlcTimestamp,
        now: InstantMillis,
    ) -> Result<HlcTimestamp, ClockDrift> {
        self.admit(remote, now)?;
        let wall = now.max(self.last_wall).max(remote.wall_millis);
        let mut seen = (wall == self.last_wall).then_some(self.last_counter);
        if wall == remote.wall_millis {
            seen = seen.max(Some(remote.logical_counter));
        }
        Ok(self.issue(wall, seen))
    }

    /// Issues the next timestamp at `wall`, after the highest counter already used there. If that
    /// counter is exhausted, the wall time advances by one millisecond instead of repeating.
    fn issue(&mut self, wall: InstantMillis, seen: Option<u32>) -> HlcTimestamp {
        let (wall, counter) = match seen {
            None => (wall, 0),
            Some(used) => used.checked_add(1).map_or_else(
                || {
                    (
                        InstantMillis::from_millis(wall.as_millis().saturating_add(1)),
                        0,
                    )
                },
                |next| (wall, next),
            ),
        };
        self.last_wall = wall;
        self.last_counter = counter;
        HlcTimestamp::new(wall, counter, self.node_id.clone())
    }
}

/// Versioned register resolving concurrent edits deterministically via [`HlcTimestamp`] ordering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LwwRegister<T> {
    value: T,
    timestamp: HlcTimestamp,
}

impl<T: Clone + PartialEq + Eq> LwwRegister<T> {
    /// Creates a new register with an initial value and timestamp.
    #[must_use]
    pub const fn new(value: T, timestamp: HlcTimestamp) -> Self {
        Self { value, timestamp }
    }

    /// Returns a reference to the winning value.
    #[must_use]
    pub const fn value(&self) -> &T {
        &self.value
    }

    /// Returns a reference to the winning timestamp.
    #[must_use]
    pub const fn timestamp(&self) -> &HlcTimestamp {
        &self.timestamp
    }

    /// Merges a remote state into `self`. The higher [`HlcTimestamp`] wins deterministically
    /// (commutativity, associativity, and idempotence hold across all merge orders).
    ///
    /// Check the remote timestamp with [`HlcClock::admit`] first; this method trusts it.
    pub fn merge(&mut self, remote_value: T, remote_timestamp: HlcTimestamp) -> bool {
        if remote_timestamp > self.timestamp {
            self.value = remote_value;
            self.timestamp = remote_timestamp;
            true
        } else {
            false
        }
    }
}

/// An offline-queued mutation waiting for network acknowledgement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedMutation<Op> {
    /// Monotonic local sequence number assigned when queued.
    pub sequence_id: u64,
    /// Domain mutation payload.
    pub operation: Op,
    /// Hybrid logical timestamp at enqueue time.
    pub timestamp: HlcTimestamp,
}

/// Offline-first FIFO queue storing pending mutations while disconnected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineQueue<Op> {
    next_sequence_id: u64,
    pending: Vec<QueuedMutation<Op>>,
}

impl<Op: Clone> OfflineQueue<Op> {
    /// Creates an empty offline mutation queue.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            next_sequence_id: 1,
            pending: Vec::new(),
        }
    }

    /// Appends a mutation to the offline queue and returns its sequence number.
    pub fn enqueue(&mut self, operation: Op, timestamp: HlcTimestamp) -> u64 {
        let sequence_id = self.next_sequence_id;
        self.next_sequence_id = self.next_sequence_id.saturating_add(1);
        self.pending.push(QueuedMutation {
            sequence_id,
            operation,
            timestamp,
        });
        sequence_id
    }

    /// Acknowledges and removes all queued mutations up to and including `acked_sequence_id`.
    pub fn acknowledge_through(&mut self, acked_sequence_id: u64) {
        self.pending
            .retain(|entry| entry.sequence_id > acked_sequence_id);
    }

    /// Returns the slice of pending mutations in FIFO order.
    #[must_use]
    pub fn pending(&self) -> &[QueuedMutation<Op>] {
        &self.pending
    }
}

/// Sends queued mutations to the server. The framework brings no network client: the app
/// implements this over whatever it uses.
pub trait Transport<Op> {
    /// Why a send failed (offline, timeout, rejected).
    type Error;

    /// Sends `batch` in order and returns the highest sequence id the server has durably accepted.
    ///
    /// # Errors
    ///
    /// Returns the transport's error; the queue keeps every mutation and retries on the next flush.
    fn send(&mut self, batch: &[QueuedMutation<Op>]) -> Result<u64, Self::Error>;
}

/// The payload an app puts in `Effect::Custom` to drive sync; the shell hands it to
/// [`OfflineQueue::handle`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncEffect<Op> {
    /// Queue a mutation made while offline.
    Enqueue {
        /// Domain mutation.
        operation: Op,
        /// Timestamp from [`HlcClock::tick`].
        timestamp: HlcTimestamp,
    },
    /// Try to send everything pending.
    Flush,
}

/// A stored queue snapshot that could not be read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotError {
    /// 1-based line of the snapshot that is malformed.
    pub line: usize,
}

impl<Op: Clone> OfflineQueue<Op> {
    /// Sends every pending mutation through `transport` and drops what the server accepted.
    /// Returns how many mutations were removed. On error nothing is removed.
    ///
    /// # Errors
    ///
    /// Returns the transport's error unchanged.
    pub fn flush<T: Transport<Op>>(&mut self, transport: &mut T) -> Result<usize, T::Error> {
        if self.pending.is_empty() {
            return Ok(0);
        }
        let before = self.pending.len();
        let acked = transport.send(&self.pending)?;
        self.acknowledge_through(acked);
        Ok(before - self.pending.len())
    }

    /// Applies a [`SyncEffect`]; a flush returns how many mutations were sent and accepted.
    ///
    /// # Errors
    ///
    /// Returns the transport's error when a flush fails.
    pub fn handle<T: Transport<Op>>(
        &mut self,
        effect: SyncEffect<Op>,
        transport: &mut T,
    ) -> Result<usize, T::Error> {
        match effect {
            SyncEffect::Enqueue {
                operation,
                timestamp,
            } => {
                self.enqueue(operation, timestamp);
                Ok(0)
            }
            SyncEffect::Flush => self.flush(transport),
        }
    }

    /// Serialises the queue for `Effect::PersistLocal`. `encode` turns one mutation into text.
    pub fn snapshot(&self, encode: impl Fn(&Op) -> String) -> String {
        let mut out = format!("next:{}", self.next_sequence_id);
        for m in &self.pending {
            let _ = write!(
                out,
                "\n{}\t{}\t{}\t{}\t{}",
                m.sequence_id,
                m.timestamp.wall_millis.as_millis(),
                m.timestamp.logical_counter,
                escape(&m.timestamp.node_id),
                escape(&encode(&m.operation)),
            );
        }
        out
    }

    /// Rebuilds a queue from [`Self::snapshot`] output. `decode` is the inverse of the `encode`
    /// given there and returns `None` for text it does not understand.
    ///
    /// # Errors
    ///
    /// Returns [`SnapshotError`] naming the first malformed line.
    pub fn restore(
        snapshot: &str,
        decode: impl Fn(&str) -> Option<Op>,
    ) -> Result<Self, SnapshotError> {
        let mut lines = snapshot.lines();
        let next_sequence_id = lines
            .next()
            .and_then(|l| l.strip_prefix("next:"))
            .and_then(|n| n.parse().ok())
            .ok_or(SnapshotError { line: 1 })?;
        let mut pending = Vec::new();
        for (index, line) in lines.enumerate() {
            let bad = SnapshotError { line: index + 2 };
            let mut f = line.splitn(5, '\t');
            let (Some(seq), Some(wall), Some(counter), Some(node), Some(op)) =
                (f.next(), f.next(), f.next(), f.next(), f.next())
            else {
                return Err(bad);
            };
            pending.push(QueuedMutation {
                sequence_id: seq.parse().map_err(|_| bad.clone())?,
                operation: decode(&unescape(op)).ok_or_else(|| bad.clone())?,
                timestamp: HlcTimestamp::new(
                    InstantMillis::from_millis(wall.parse().map_err(|_| bad.clone())?),
                    counter.parse().map_err(|_| bad.clone())?,
                    unescape(node),
                ),
            });
        }
        Ok(Self {
            next_sequence_id,
            pending,
        })
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl<Op: Clone> Default for OfflineQueue<Op> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lww_register_merge_is_commutative_and_idempotent() {
        let ts_a = HlcTimestamp::new(InstantMillis::from_millis(1_000), 0, String::from("node-a"));
        let ts_b = HlcTimestamp::new(InstantMillis::from_millis(1_000), 1, String::from("node-b"));

        let mut reg1 = LwwRegister::new("alpha", ts_a.clone());
        assert!(reg1.merge("beta", ts_b.clone()));
        assert!(!reg1.merge("beta", ts_b.clone()));

        let mut reg2 = LwwRegister::new("beta", ts_b);
        assert!(!reg2.merge("alpha", ts_a));

        assert_eq!(reg1.value(), reg2.value());
        assert_eq!(*reg1.value(), "beta");
    }

    #[test]
    fn register_exposes_timestamp_and_empty_queue_is_default() {
        let ts = HlcTimestamp::new(InstantMillis::from_millis(5), 0, String::from("n"));
        let reg = LwwRegister::new(1_u8, ts.clone());
        assert_eq!(reg.timestamp(), &ts);
        assert_eq!(OfflineQueue::<u8>::default().pending(), []);
    }

    fn ts(wall: u64, counter: u32) -> HlcTimestamp {
        HlcTimestamp::new(InstantMillis::from_millis(wall), counter, String::from("n"))
    }

    #[test]
    fn clock_is_monotonic_when_host_time_stalls_or_goes_backwards() {
        let mut clock = HlcClock::new(String::from("n"), 1_000);
        let a = clock.tick(InstantMillis::from_millis(100));
        let b = clock.tick(InstantMillis::from_millis(100));
        let c = clock.tick(InstantMillis::from_millis(90));
        let d = clock.tick(InstantMillis::from_millis(200));
        assert!(a < b && b < c && c < d);
        assert_eq!((d.wall_millis.as_millis(), d.logical_counter), (200, 0));
    }

    #[test]
    fn observing_a_remote_timestamp_sorts_after_it_and_after_local_history()
    -> Result<(), ClockDrift> {
        let mut clock = HlcClock::new(String::from("n"), 1_000);
        let local = clock.tick(InstantMillis::from_millis(100));
        let ahead = clock.observe(&ts(500, 3), InstantMillis::from_millis(100))?;
        assert!(ahead > ts(500, 3) && ahead > local);
        let same_wall = clock.observe(&ts(500, 9), InstantMillis::from_millis(100))?;
        assert_eq!(same_wall.logical_counter, 10);
        let behind = clock.observe(&ts(1, 0), InstantMillis::from_millis(100))?;
        assert!(behind > same_wall);
        let later = clock.observe(&ts(1, 0), InstantMillis::from_millis(900))?;
        assert_eq!(
            (later.wall_millis.as_millis(), later.logical_counter),
            (900, 0)
        );
        Ok(())
    }

    #[test]
    fn far_future_timestamps_are_refused_and_leave_the_clock_untouched() {
        let mut clock = HlcClock::new(String::from("n"), 1_000);
        let before = clock.tick(InstantMillis::from_millis(100));
        let snapshot = clock.clone();
        let hostile = ts(u64::MAX, 0);

        let expected = ClockDrift {
            remote_wall: hostile.wall_millis,
            now: InstantMillis::from_millis(100),
            max_drift_ms: 1_000,
        };
        assert_eq!(
            clock.admit(&hostile, InstantMillis::from_millis(100)),
            Err(expected.clone())
        );
        assert_eq!(
            clock.observe(&hostile, InstantMillis::from_millis(100)),
            Err(expected)
        );
        assert_eq!(clock, snapshot);
        assert_eq!(
            clock.admit(&ts(1_100, 0), InstantMillis::from_millis(100)),
            Ok(())
        );
        assert!(
            clock
                .admit(&ts(1_101, 0), InstantMillis::from_millis(100))
                .is_err()
        );
        assert!(clock.tick(InstantMillis::from_millis(101)) > before);
    }

    #[test]
    fn an_exhausted_counter_advances_the_wall_time_instead_of_repeating() {
        let mut clock = HlcClock::new(String::from("n"), 1_000);
        clock.last_wall = InstantMillis::from_millis(50);
        clock.last_counter = u32::MAX;
        let next = clock.tick(InstantMillis::from_millis(10));
        assert_eq!(
            (next.wall_millis.as_millis(), next.logical_counter),
            (51, 0)
        );
        assert!(next > ts(50, u32::MAX));
    }

    struct Server {
        accept_up_to: u64,
        online: bool,
        sent: Vec<u64>,
    }

    impl Transport<&'static str> for Server {
        type Error = &'static str;

        fn send(&mut self, batch: &[QueuedMutation<&'static str>]) -> Result<u64, &'static str> {
            if !self.online {
                return Err("offline");
            }
            self.sent.extend(batch.iter().map(|m| m.sequence_id));
            Ok(self.accept_up_to)
        }
    }

    #[test]
    fn flush_removes_only_what_the_server_accepted_and_keeps_all_on_error() {
        let mut queue = OfflineQueue::new();
        let mut server = Server {
            accept_up_to: 0,
            online: false,
            sent: vec![],
        };
        assert_eq!(queue.flush(&mut server), Ok(0));

        queue.enqueue("a", ts(1, 0));
        queue.enqueue("b", ts(2, 0));
        queue.enqueue("c", ts(3, 0));
        assert_eq!(queue.flush(&mut server), Err("offline"));
        assert_eq!(queue.pending().len(), 3);

        server.online = true;
        server.accept_up_to = 2;
        assert_eq!(queue.flush(&mut server), Ok(2));
        assert_eq!(queue.pending().len(), 1);
        assert_eq!(server.sent, [1, 2, 3]);
    }

    #[test]
    fn sync_effects_enqueue_then_flush() {
        let mut queue = OfflineQueue::new();
        let mut server = Server {
            accept_up_to: 1,
            online: true,
            sent: vec![],
        };
        let enqueue = SyncEffect::Enqueue {
            operation: "a",
            timestamp: ts(1, 0),
        };
        assert_eq!(queue.handle(enqueue, &mut server), Ok(0));
        assert_eq!(queue.pending().len(), 1);
        assert_eq!(queue.handle(SyncEffect::Flush, &mut server), Ok(1));
        assert_eq!(queue.pending().len(), 0);
    }

    #[test]
    fn snapshot_round_trips_including_awkward_text() {
        let mut queue = OfflineQueue::new();
        queue.enqueue(String::from("plain"), ts(1, 0));
        queue.enqueue(String::from("tab\there\nnewline \\ slash"), ts(2, 7));
        queue.acknowledge_through(1);

        let text = queue.snapshot(String::clone);
        let restored = OfflineQueue::restore(&text, |s| Some(s.to_owned()));
        assert_eq!(restored, Ok(queue.clone()));
        assert_eq!(
            restored.map(|mut q| q.enqueue(String::from("x"), ts(3, 0))),
            Ok(3)
        );
    }

    #[test]
    fn restore_names_the_malformed_line() {
        let decode = |s: &str| Some(s.to_owned());
        assert_eq!(
            OfflineQueue::restore("", decode),
            Err(SnapshotError { line: 1 })
        );
        assert_eq!(
            OfflineQueue::restore("next:x", decode),
            Err(SnapshotError { line: 1 })
        );
        assert_eq!(
            OfflineQueue::restore("next:2\nbroken", decode),
            Err(SnapshotError { line: 2 })
        );
        assert_eq!(
            OfflineQueue::restore("next:2\n1\t1\t0\tn\tok\n1\tNaN\t0\tn\tx", decode),
            Err(SnapshotError { line: 3 })
        );
        let reject = |_: &str| None::<String>;
        assert_eq!(
            OfflineQueue::restore("next:2\n1\t1\t0\tn\tok", reject),
            Err(SnapshotError { line: 2 })
        );
        assert_eq!(
            OfflineQueue::<String>::restore("next:5", decode).map(|q| q.pending().len()),
            Ok(0)
        );
    }

    #[test]
    fn offline_queue_preserves_order_and_prunes_acknowledged() {
        let mut queue = OfflineQueue::new();
        let ts1 = HlcTimestamp::new(InstantMillis::from_millis(100), 0, String::from("n1"));
        let ts2 = HlcTimestamp::new(InstantMillis::from_millis(200), 0, String::from("n1"));

        let id1 = queue.enqueue("create_item", ts1);
        let id2 = queue.enqueue("rename_item", ts2);

        assert_eq!(id1, 1);
        assert_eq!(id2, 2);
        assert_eq!(queue.pending().len(), 2);

        queue.acknowledge_through(id1);
        assert_eq!(queue.pending().len(), 1);
        assert_eq!(queue.pending()[0].operation, "rename_item");
    }
}
