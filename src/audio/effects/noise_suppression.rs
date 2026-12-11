use std::collections::VecDeque;
use nnnoiseless::DenoiseState;
use super::AudioEffect;

const FRAME_SIZE: usize = DenoiseState::FRAME_SIZE;
const SCALE: f32 = 32_768.0;

/// Frames (10 ms each) the gate stays open after the last voiced frame.
///
/// RNNoise's voice probability dips under 0.5 inside ordinary speech: word
/// onsets and tails, soft consonants, breaths. The gate used to close on the
/// first such frame, so `BagPipe Clean` and `BagPipe Podcast` (both
/// `threshold = 0.5`) chopped the voice into pieces while `Clean Voice` (gate
/// off) sounded fine. 200 ms bridges the gaps between words.
///
/// Back-ported from BS-VChanger-and-ChatBot (2026-11-12, `DIVERGENCES.md` #55),
/// where Sean reported every profile but Clean Voice as "choppy".
const HOLD_FRAMES: u32 = 20;

/// Gain change per frame when the gate opens. Opening fully within one frame
/// keeps the onset of a word; the per-sample ramp still removes the click.
const OPEN_STEP: f32 = 1.0;

/// Gain change per frame when the gate closes: fully shut in 40 ms.
const CLOSE_STEP: f32 = 0.25;

/// The voice gate: a hold after the last voiced frame and a ramp instead of a
/// 0/1 switch. Pure, so its behaviour is tested without driving RNNoise.
#[derive(Debug, Clone, Copy)]
struct Gate {
    threshold: f32,
    gain:      f32,
    hold_left: u32,
}

impl Gate {
    fn new(threshold: f32) -> Self {
        Self { threshold, gain: 1.0, hold_left: 0 }
    }

    /// The gain at the start and at the end of the next frame, given its voice
    /// probability. Interpolate between them across the frame.
    fn next(&mut self, vad: f32) -> (f32, f32) {
        let open = if vad >= self.threshold {
            self.hold_left = HOLD_FRAMES;
            true
        } else if self.hold_left > 0 {
            self.hold_left -= 1;
            true
        } else {
            false
        };
        let from = self.gain;
        self.gain = if open {
            (from + OPEN_STEP).min(1.0)
        } else {
            (from - CLOSE_STEP).max(0.0)
        };
        (from, self.gain)
    }
}

/// Gain for sample `i` of a frame that ramps from `from` to `to`; the last
/// sample lands exactly on `to`, and a flat frame is exactly `from`.
fn ramp(from: f32, to: f32, i: usize) -> f32 {
    if from == to {
        from
    } else {
        from + (to - from) * (i + 1) as f32 / FRAME_SIZE as f32
    }
}

pub struct NoiseSuppressionEffect {
    /// 0.0 = bypass (dry), 1.0 = full denoising.
    pub strength: f32,
    /// VAD probability below which the frame is gated to silence (0.0 = gate off).
    pub threshold: f32,
    /// Hold-and-ramp gate on the voice probability. Replaced a hard 0/1
    /// multiply that cut word onsets and tails out with a click.
    gate:    Gate,
    state:   Box<DenoiseState<'static>>,
    in_buf:  Vec<f32>,
    out_buf: VecDeque<f32>,
    /// Reusable scratch for the dry copy. `samples.to_vec()` allocated this on
    /// **every** callback — a `malloc` in the highest-priority thread in the
    /// process, ~100 times a second. `malloc` can block on the allocator's lock,
    /// which defeats the `try_lock` discipline the engine is otherwise careful
    /// about.
    dry:     Vec<f32>,
    /// Reusable frame scratch, replacing a `drain(..).collect::<Vec<f32>>()` that
    /// allocated once **per frame** — so several times per callback, not once.
    frame:   [f32; FRAME_SIZE],
}

impl NoiseSuppressionEffect {
    pub fn new(strength: f32, threshold: f32) -> Self {
        let threshold = threshold.clamp(0.0, 1.0);
        Self {
            strength:  strength.clamp(0.0, 1.0),
            threshold,
            gate:      Gate::new(threshold),
            state:     DenoiseState::new(),
            in_buf:    Vec::with_capacity(FRAME_SIZE * 2),
            out_buf:   VecDeque::with_capacity(FRAME_SIZE * 2),
            dry:       Vec::with_capacity(FRAME_SIZE * 2),
            frame:     [0.0; FRAME_SIZE],
        }
    }
}

