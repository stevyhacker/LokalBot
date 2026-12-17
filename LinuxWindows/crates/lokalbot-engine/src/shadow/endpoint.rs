use super::{MAX_SECONDS, SAMPLE_RATE};
use std::collections::VecDeque;

const SAMPLES: usize = SAMPLE_RATE as usize / 50;
const LOOK_BACK: usize = 10;
const DECODE: usize = 8;
const RELEASE: usize = 18;
const NOISE_ESCAPE_FRAMES: usize = 38;
const NOISE_ESCAPE_RATIO: f32 = 0.3162;
const NOISE_STEADY_RATIO: f32 = 2.0;

pub(super) enum Speech {
    Began,
    Candidate(Vec<f32>),
    Resumed,
    Utterance,
    Rejected,
}

#[derive(Default)]
pub(super) struct Endpoint {
    pending: VecDeque<f32>,
    before: VecDeque<f32>,
    segment: Vec<f32>,
    floor: f32,
    peak: f32,
    steady: usize,
    steady_lo: f32,
    steady_hi: f32,
    active: usize,
    silence: usize,
    candidate_sent: bool,
    overflow: bool,
}

impl Endpoint {
    pub(super) fn feed(&mut self, samples: Vec<f32>) -> Vec<Speech> {
        self.pending.extend(samples);
        let mut events = Vec::new();
        while self.pending.len() >= SAMPLES {
            let mut frame = [0.0; SAMPLES];
            for (sample, value) in frame.iter_mut().zip(self.pending.drain(..SAMPLES)) {
                *sample = if value.is_finite() {
                    value.clamp(-1., 1.)
                } else {
                    0.
                };
            }
            self.advance(frame, &mut events);
        }
        events
    }

    fn reset_utterance(&mut self) {
        self.segment = Vec::new();
        self.silence = 0;
        self.active = 0;
        self.peak = 0.0;
        self.steady = 0;
        self.steady_lo = 0.0;
        self.steady_hi = 0.0;
        self.candidate_sent = false;
        self.overflow = false;
    }

    fn track_steady(&mut self, rms: f32) {
        if self.peak <= 0.0 || rms > self.peak * NOISE_ESCAPE_RATIO {
            self.steady = 0;
            return;
        }
        if self.steady > 0 {
            let lo = self.steady_lo.min(rms);
            let hi = self.steady_hi.max(rms);
            if hi <= (lo * NOISE_STEADY_RATIO).max(lo + 0.002) {
                self.steady_lo = lo;
                self.steady_hi = hi;
                self.steady += 1;
                return;
            }
        }
        self.steady_lo = rms;
        self.steady_hi = rms;
        self.steady = 1;
    }

