use super::{MAX_SECONDS, SAMPLE_RATE};
use std::collections::VecDeque;

const SAMPLES: usize = SAMPLE_RATE as usize / 50;
const LOOK_BACK: usize = 10;
const DECODE: usize = 8;
const RELEASE: usize = 18;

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
    active: usize,
    silence: usize,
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
            if let Some(event) = self.advance(frame) {
                events.push(event);
            }
        }
        events
    }

    fn advance(&mut self, frame: [f32; SAMPLES]) -> Option<Speech> {
        let rms = (frame.iter().map(|v| v * v).sum::<f32>() / SAMPLES as f32).sqrt();
        let talking = rms >= (self.floor * 3. + 0.003).clamp(0.006, 0.045);
        if self.segment.is_empty() && !self.overflow {
            self.before.extend(frame);
            if self.before.len() > SAMPLES * LOOK_BACK {
                self.before.drain(..SAMPLES);
            }
            if !talking {
                self.floor += (rms - self.floor) * 0.035;
                self.active = 0;
                return None;
            }
            self.active += 1;
            if self.active == 3 {
                self.segment.extend(self.before.drain(..));
                return Some(Speech::Began);
            }
            return None;
        }
        let resumed = talking && self.silence >= DECODE;
        if talking {
            self.active += 1;
            self.silence = 0;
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
            return Some(Speech::Resumed);
        }
        if self.silence == DECODE && self.active >= 6 && !self.overflow {
            let end = self.segment.len().saturating_sub((DECODE - 5) * SAMPLES);
            return Some(Speech::Candidate(self.segment[..end].to_vec()));
        }
        if self.silence < RELEASE {
            return None;
        }
        self.segment = Vec::new();
        let usable = self.active >= 6 && !self.overflow;
        self.silence = 0;
        self.active = 0;
        self.overflow = false;
        if !usable {
            return Some(Speech::Rejected);
        }
        Some(Speech::Utterance)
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
}
