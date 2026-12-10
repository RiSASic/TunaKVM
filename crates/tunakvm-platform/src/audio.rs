//! Adaptive stereo jitter buffer and small-ratio linear resampler.
use std::collections::{BTreeMap, VecDeque};
pub struct Jitter {
    pending: BTreeMap<u64, Vec<f32>>,
    samples: VecDeque<f32>,
    next: Option<u64>,
    last_time: Option<(u64, u64)>,
    jitter: f64,
    phase: f64,
    pub target_frames: usize,
    pub lost: u64,
    pub late: u64,
    pub underruns: u64,
    pub ratio: f64,
    started: bool,
}
impl Default for Jitter {
    fn default() -> Self {
        Self {
            pending: BTreeMap::new(),
            samples: VecDeque::new(),
            next: None,
            last_time: None,
            jitter: 0.,
            phase: 0.,
            target_frames: 960,
            lost: 0,
            late: 0,
            underruns: 0,
            ratio: 1.,
            started: false,
        }
    }
}
impl Jitter {
    pub fn push(&mut self, seq: u64, sent_us: u64, arrival_us: u64, samples: Vec<f32>) {
        if samples.is_empty() || samples.len() % 2 != 0 || samples.len() > 5760 {
            return;
        };
        if let Some(next) = self.next {
            if seq < next {
                self.late += 1;
                return;
            };
            if seq > next + 128 {
                self.pending.clear();
                self.samples.clear();
                self.next = Some(seq);
                self.started = false;
            }
        }
        if let Some((s, a)) = self.last_time {
            let delta = (arrival_us as i128 - a as i128) - (sent_us as i128 - s as i128);
            self.jitter += (delta.abs() as f64 - self.jitter) / 16.;
            self.target_frames = (960. + self.jitter * 0.048 * 4.).clamp(960., 4800.) as usize;
        }
        self.last_time = Some((sent_us, arrival_us));
        self.next.get_or_insert(seq);
        self.pending.entry(seq).or_insert(samples);
        self.drain(false);
    }
    fn drain(&mut self, skip: bool) {
        while let Some(next) = self.next {
            if let Some(b) = self.pending.remove(&next) {
                self.samples.extend(b);
                self.next = Some(next + 1);
            } else if skip && !self.pending.is_empty() {
                self.lost += 1;
                // Bridge a missing packet with a bounded linear fade between adjacent samples.
                if let Some((_, following)) = self.pending.first_key_value() {
                    let frames = (following.len() / 2).clamp(1, 2880);
                    let prior = [
                        self.samples
                            .get(self.samples.len().saturating_sub(2))
                            .copied()
                            .unwrap_or(0.),
                        self.samples.back().copied().unwrap_or(0.),
                    ];
                    let next = [following[0], following[1]];
                    for i in 0..frames {
                        let t = (i + 1) as f32 / (frames + 1) as f32;
                        for c in 0..2 {
                            self.samples.push_back(prior[c] * (1. - t) + next[c] * t);
                        }
                    }
                }
                self.next = Some(next + 1);
                if self.lost % 128 == 0 {
                    break;
                }
            } else {
                break;
            }
        }
        while self.samples.len() > 48000 {
            self.samples.pop_front();
            self.samples.pop_front();
            self.started = false;
        }
    }
    pub fn render(&mut self, out: &mut [f32], gain: f32) {
        self.drain(self.samples.len() / 2 < self.target_frames / 2 && self.pending.len() > 3);
        if !self.started {
            // WASAPI can request a full device period at once. Keep the jitter
            // reserve after that first write, rather than consuming the entire preroll.
            if self.samples.len() / 2 < self.target_frames + out.len() / 2 {
                return;
            };
            self.started = true;
        }
        let level = self.samples.len() / 2;
        let correction = ((level as f64 - (self.target_frames + out.len() / 2) as f64)
            / self.target_frames.max(1) as f64
            * 0.001)
            .clamp(-0.005, 0.005);
        self.ratio = self.ratio * 0.99 + (1. + correction) * 0.01;
        for frame in out.chunks_exact_mut(2) {
            if self.samples.len() < 4 {
                self.underruns += 1;
                self.started = false;
                self.phase = 0.;
                break;
            };
            let t = self.phase as f32;
            for c in 0..2 {
                frame[c] += (self.samples[c] * (1. - t) + self.samples[c + 2] * t) * gain;
            }
            self.phase += self.ratio;
            while self.phase >= 1. && self.samples.len() >= 2 {
                self.samples.pop_front();
                self.samples.pop_front();
                self.phase -= 1.;
            }
        }
    }
    pub fn level(&self) -> usize {
        self.samples.len() / 2
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reorders_and_discards_late_without_unbounded_growth() {
        let mut b = Jitter::default();
        for i in 0..32 {
            b.push(i, i * 1000, i * 1000, vec![0.25; 96]);
        }
        b.push(0, 0, 50000, vec![1.; 96]);
        assert_eq!(b.late, 1);
        let mut out = vec![0.; 480];
        b.render(&mut out, 2.);
        assert!(out.iter().all(|x| (*x - 0.5).abs() < 0.001));
    }
    #[test]
    fn device_period_write_preserves_jitter_reserve() {
        let mut b = Jitter::default();
        for seq in 0..4 {
            b.push(seq, seq * 5000, seq * 5000, vec![0.1; 480]);
        }
        let mut out = vec![0.; 1920];
        b.render(&mut out, 1.);
        assert!(out.iter().all(|sample| *sample == 0.));
        for seq in 4..9 {
            b.push(seq, seq * 5000, seq * 5000, vec![0.1; 480]);
        }
        b.render(&mut out, 1.);
        assert!(out.iter().all(|sample| (*sample - 0.1).abs() < 0.0001));
        assert!(b.level() >= b.target_frames);
        assert_eq!(b.underruns, 0);
    }
    #[test]
    fn drift_ratio_is_bounded_and_output_finite() {
        let mut b = Jitter::default();
        for i in 0..10000 {
            b.push(i, i * 5000, i * 5000 + i % 7 * 100, vec![0.1; 480]);
            let mut out = vec![0.; 480];
            b.render(&mut out, 1.);
            assert!(out.iter().all(|x| x.is_finite()));
            assert!((0.995..=1.005).contains(&b.ratio));
            assert!(b.level() < 24000);
        }
    }
}
