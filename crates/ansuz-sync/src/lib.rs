//! Opt-in offline mutation queueing and deterministic conflict resolution (`ansuz-sync`).
//!
//! Plugs into [`ansuz_core::App`] as a custom effect payload (`Effect::Custom(SyncEffect<...>)`).
//! Apps that do not need multi-device sync never depend on this crate.

use ansuz_core::time::InstantMillis;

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
