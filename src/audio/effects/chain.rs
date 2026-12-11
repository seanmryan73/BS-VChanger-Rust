use super::AudioEffect;

/// Samples of silence `prime` runs through each stage. Matches the engine's
/// callback scratch size, so priming covers any period a WASAPI endpoint asks for.
const PRIME_SAMPLES: usize = 16_384;

pub struct EffectChain {
    effects: Vec<(Box<dyn AudioEffect>, bool)>, // (effect, enabled)
}

impl EffectChain {
    pub fn new() -> Self {
        Self { effects: Vec::new() }
    }

    pub fn add(&mut self, effect: Box<dyn AudioEffect>, enabled: bool) {
        self.effects.push((effect, enabled));
    }

    pub fn process(&mut self, samples: &mut [f32], sample_rate: u32) {
        for (effect, enabled) in &mut self.effects {
            if *enabled {
                effect.process(samples, sample_rate);
            }
        }
    }

    pub fn reset(&mut self) {
        for (effect, _) in &mut self.effects {
            effect.reset();
        }
    }

    /// Force every stage's lazy allocation **on this thread**, then clear it.
    ///
    /// Building the chain off-lock in `apply_chain` is only half of "the callback
    /// only ever sees a finished chain". Delay-line stages size their buffers
    /// from the sample rate, which they do not learn until their first `process`
    /// call — and that call used to happen in the audio callback. A `Cathedral`
    /// swap allocated 12 buffers there (8 comb + 4 allpass); worse,
    /// `PitchResampleEffect` built a whole `SincFixedIn`, generating windowed-sinc
    /// tables, in the highest-priority thread in the process. That is the click
    /// or dropout on switching to a pitched profile.
    ///
    /// Priming runs one buffer of silence through **every** stage — including
    /// disabled ones, so toggling a stage on mid-session cannot allocate either
    /// — and then `reset`s, so no state survives the priming pass.
    ///
    /// Back-ported from BS-VChanger-and-ChatBot, `DIVERGENCES.md` #32.
    pub fn prime(&mut self, sample_rate: u32) {
        let mut scratch = vec![0.0f32; PRIME_SAMPLES];
        for (effect, _) in &mut self.effects {
            effect.process(&mut scratch, sample_rate);
            // Silence in does not guarantee silence out — a DC blocker settles,
            // a resampler holds a tail. Zero between stages so each later stage
            // is primed with the same signal the first one saw.
            scratch.iter_mut().for_each(|s| *s = 0.0);
        }
        self.reset();
    }
}

impl Default for EffectChain {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Counts allocations made on the calling thread, so a test can assert that
    /// a region of code performs none.
    ///
    /// **The counters are thread-local, and that is not an optimisation.**
    /// `cargo test` runs tests in parallel in one process, so a global counter
    /// bills every *other* test's allocations to whichever test has the flag
    /// armed. Both cells are `const`-initialised: a lazily-initialised
    /// `thread_local!` allocates on first touch, which inside
    /// `GlobalAlloc::alloc` is unbounded recursion.
    ///
    /// Test-only. The app itself stays `#![deny(unsafe_code)]`; this one
    /// `allow` is the only way to install an allocator, and it never ships.
    pub(crate) mod counting_alloc {
        use std::alloc::{GlobalAlloc, Layout, System};
        use std::cell::Cell;

        thread_local! {
            pub static COUNT: Cell<usize> = const { Cell::new(0) };
            pub static ARMED: Cell<bool>  = const { Cell::new(false) };
        }

        /// `try_with`, not `with`: during thread teardown the TLS block is gone,
        /// and `with` would panic from inside the allocator.
        fn note() {
            let armed = ARMED.try_with(|a| a.get()).unwrap_or(false);
            if armed {
                let _ = COUNT.try_with(|c| c.set(c.get() + 1));
            }
        }

        pub struct Counting;

