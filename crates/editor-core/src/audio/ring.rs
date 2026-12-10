//! Index arithmetic of the single-producer, single-consumer frame ring between the mix worker and the
//! device callback (`editor-engine/src/audio_ring.rs`). The cursors count every frame ever written and
//! read (free-running `u64`, wrapping), the capacity is a power of two, and a cursor's slot is its low
//! bits. These functions are all the arithmetic the ring does; the `kani_proofs` below prove them for
//! every cursor pair and every push length the ring can see.

use std::ops::Range;

/// A capacity the ring accepts: a power of two, so a slot is a mask and never a division.
pub const fn valid_capacity(capacity: usize) -> bool {
    capacity.is_power_of_two()
}

/// Frames written and not yet read.
pub const fn occupied(write: u64, read: u64) -> u64 {
    write.wrapping_sub(read)
}

/// Frames the producer may still write before it would overwrite an unread one.
pub const fn vacant(write: u64, read: u64, capacity: usize) -> u64 {
    (capacity as u64).saturating_sub(occupied(write, read))
}

/// The slot a cursor names.
pub const fn slot(cursor: u64, capacity: usize) -> usize {
    (cursor & (capacity as u64 - 1)) as usize
}

/// The slots that hold `len` frames starting at `cursor`: the run up to the end of the buffer, then
/// the wrapped remainder from slot 0 (empty when the run fits).
pub const fn spans(cursor: u64, len: usize, capacity: usize) -> (Range<usize>, Range<usize>) {
    let start = slot(cursor, capacity);
    let room = capacity - start;
    let first = if len < room { len } else { room };
    (start..start + first, 0..len - first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_wraps_its_spans_and_its_cursors() {
        assert!(valid_capacity(4096) && !valid_capacity(4095));
        assert_eq!(spans(4094, 5, 4096), (4094..4096, 0..3));
        assert_eq!(spans(10, 5, 4096), (10..15, 0..0));
        let read = u64::MAX - 1;
        let write = read.wrapping_add(3);
        assert_eq!(occupied(write, read), 3);
        assert_eq!(vacant(write, read, 4), 1);
        assert_eq!(slot(write, 4), 1);
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// Every push the producer can make and every pop the consumer can make stays inside the buffer, keeps
    /// the ring from holding more than its capacity, and covers exactly the frames asked for, for all
    /// free-running cursor values (including the u64 wrap) and every power-of-two capacity up to 2^16.
    #[kani::proof]
    fn ring_push_and_pop_stay_in_bounds() {
        let shift: u32 = kani::any();
        kani::assume(shift <= 16);
        let capacity = 1usize << shift;
        let read: u64 = kani::any();
        let used: u64 = kani::any();
        kani::assume(used <= capacity as u64);
        let write = read.wrapping_add(used);
        assert!(valid_capacity(capacity));
        assert!(occupied(write, read) == used);
        let room = vacant(write, read, capacity);
        assert!(room + used == capacity as u64);

        let len: usize = kani::any();
        kani::assume(len as u64 <= room);
        let (first, second) = spans(write, len, capacity);
        assert!(first.start == slot(write, capacity));
        assert!(first.start <= first.end && first.end <= capacity);
        assert!(second.start == 0 && second.end <= first.start || second.is_empty());
        assert!(first.len() + second.len() == len);
        assert!(second.is_empty() || first.end == capacity);
        let pushed = write.wrapping_add(len as u64);
        assert!(occupied(pushed, read) <= capacity as u64);

        if used > 0 {
            assert!(slot(read, capacity) < capacity);
            assert!(occupied(write, read.wrapping_add(1)) == used - 1);
        }
    }
}
