//! This is the entire user-defined input callback path. Each push is bounded;
//! the real-time thread never waits for the FFT, UI, allocator, or filesystem.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use cpal::{FromSample, Sample};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::{Frame, Route};

pub(super) const PACKET: usize = 256;
pub(super) const CAPACITY: usize = 512;

pub(super) struct Packet {
    pub start: usize,
    len: usize,
    frames: [Frame; PACKET],
}

impl Packet {
    pub fn frames_mut(&mut self) -> &mut [Frame] {
        &mut self.frames[..self.len]
    }

    #[cfg(test)]
    pub fn frames(&self) -> &[Frame] {
        &self.frames[..self.len]
    }
}

pub(super) struct Writer {
    tx: Producer<Packet>,
    pub route: Route,
    next: usize,
    lost: Arc<AtomicUsize>,
}

pub(super) fn queue(route: Route, lost: Arc<AtomicUsize>) -> (Writer, Consumer<Packet>) {
    let (tx, rx) = RingBuffer::new(CAPACITY);
    (
        Writer {
            tx,
            route,
            next: 0,
            lost,
        },
        rx,
    )
}

impl Writer {
    pub(super) fn write(&mut self, count: usize, mut pair: impl FnMut(usize) -> Frame) {
        for from in (0..count).step_by(PACKET) {
            let len = PACKET.min(count - from);
            let mut packet = Packet {
                start: self.next,
                len,
                frames: [[0.; 2]; PACKET],
            };
            for (index, frame) in packet.frames[..len].iter_mut().enumerate() {
                *frame = pair(from + index);
            }
            if self.tx.push(packet).is_err() {
                self.lost.fetch_add(len, Ordering::Relaxed);
            }
            self.next = self.next.wrapping_add(len);
        }
    }

    pub fn interleaved<S: Sample>(&mut self, data: &[S], channels: usize)
    where
        f32: FromSample<S>,
    {
        let l = self.route.left();
        let r = self.route.right().unwrap_or(l);
        self.write(data.len() / channels, |i| {
            [
                f32::from_sample(data[i * channels + l]),
                f32::from_sample(data[i * channels + r]),
            ]
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_buffers_and_queue_saturation_preserve_pairs_and_frame_time() {
        let lost = Arc::new(AtomicUsize::new(0));
        let (mut writer, mut rx) = queue(Route::new(2, Some(0), 3).unwrap(), lost.clone());
        for _ in 0..CAPACITY + 7 {
            writer.interleaved(&[32767i16, 0, -16384], 3);
        }
        assert_eq!(lost.load(Ordering::Relaxed), 7);
        for i in 0..CAPACITY {
            let packet = rx.pop().unwrap();
            assert_eq!(packet.start, i);
            assert_eq!(packet.frames(), &[[-0.5, 32767. / 32768.]]);
        }
        writer.interleaved(&[0f32; 3 * 277], 3);
        assert_eq!(rx.pop().unwrap().start, CAPACITY + 7);
        let tail = rx.pop().unwrap();
        assert_eq!(tail.start, CAPACITY + 7 + PACKET);
        assert_eq!(tail.frames().len(), 21);
    }
}

#[cfg(test)]
#[test]
fn callback_is_allocation_free_even_on_saturation() {
    let lost = Arc::new(AtomicUsize::new(0));
    let (mut writer, _hold) = queue(Route::new(1, Some(0), 2).unwrap(), lost.clone());
    let input = [1234i16; 2048];
    let counts = allocation_counter::measure(|| {
        for _ in 0..256 {
            writer.interleaved(std::hint::black_box(&input), 2);
        }
    });
    assert_eq!(counts.count_total, 0);
    assert!(lost.load(Ordering::Relaxed) > 0);
}