        #[allow(unsafe_code)]
        unsafe impl GlobalAlloc for Counting {
            unsafe fn alloc(&self, l: Layout) -> *mut u8 {
                note();
                System.alloc(l)
            }
            unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
                System.dealloc(p, l)
            }
            unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
                note();
                System.realloc(p, l, n)
            }
        }
    }

    #[global_allocator]
    static ALLOC: counting_alloc::Counting = counting_alloc::Counting;

    /// Run `f`, returning how many allocations it made **on this thread**.
    pub(crate) fn allocations_during(f: impl FnOnce()) -> usize {
        use counting_alloc::{ARMED, COUNT};
        COUNT.with(|c| c.set(0));
        ARMED.with(|a| a.set(true));
        f();
        ARMED.with(|a| a.set(false));
        COUNT.with(|c| c.get())
    }

    /// The chain a `Cathedral`-style pitched profile builds: the two stages that
    /// allocated most in the callback, plus a cheap one either side.
    fn a_realistic_chain() -> EffectChain {
        use crate::profiles::{factory, EffectConfig, EffectType};
        use std::collections::HashMap;

        let stage = |t: EffectType, params: &[(&str, f64)]| {
            EffectConfig::new(
                t,
                params.iter().map(|(k, v)| (k.to_string(), *v)).collect::<HashMap<_, _>>(),
            )
        };
        factory::build_chain(&[
            stage(EffectType::Gain,       &[("gain", 1.2)]),
            stage(EffectType::Reverb,     &[("room_size", 0.9), ("wet", 0.4)]),
            stage(EffectType::PitchShift, &[("semitones", 5.0)]),
            stage(EffectType::Echo,       &[("delay_secs", 0.25)]),
            stage(EffectType::NoiseSuppression, &[("strength", 1.0), ("threshold", 0.5)]),
        ])
    }

    #[test]
    fn a_primed_chain_does_not_allocate_in_the_callback() {
        let mut chain = a_realistic_chain();
        chain.prime(48_000);

        // 480 samples is a 10 ms WASAPI period at 48 kHz. Several periods: a
        // stage that allocates every N calls would escape a single one.
        let mut buf = vec![0.1f32; 480];
        let allocations = allocations_during(|| {
            for _ in 0..16 {
                chain.process(&mut buf, 48_000);
            }
        });

        assert_eq!(allocations, 0, "the primed chain allocated in the callback path");
    }

    #[test]
    fn an_unprimed_chain_does_allocate_which_is_the_whole_point() {
        // The counter-test. Without it, the test above would still pass if
        // `prime` were deleted and the effects had simply never allocated.
        let mut chain = a_realistic_chain();
        let mut buf = vec![0.1f32; 480];
        let allocations = allocations_during(|| chain.process(&mut buf, 48_000));
        assert!(allocations > 0, "an unprimed chain allocated nothing — prime() proves nothing");
    }

    #[test]
    fn priming_leaves_no_audible_state_behind() {
        // A reverb primed and then fed silence must stay silent, not ring.
        let mut chain = a_realistic_chain();
        chain.prime(48_000);
        let mut buf = vec![0.0f32; 4_096];
        chain.process(&mut buf, 48_000);
        let peak = buf.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak < 1e-6, "priming left {peak} of state behind");
    }

    #[test]
    fn priming_covers_disabled_stages_too() {
        use crate::profiles::{factory, EffectConfig, EffectType};
        use std::collections::HashMap;

        let mut params = HashMap::new();
        params.insert("room_size".to_string(), 0.9);
        let mut stage = EffectConfig::new(EffectType::Reverb, params);
        stage.enabled = false;
        let mut chain = factory::build_chain(&[stage]);
        chain.prime(48_000);

        chain.effects[0].1 = true;
        let mut buf = vec![0.1f32; 480];
        let allocations = allocations_during(|| chain.process(&mut buf, 48_000));
        assert_eq!(allocations, 0, "a disabled stage was not primed");
    }
}