impl AudioEffect for NoiseSuppressionEffect {
    fn process(&mut self, samples: &mut [f32], sample_rate: u32) {
        if sample_rate != 48_000 {
            return;
        }
        if self.strength <= 0.001 && self.threshold <= 0.001 {
            return;
        }

        // Keep the dry input so we can fall back to it rather than inserting
        // silence when out_buf hasn't accumulated a full frame yet (e.g. on
        // the first callback after the chain is built). `clear` + `extend`
        // reuses the existing capacity; `to_vec()` allocated every callback.
        self.dry.clear();
        self.dry.extend_from_slice(samples);

        self.in_buf.extend(self.dry.iter().map(|&s| s * SCALE));

        while self.in_buf.len() >= FRAME_SIZE {
            self.frame.copy_from_slice(&self.in_buf[..FRAME_SIZE]);
            self.in_buf.drain(..FRAME_SIZE);

            let mut denoised = [0.0f32; FRAME_SIZE];
            let vad = self.state.process_frame(&mut denoised, &self.frame);

            // `threshold` is a pub field; keep the gate on the live value.
            self.gate.threshold = self.threshold;
            let (from, to) = self.gate.next(vad);

            for (i, (&orig, &den)) in self.frame.iter().zip(denoised.iter()).enumerate() {
                let mixed = (orig * (1.0 - self.strength) + den * self.strength) * ramp(from, to, i);
                self.out_buf.push_back(mixed / SCALE);
            }
        }

        for (s, &fallback) in samples.iter_mut().zip(self.dry.iter()) {
            *s = self.out_buf.pop_front().unwrap_or(fallback);
        }
    }

    fn name(&self) -> &'static str { "Noise Suppression" }

    fn reset(&mut self) {
        self.in_buf.clear();
        self.out_buf.clear();
        self.dry.clear();
        self.state = DenoiseState::new();
        self.gate  = Gate::new(self.threshold);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Per-sample gain the gate produces for a run of per-frame voice probabilities.
    fn gains(threshold: f32, vads: &[f32]) -> Vec<f32> {
        let mut g = Gate::new(threshold);
        let mut out = Vec::new();
        for &v in vads {
            let (from, to) = g.next(v);
            out.extend((0..FRAME_SIZE).map(|i| ramp(from, to, i)));
        }
        out
    }

    #[test]
    fn speech_with_dips_between_words_is_not_chopped() {
        // Voiced and unvoiced frames alternating in short runs, the shape RNNoise
        // gives ordinary speech at threshold 0.5. The old hard gate silenced every
        // unvoiced frame.
        let vads: Vec<f32> = [0.9, 0.9, 0.2, 0.3, 0.9, 0.1, 0.1, 0.1, 0.8, 0.4]
            .iter().copied().cycle().take(200).collect();
        let g = gains(0.5, &vads);
        let low = g.iter().cloned().fold(f32::INFINITY, f32::min);
        assert!(low > 0.999, "the gate dipped to {low} inside speech");
    }

    #[test]
    fn the_gate_never_switches_in_one_sample() {
        let mut vads = vec![0.9; 5];
        vads.extend(vec![0.0; 40]);
        vads.extend(vec![0.9; 5]);
        vads.extend(vec![0.0; 40]);
        let g = gains(0.5, &vads);
        let worst = g.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
        assert!(
            worst <= 1.0 / FRAME_SIZE as f32 + 1e-6,
            "gain stepped by {worst} between two samples, which clicks"
        );
    }

    #[test]
    fn the_gate_still_closes_after_the_hold() {
        let mut vads = vec![0.9; 3];
        vads.extend(vec![0.0; HOLD_FRAMES as usize + 10]);
        let g = gains(0.5, &vads);
        assert_eq!(*g.last().unwrap(), 0.0, "silence after speech must still be gated");
        let held_until = (3 + HOLD_FRAMES as usize) * FRAME_SIZE;
        assert!(g[..held_until].iter().all(|&x| x == 1.0), "closed inside the hold");
    }

    #[test]
    fn threshold_zero_is_no_gate_at_all() {
        let g = gains(0.0, &[0.0, 0.0, 0.0, 1.0, 0.0]);
        assert!(g.iter().all(|&x| x == 1.0), "a 0.0 threshold must leave Clean Voice untouched");
    }

    #[test]
    fn passes_audio_through_unchanged_at_a_non_48k_rate() {
        let mut e = NoiseSuppressionEffect::new(1.0, 0.5);
        let mut s = vec![0.5f32, -0.25, 0.75];
        let orig = s.clone();
        e.process(&mut s, 44_100);
        assert_eq!(s, orig, "the guard must be a bypass, not a mangle");
    }

    #[test]
    fn output_stays_finite_on_a_hot_input_with_the_gate_on() {
        let mut e = NoiseSuppressionEffect::new(1.0, 0.5);
        let mut s = vec![0.9f32; FRAME_SIZE * 4];
        e.process(&mut s, 48_000);
        assert!(s.iter().all(|v| v.is_finite()));
    }
}
