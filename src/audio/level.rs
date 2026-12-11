use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// Smoothed RMS level of one point in the signal path (the raw microphone, or
/// what one output device is being sent).
///
/// **Lock-free.** The level lives in an `AtomicU32` holding the `f32`'s bits.
/// The previous version kept it in a `Mutex` and the audio thread used
/// `try_lock`, so whenever the UI happened to be reading, that period's level
/// was simply skipped and the meter stuttered. Each buffer has exactly one
/// writer (one audio callback), so a plain load + store is enough for the
/// moving average. Back-ported from BS-VChanger-and-ChatBot, `DIVERGENCES.md` #21.
#[derive(Clone)]
pub struct LevelBuffer {
    rms: Arc<AtomicU32>,
}

impl LevelBuffer {
    pub fn new() -> Self {
        Self { rms: Arc::new(AtomicU32::new(0.0f32.to_bits())) }
    }

    /// Audio thread: update smoothed RMS. Values > 1.0 indicate clipping.
    pub fn push(&self, samples: &[f32]) {
        if samples.is_empty() { return; }
        let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
        // A NaN from upstream would otherwise stick in the average for good.
        let rms = if rms.is_finite() { rms } else { 0.0 };
        let prev = f32::from_bits(self.rms.load(Ordering::Relaxed));
        // Exponential moving average — fast attack, medium release
        let next = (prev * 0.80 + rms * 0.20).min(2.0);
        self.rms.store(next.to_bits(), Ordering::Relaxed);
    }

    /// UI thread: returns smoothed RMS (0.0 = silence, 1.0 = full scale, >1.0 = clipping).
    pub fn get(&self) -> f32 {
        f32::from_bits(self.rms.load(Ordering::Relaxed))
    }

    pub fn reset(&self) {
        self.rms.store(0.0f32.to_bits(), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rises_with_signal_and_resets() {
        let l = LevelBuffer::new();
        assert_eq!(l.get(), 0.0);
        for _ in 0..50 { l.push(&[0.5; 480]); }
        assert!((l.get() - 0.5).abs() < 0.01, "settles near the RMS of a steady signal, got {}", l.get());
        l.reset();
        assert_eq!(l.get(), 0.0);
    }

    #[test]
    fn clones_share_one_level() {
        let writer = LevelBuffer::new();
        let reader = writer.clone();
        writer.push(&[1.0; 64]);
        assert!(reader.get() > 0.0, "the UI's clone must see what the audio thread wrote");
    }

    #[test]
    fn nan_does_not_stick() {
        let l = LevelBuffer::new();
        l.push(&[f32::NAN; 16]);
        assert!(l.get().is_finite());
        l.push(&[0.5; 16]);
        assert!(l.get() > 0.0);
    }
}