    fn advance(&mut self, frame: [f32; SAMPLES], events: &mut Vec<Speech>) {
        let rms = (frame.iter().map(|v| v * v).sum::<f32>() / SAMPLES as f32).sqrt();
        let onset = (self.floor * 3. + 0.003).max(0.006);
        let resume = (self.floor * 2. + 0.002).max(0.004);
        let talking = rms >= onset;
        if self.segment.is_empty() && !self.overflow {
            self.before.extend(frame);
            if self.before.len() > SAMPLES * LOOK_BACK {
                self.before.drain(..SAMPLES);
            }
            if !talking {
                self.floor += (rms - self.floor) * 0.035;
                self.active = 0;
                self.peak = 0.0;
                return;
            }
            self.active += 1;
            self.peak = self.peak.max(rms);
            if self.active == 3 {
                self.segment.extend(self.before.drain(..));
                self.steady = 0;
                self.candidate_sent = false;
                events.push(Speech::Began);
            }
            return;
        }
        let resumed = self.silence >= DECODE && rms >= resume;
        let voiced = talking || resumed;
        if voiced {
            self.active += 1;
            self.silence = 0;
            self.peak = self.peak.max(rms);
            self.track_steady(rms);
        } else {
            self.silence += 1;
        }
        if !self.overflow {
            if self.segment.len() + SAMPLES > SAMPLE_RATE as usize * MAX_SECONDS as usize {
                self.overflow = true;
                self.segment.clear();
            } else {
                self.segment.extend(frame);
            }
        }
        if resumed {
            self.candidate_sent = false;
            events.push(Speech::Resumed);
            return;
        }
        if voiced && self.steady >= NOISE_ESCAPE_FRAMES {
            self.floor = self.floor.max(self.steady_hi);
            let drop_frames = self.steady.saturating_sub(5);
            let keep = self.segment.len().saturating_sub(drop_frames * SAMPLES);
            let usable = self.active >= 6 && !self.overflow && keep > 0;
            let snapshot = if usable {
                self.segment[..keep].to_vec()
            } else {
                Vec::new()
            };
            let already_sent = self.candidate_sent;
            self.reset_utterance();
            if !usable {
                events.push(Speech::Rejected);
                return;
            }
            if !already_sent {
                events.push(Speech::Candidate(snapshot));
            }
            events.push(Speech::Utterance);
            return;
        }
        if self.silence == DECODE && self.active >= 6 && !self.overflow {
            self.candidate_sent = true;
            let end = self.segment.len().saturating_sub((DECODE - 5) * SAMPLES);
            events.push(Speech::Candidate(self.segment[..end].to_vec()));
            return;
        }
        if self.silence < RELEASE {
            return;
        }
        let usable = self.active >= 6 && !self.overflow;
        self.reset_utterance();
        if !usable {
            events.push(Speech::Rejected);
        } else {
            events.push(Speech::Utterance);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(parts: &[(f32, usize)]) -> Vec<f32> {
        parts
            .iter()
            .flat_map(|(v, n)| std::iter::repeat_n(*v, SAMPLES * n))
            .collect()
    }

    #[test]
    fn two_utterances_without_a_key_or_lost_leading_audio() {
        let mut endpoint = Endpoint::default();
        let samples = input(&[
            (0., 24),
            (0.04, 10),
            (0., 8),
            (0.04, 15),
            (0., 21),
            (0.15, 12),
            (0., 18),
        ]);
        let events: Vec<_> = samples
            .chunks(517)
            .flat_map(|v| endpoint.feed(v.to_vec()))
            .collect();
        let [
            Speech::Began,
            Speech::Candidate(early),
            Speech::Resumed,
            Speech::Candidate(first),
            Speech::Utterance,
            Speech::Began,
            Speech::Candidate(last),
            Speech::Utterance,
        ] = events.as_slice()
        else {
            panic!()
        };
        assert_eq!(early.iter().filter(|s| **s == 0.04).count(), 10 * SAMPLES);
        assert_eq!(first.iter().filter(|s| **s == 0.04).count(), 25 * SAMPLES);
        assert_eq!(last.iter().filter(|s| **s == 0.15).count(), 12 * SAMPLES);
    }

    #[test]
    fn ignores_noise_and_never_executes_a_clipped_tail() {
        let mut endpoint = Endpoint::default();
        assert!(
            endpoint
                .feed(input(&[(0.002, 50), (0.2, 1), (0., 40)]))
                .is_empty()
        );
        assert!(matches!(
            endpoint.feed(input(&[(0.2, 4), (0., 20)])).as_slice(),
            [Speech::Began, Speech::Rejected]
        ));
        assert!(matches!(
            endpoint.feed(input(&[(0.03, 900), (0., 25)])).as_slice(),
            [Speech::Began, Speech::Rejected]
        ));
        assert!(matches!(
            endpoint.feed(input(&[(0.04, 20), (0., 18)])).as_slice(),
            [Speech::Began, Speech::Candidate(_), Speech::Utterance]
        ));
    }

    #[test]
    fn steady_fan_after_speech_escapes_and_raises_noise_floor() {
        let mut endpoint = Endpoint::default();
        let events = endpoint.feed(input(&[(0.2, 20), (0.025, 45)]));
        assert!(matches!(
            events.as_slice(),
            [Speech::Began, Speech::Candidate(_), Speech::Utterance]
        ));
        assert!(endpoint.feed(input(&[(0.025, 60)])).is_empty());
        let next = endpoint.feed(input(&[(0.2, 15), (0.025, 20)]));
        assert!(matches!(
            next.as_slice(),
            [Speech::Began, Speech::Candidate(_), Speech::Utterance]
        ));
    }

    #[test]
    fn soft_trailing_word_cancels_early_candidate() {
        let mut endpoint = Endpoint::default();
        let events = endpoint.feed(input(&[(0.08, 15), (0., 8), (0.005, 4), (0., 18)]));
        assert!(matches!(
            events.as_slice(),
            [
                Speech::Began,
                Speech::Candidate(_),
                Speech::Resumed,
                Speech::Candidate(_),
                Speech::Utterance
            ]
        ));
    }
}
