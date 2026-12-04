//! Single-producer, single-consumer ring of `f32` samples.
//!
//! Used by the CoreAudio backend to hand audio between a driver thread and
//! the OS real-time callback without locks. Each side keeps its own monotonic
//! position counter; the shared `head` and `tail` are only published with
//! release/acquire ordering, so the callback never blocks.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// Lock-free SPSC sample ring. Samples are stored as their `f32` bit patterns
/// in atomics, so no `unsafe` is needed for shared access.
pub struct SampleRing {
    samples: Box<[AtomicU32]>,
    /// Total samples ever written; published by the producer.
    head: AtomicUsize,
    /// Total samples ever read; published by the consumer.
    tail: AtomicUsize,
}

impl SampleRing {
    /// Creates an empty ring holding up to `capacity` samples.
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            samples: (0..capacity).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    /// Capacity in samples.
    pub fn capacity(&self) -> usize {
        self.samples.len()
    }

    /// Writes as many of `src` as fit, advancing the producer position `w`.
    /// Returns the number of samples written; the rest must be retried later.
    pub fn push(&self, w: &mut usize, src: &[f32]) -> usize {
        let cap = self.capacity();
        let read = self.tail.load(Ordering::Acquire);
        let free = cap - (*w - read);
        let n = free.min(src.len());
        for (i, &s) in src[..n].iter().enumerate() {
            self.samples[(*w + i) % cap].store(s.to_bits(), Ordering::Relaxed);
        }
        *w += n;
        self.head.store(*w, Ordering::Release);
        n
    }

    /// Reads as many samples as are available into `dst`, advancing the
    /// consumer position `r`. Returns the number read.
    pub fn pop(&self, r: &mut usize, dst: &mut [f32]) -> usize {
        let cap = self.capacity();
        let written = self.head.load(Ordering::Acquire);
        let avail = written - *r;
        let n = avail.min(dst.len());
        for (i, d) in dst[..n].iter_mut().enumerate() {
            *d = f32::from_bits(self.samples[(*r + i) % cap].load(Ordering::Relaxed));
        }
        *r += n;
        self.tail.store(*r, Ordering::Release);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_samples_in_order() {
        let ring = SampleRing::new(8);
        let (mut w, mut r) = (0usize, 0usize);
        assert_eq!(ring.push(&mut w, &[1.0, 2.0, 3.0]), 3);
        let mut out = [0.0f32; 8];
        assert_eq!(ring.pop(&mut r, &mut out), 3);
        assert_eq!(&out[..3], &[1.0, 2.0, 3.0]);
    }

    #[test]
    fn push_stops_when_full_and_resumes_after_pop() {
        let ring = SampleRing::new(4);
        let (mut w, mut r) = (0usize, 0usize);
        assert_eq!(ring.push(&mut w, &[1.0; 6]), 4);
        assert_eq!(ring.push(&mut w, &[2.0; 2]), 0);
        let mut out = [0.0f32; 2];
        assert_eq!(ring.pop(&mut r, &mut out), 2);
        assert_eq!(ring.push(&mut w, &[2.0; 2]), 2);
    }

    #[test]
    fn wraps_around_capacity() {
        let ring = SampleRing::new(4);
        let (mut w, mut r) = (0usize, 0usize);
        let mut out = [0.0f32; 3];
        for chunk in 0..10u32 {
            let src = [chunk as f32, chunk as f32 + 0.5, chunk as f32 + 0.25];
            assert_eq!(ring.push(&mut w, &src), 3);
            assert_eq!(ring.pop(&mut r, &mut out), 3);
            assert_eq!(out, src);
        }
    }

    #[test]
    fn pop_on_empty_returns_zero() {
        let ring = SampleRing::new(4);
        let mut r = 0usize;
        let mut out = [0.0f32; 4];
        assert_eq!(ring.pop(&mut r, &mut out), 0);
    }
}
