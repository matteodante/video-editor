//! The single-producer, single-consumer frame ring between the mix worker (the producer) and the device
//! callback (the consumer). Each slot is three atomics, so the ring needs no `unsafe`, never locks and
//! never allocates after `frame_ring`. The cursors are free-running `u64` frame counts; every slot index
//! and length comes from `editor_core::audio::ring`, whose arithmetic the Kani harness
//! `ring_push_and_pop_stay_in_bounds` proves.
//!
//! Ordering: the producer stores a slot's fields (relaxed) and then publishes its write cursor (release);
//! the consumer reads the write cursor (acquire) before the slot. The consumer publishes its read cursor
//! (release) after it has read a slot, and the producer reads it (acquire) before it reuses that slot.

use editor_core::audio::ring;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// One stereo frame on its way to the device, tagged with the flush epoch it was mixed for and the
/// timeline sample the clock reaches once it has played.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RingFrame {
    pub epoch: u64,
    pub next_sample: u64,
    pub l: f32,
    pub r: f32,
}

#[derive(Default)]
struct Slot {
    epoch: AtomicU64,
    next_sample: AtomicU64,
    lr: AtomicU64,
}

impl Slot {
    fn store(&self, frame: &RingFrame) {
        self.epoch.store(frame.epoch, Ordering::Relaxed);
        self.next_sample.store(frame.next_sample, Ordering::Relaxed);
        let lr = u64::from(frame.l.to_bits()) | (u64::from(frame.r.to_bits()) << 32);
        self.lr.store(lr, Ordering::Relaxed);
    }

    fn load(&self) -> RingFrame {
        let lr = self.lr.load(Ordering::Relaxed);
        RingFrame {
            epoch: self.epoch.load(Ordering::Relaxed),
            next_sample: self.next_sample.load(Ordering::Relaxed),
            l: f32::from_bits(lr as u32),
            r: f32::from_bits((lr >> 32) as u32),
        }
    }
}

struct Shared {
    slots: Box<[Slot]>,
    write: AtomicU64,
    read: AtomicU64,
}

pub struct RingProducer {
    shared: Arc<Shared>,
    write: u64,
}

pub struct RingConsumer {
    shared: Arc<Shared>,
    read: u64,
}

/// A ring holding at least `capacity` frames (rounded up to a power of two).
pub fn frame_ring(capacity: usize) -> (RingProducer, RingConsumer) {
    let capacity = capacity.max(1).next_power_of_two();
    debug_assert!(ring::valid_capacity(capacity));
    let slots: Box<[Slot]> = (0..capacity).map(|_| Slot::default()).collect();
    let shared = Arc::new(Shared {
        slots,
        write: AtomicU64::new(0),
        read: AtomicU64::new(0),
    });
    (
        RingProducer {
            shared: Arc::clone(&shared),
            write: 0,
        },
        RingConsumer { shared, read: 0 },
    )
}

impl RingProducer {
    fn capacity(&self) -> usize {
        self.shared.slots.len()
    }

    pub fn occupied_len(&self) -> usize {
        ring::occupied(self.write, self.shared.read.load(Ordering::Acquire)) as usize
    }

    pub fn vacant_len(&self) -> usize {
        let read = self.shared.read.load(Ordering::Acquire);
        ring::vacant(self.write, read, self.capacity()) as usize
    }

    /// Writes as many of `frames` as fit and returns how many.
    pub fn push_slice(&mut self, frames: &[RingFrame]) -> usize {
        let capacity = self.capacity();
        let read = self.shared.read.load(Ordering::Acquire);
        let len = frames
            .len()
            .min(ring::vacant(self.write, read, capacity) as usize);
        let (first, second) = ring::spans(self.write, len, capacity);
        let slots = &self.shared.slots;
        for (slot, frame) in slots[first].iter().chain(&slots[second]).zip(frames) {
            slot.store(frame);
        }
        self.write = self.write.wrapping_add(len as u64);
        self.shared.write.store(self.write, Ordering::Release);
        len
    }
}

impl RingConsumer {
    /// The oldest unread frame, left in the ring.
    pub fn try_peek(&self) -> Option<RingFrame> {
        let write = self.shared.write.load(Ordering::Acquire);
        if ring::occupied(write, self.read) == 0 {
            return None;
        }
        Some(self.shared.slots[ring::slot(self.read, self.shared.slots.len())].load())
    }

    /// The oldest unread frame, taken out of the ring.
    pub fn try_pop(&mut self) -> Option<RingFrame> {
        let frame = self.try_peek()?;
        self.read = self.read.wrapping_add(1);
        self.shared.read.store(self.read, Ordering::Release);
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(n: u64) -> RingFrame {
        RingFrame {
            epoch: n / 1000,
            next_sample: n,
            l: n as f32,
            r: -(n as f32),
        }
    }

    #[test]
    fn a_full_ring_refuses_more_and_wraps_once_drained() {
        let (mut prod, mut cons) = frame_ring(4);
        let batch: Vec<RingFrame> = (0..6).map(frame).collect();
        assert_eq!(prod.push_slice(&batch), 4);
        assert_eq!(prod.vacant_len(), 0);
        assert_eq!(cons.try_pop(), Some(frame(0)));
        assert_eq!(cons.try_pop(), Some(frame(1)));
        assert_eq!(prod.push_slice(&batch[4..]), 2);
        let drained: Vec<u64> = std::iter::from_fn(|| cons.try_pop())
            .map(|f| f.next_sample)
            .collect();
        assert_eq!(drained, [2, 3, 4, 5]);
        assert_eq!(cons.try_peek(), None);
        assert_eq!(prod.occupied_len(), 0);
    }

    #[test]
    fn two_threads_pass_every_frame_once_and_in_order() {
        const TOTAL: u64 = 2_000_000;
        let (mut prod, mut cons) = frame_ring(4096);
        let writer = std::thread::spawn(move || {
            let mut next = 0u64;
            let mut batch = Vec::with_capacity(512);
            while next < TOTAL {
                batch.clear();
                let take = (TOTAL - next).min(1 + next % 511);
                batch.extend((next..next + take).map(frame));
                let mut offset = 0;
                while offset < batch.len() {
                    offset += prod.push_slice(&batch[offset..]);
                    std::hint::spin_loop();
                }
                next += take;
            }
        });
        let mut expected = 0u64;
        while expected < TOTAL {
            if let Some(f) = cons.try_pop() {
                assert_eq!(f, frame(expected), "frame {expected} arrived out of order");
                expected += 1;
            } else {
                std::hint::spin_loop();
            }
        }
        assert!(writer.join().is_ok());
        assert_eq!(cons.try_pop(), None);
    }
}
