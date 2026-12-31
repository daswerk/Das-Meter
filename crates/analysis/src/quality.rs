//! What the audio itself tells about its quality, whatever its file claims.
//!
//! **Lossy or not.** Lossy encoders (MP3, AAC, …) save bits by throwing the
//! highest frequencies away: the spectrum ends in a cliff, at a frequency that
//! goes with the bitrate, and nothing comes back above it. The cliff stays when
//! the audio is saved as a WAV again. Music on its own fades out gradually.
//! The spectrum is averaged in dB over the loud parts, so a stray click above
//! the cliff doesn't hide it; then the steepest drop with only silence above
//! it is looked for.
//!
//! **Sample rate.** Audio raised to a higher rate stops at half its old one:
//! a cliff at 22.05 kHz in a 96 kHz file is a 44.1 kHz recording.
//!
//! **Bit depth.** Audio that was stored with 16 bits is made of whole steps
//! of 1/32768. The finest step used says how many bits there really are. A
//! volume control, a resampler or any other processing on the way leaves
//! values between the steps, which reads as "more than 24 bits".
//!
//! This is evidence, not proof: some encoders keep nearly all the highs at
//! high bitrates, and a recording can have been low-passed on purpose.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{RealFftPlanner, RealToComplex};

/// Seconds of loud audio needed before anything is said about the spectrum.
pub const NEEDED_SECONDS: f32 = 3.0;
/// Points in [`QualityReading::levels`], evenly from 0 Hz to half the rate.
pub const LEVEL_POINTS: usize = 128;
/// How fast a live reading forgets, as a time constant.
const MEMORY_SECONDS: f32 = 10.0;
/// This much silence starts a live reading over: the next song.
const NEW_SONG_SECONDS: f32 = 1.0;
/// Frames quieter than this (RMS, dBFS) say little about the highs.
const LOUD_DB: f32 = -50.0;
/// The lowest level a bin counts with, in dB.
const FLOOR_DB: f32 = -160.0;
/// The spectrum is looked at in bands this wide, in Hz.
const BAND_HZ: f32 = 100.0;
/// Bands averaged on each side of a cliff, and left out for its slope.
const SIDE_BANDS: usize = 5;
const SLOPE_BANDS: usize = 2;
/// How far the level falls over a cliff, in dB. (A 48 dB per octave filter
/// falls about 14 dB over that distance at 5 kHz, less higher up.)
const CLIFF_DB: f32 = 18.0;
/// Above a cliff the level stays at least this far under it.
const STAYS_DOWN_DB: f32 = 12.0;
/// The lowest cliff looked for.
const LOWEST_CLIFF_HZ: f32 = 7_000.0;
/// Where the highs have to reach, and how loud, to say there's no cliff.
const HIGHS_HZ: (f32, f32) = (14_000.0, 16_000.0);
const HIGHS_DB: f32 = -118.0;
/// Up to here a cliff is a lossy encoder's; from here to [`FULL_HZ`] it could
/// also be the recording's own; above, it is.
const LOSSY_HZ: f32 = 19_600.0;
const FULL_HZ: f32 = 20_900.0;
/// The bits are counted per second, and read from this many seconds.
const BIT_BLOCKS: usize = 3;

/// The finest steps the samples are made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitDepth {
    /// Whole steps of this many bits (8 to 24).
    Bits(u8),
    /// Finer than 24 bits: 32-bit audio, or processed on the way (a volume
    /// control, a resampler, a mix).
    Finer,
}

/// What the spectrum says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Not enough loud audio yet.
    Listening,
    /// Hardly any highs, so nothing to tell from.
    TooFewHighs,
    /// The highs reach up as far as they can, or fade out on their own. (Not
    /// proof of a lossless file: see the module's docs.)
    NoCutOff,
    /// The sample rate itself is low: the highs end where it does.
    LowRate,
    /// Cut off where only high-bitrate lossy files (or some recordings) are.
    MaybeLossy,
    /// Cut off as a lossy encoder does at about these bitrates (kbps).
    Lossy { like_kbps: (u16, u16) },
    /// Raised from this lower sample rate, in Hz; `or_lower` when the
    /// resampler left too much above it to say which.
    Upsampled { from: u32, or_lower: bool },
}

/// The reading.
#[derive(Clone, Debug, PartialEq)]
pub struct QualityReading {
    pub sample_rate: u32,
    pub verdict: Verdict,
    /// Where the spectrum ends in a cliff, in Hz.
    pub cutoff: Option<f32>,
    /// `None` before a second of sound.
    pub bits: Option<BitDepth>,
    /// Seconds of loud audio behind the reading (as far as it remembers).
    pub seconds: f32,
    /// The averaged spectrum in dB, at [`LEVEL_POINTS`] points evenly from
    /// 0 Hz to half the sample rate. Empty before any loud audio.
    pub levels: Vec<f32>,
}

/// Whether a reading follows what plays now or takes in a whole file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Memory {
    /// The last ten seconds or so; starts over after a second of silence.
    Recent,
    /// All of it.
    Everything,
}

/// Stereo frames in, a [`QualityReading`] out.
pub struct QualityAnalyser {
    sample_rate: u32,
    memory: Memory,
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    /// Frames waiting for the next FFT, per channel.
    waiting: [Vec<f32>; 2],
    input: Vec<f32>,
    spectrum: Vec<Complex32>,
    power: Vec<f32>,
    /// Each bin's average level in dB, and the frames behind it.
    mean_db: Vec<f32>,
    weight: f32,
    frames: u64,
    /// Seconds of digital silence up to now.
    silent: f32,
    bits: BitCounter,
}

impl QualityAnalyser {
    pub fn new(sample_rate: u32, memory: Memory) -> QualityAnalyser {
        // Bins about 5 Hz wide at any rate.
        let size = match sample_rate {
            0..=50_000 => 8_192,
            50_001..=100_000 => 16_384,
            _ => 32_768,
        };
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
        // Blackman–Harris: its side lobes (under −92 dB) don't fill what's
        // above a cliff.
        let window = (0..size)
            .map(|i| {
                let x = std::f32::consts::TAU * i as f32 / size as f32;
                0.358_75 - 0.488_29 * x.cos() + 0.141_28 * (2.0 * x).cos()
                    - 0.011_68 * (3.0 * x).cos()
            })
            .collect();
        QualityAnalyser {
            sample_rate,
            memory,
            window,
            waiting: [Vec::with_capacity(size), Vec::with_capacity(size)],
            input: fft.make_input_vec(),
            spectrum: fft.make_output_vec(),
            power: vec![0.0; size / 2 + 1],
            mean_db: vec![0.0; size / 2 + 1],
            fft,
            weight: 0.0,
            frames: 0,
            silent: 0.0,
            bits: BitCounter::new(sample_rate),
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Forgets everything heard.
    pub fn reset(&mut self) {
        for channel in &mut self.waiting {
            channel.clear();
        }
        self.mean_db.fill(0.0);
        (self.weight, self.frames, self.silent) = (0.0, 0, 0.0);
        self.bits = BitCounter::new(self.sample_rate);
    }

    /// Takes interleaved stereo frames. Returns whether the reading may
    /// have changed.
    pub fn process(&mut self, interleaved: &[f32]) -> bool {
        let mut changed = false;
        let step = 1.0 / self.sample_rate.max(1) as f32;
        for frame in interleaved.chunks_exact(2) {
            let frame = [frame[0], frame[1]];
            if frame == [0.0, 0.0] {
                self.silent += step;
            } else {
                if self.memory == Memory::Recent && self.silent >= NEW_SONG_SECONDS {
                    self.reset();
                    changed = true;
                }
                self.silent = 0.0;
            }
            changed |= self.bits.add(frame);
            for (waiting, sample) in self.waiting.iter_mut().zip(frame) {
                waiting.push(sample);
            }
            if self.waiting[0].len() == self.window.len() {
                changed |= self.transform();
            }
        }
        changed
    }

    /// Averages the waiting frames' spectrum in, if they're loud.
    fn transform(&mut self) -> bool {
        let size = self.window.len();
        let energy: f32 = self
            .waiting
            .iter()
            .flatten()
            .map(|x| if x.is_finite() { x * x } else { 0.0 })
            .sum();
        let rms_db = 10.0 * (energy / (2 * size) as f32).max(1e-20).log10();
        if rms_db < LOUD_DB {
            for channel in &mut self.waiting {
                channel.clear();
            }
            return false;
        }
        self.power.fill(0.0);
        // Both channels' power, not their sum: what only the sides have
        // counts too.
        for channel in &mut self.waiting {
            for ((input, sample), window) in self.input.iter_mut().zip(&*channel).zip(&self.window)
            {
                *input = if sample.is_finite() {
                    sample * window
                } else {
                    0.0
                };
            }
            channel.clear();
            self.fft
                .process(&mut self.input, &mut self.spectrum)
                .expect("the buffers were made for this FFT");
            for (power, bin) in self.power.iter_mut().zip(&self.spectrum) {
                *power += bin.norm_sqr();
            }
        }
        self.frames += 1;
        let keep = match self.memory {
            Memory::Everything => 1.0,
            Memory::Recent => (-(size as f32 / self.sample_rate as f32) / MEMORY_SECONDS).exp(),
        };
        self.weight = self.weight * keep + 1.0;
        let share = 1.0 / self.weight;
        // A full-scale sine reads about 0 dB.
        let scale = (2.0 / (0.358_75 * size as f32)).powi(2);
        for (mean, power) in self.mean_db.iter_mut().zip(&self.power) {
            let db = (10.0 * (power * scale).max(1e-20).log10()).max(FLOOR_DB);
            *mean += share * (db - *mean);
        }
        true
    }

    pub fn reading(&self) -> QualityReading {
        let seconds = self.weight * self.window.len() as f32 / self.sample_rate as f32;
        let bands = self.bands(BAND_HZ);
        let heard = self.frames as f32 * self.window.len() as f32 / self.sample_rate as f32;
        let cutoff = (heard >= NEEDED_SECONDS).then(|| cliff(&bands)).flatten();
        QualityReading {
            sample_rate: self.sample_rate,
            verdict: if heard < NEEDED_SECONDS {
                Verdict::Listening
            } else {
                verdict(self.sample_rate, cutoff, &bands)
            },
            cutoff,
            bits: self.bits.depth(),
            seconds,
            levels: if self.frames == 0 {
                Vec::new()
            } else {
                let nyquist = self.sample_rate as f32 / 2.0;
                let mut levels = self.bands(nyquist / LEVEL_POINTS as f32);
                levels.resize(LEVEL_POINTS, FLOOR_DB);
                levels
            },
        }
    }

    /// The average level in each band `hz` wide, from 0 Hz to half the rate.
    fn bands(&self, hz: f32) -> Vec<f32> {
        let bin_hz = self.sample_rate as f32 / self.window.len() as f32;
        let nyquist = self.sample_rate as f32 / 2.0;
        let count = (nyquist / hz).round() as usize;
        (0..count)
            .map(|band| {
                let from = (band as f32 * hz / bin_hz).ceil() as usize;
                let to = ((band + 1) as f32 * hz / bin_hz).ceil() as usize;
                let to = to.min(self.mean_db.len()).max(from + 1);
                let bins = &self.mean_db[from.min(self.mean_db.len() - 1)..to];
                bins.iter().sum::<f32>() / bins.len() as f32
            })
            .collect()
    }
}

fn average(levels: &[f32]) -> f32 {
    levels.iter().sum::<f32>() / levels.len().max(1) as f32
}

/// The frequency where the bands fall off a cliff with nothing above it.
fn cliff(bands: &[f32]) -> Option<f32> {
    let first = (LOWEST_CLIFF_HZ / BAND_HZ) as usize;
    let last = bands.len().checked_sub(SIDE_BANDS + SLOPE_BANDS)?;
    let mut best: Option<(f32, usize)> = None;
    for at in first..=last {
        let below = average(&bands[at - SLOPE_BANDS - SIDE_BANDS..at - SLOPE_BANDS]);
        let above = average(&bands[at + SLOPE_BANDS..at + SLOPE_BANDS + SIDE_BANDS]);
        let drop = below - above;
        if drop < CLIFF_DB || best.is_some_and(|(most, _)| drop <= most) {
            continue;
        }
        let stays_down = bands[at + SLOPE_BANDS..]
            .windows(SIDE_BANDS)
            .all(|w| average(w) < below - STAYS_DOWN_DB);
        if stays_down {
            best = Some((drop, at));
        }
    }
    let (_, at) = best?;
    // The edge itself: the last band still within half the fall.
    let below = average(&bands[at - SLOPE_BANDS - SIDE_BANDS..at - SLOPE_BANDS]);
    let above = average(&bands[at + SLOPE_BANDS..at + SLOPE_BANDS + SIDE_BANDS]);
    let half = (below + above) / 2.0;
    let edge = (at - SLOPE_BANDS..at + SLOPE_BANDS)
        .rev()
        .find(|&band| bands[band] > half)
        .map_or(at, |band| band + 1);
    Some(edge as f32 * BAND_HZ)
}

fn verdict(sample_rate: u32, cutoff: Option<f32>, bands: &[f32]) -> Verdict {
    let Some(cutoff) = cutoff else {
        let band = |hz: f32| ((hz / BAND_HZ) as usize).min(bands.len());
        let highs = &bands[band(HIGHS_HZ.0)..band(HIGHS_HZ.1)];
        if sample_rate < 44_100 {
            return Verdict::LowRate;
        }
        return if highs.is_empty() || average(highs) < HIGHS_DB {
            Verdict::TooFewHighs
        } else {
            Verdict::NoCutOff
        };
    };
    let nyquist = sample_rate as f32 / 2.0;
    if sample_rate < 44_100 {
        return if cutoff > nyquist * 0.9 {
            Verdict::LowRate
        } else {
            Verdict::Lossy {
                like_kbps: (32, 96),
            }
        };
    }
    if (10_200.0..11_300.0).contains(&cutoff) {
        return Verdict::Upsampled {
            from: 22_050,
            or_lower: false,
        };
    }
    if cutoff < LOSSY_HZ {
        // Where common MP3 and AAC encoders stop by default.
        let like_kbps = match cutoff {
            c if c < 14_500.0 => (32, 96),
            c if c < 17_250.0 => (96, 128),
            c if c < 18_300.0 => (128, 160),
            _ => (192, 256),
        };
        return Verdict::Lossy { like_kbps };
    }
    if cutoff < FULL_HZ {
        return Verdict::MaybeLossy;
    }
    // At a higher rate, the cliff is the old rate's half, or a little over
    // it after a plain resampler.
    let from = |from, or_lower| Verdict::Upsampled { from, or_lower };
    match cutoff {
        c if c < 22_300.0 && nyquist > 23_000.0 => from(44_100, false),
        c if c < 24_300.0 && nyquist > 25_000.0 => from(48_000, false),
        c if c < 28_000.0 && nyquist > 40_000.0 => from(48_000, true),
        c if c < 44_600.0 && nyquist > 80_000.0 => from(88_200, false),
        c if c < 48_600.0 && nyquist > 80_000.0 => from(96_000, false),
        _ => Verdict::NoCutOff,
    }
}

/// Counts how fine the samples' steps are, a second at a time.
struct BitCounter {
    block: usize,
    in_block: usize,
    /// The finest step in this block: how many times 1 was halved (24 for
    /// finer than 24-bit audio), if there was any sound.
    finest: Option<u8>,
    /// The last blocks' finest steps.
    blocks: [Option<u8>; BIT_BLOCKS],
}

impl BitCounter {
    fn new(sample_rate: u32) -> BitCounter {
        BitCounter {
            block: sample_rate.max(1) as usize,
            in_block: 0,
            finest: None,
            blocks: [None; BIT_BLOCKS],
        }
    }

    fn add(&mut self, frame: [f32; 2]) -> bool {
        for sample in frame {
            if sample != 0.0 && sample.is_finite() {
                self.finest = self.finest.max(Some(halvings(sample)));
            }
        }
        self.in_block += 1;
        if self.in_block < self.block {
            return false;
        }
        self.in_block = 0;
        // A silent second says nothing: the ones before it stay.
        let Some(finest) = self.finest.take() else {
            return false;
        };
        let before = self.depth();
        self.blocks.rotate_left(1);
        self.blocks[BIT_BLOCKS - 1] = Some(finest);
        self.depth() != before
    }

    fn depth(&self) -> Option<BitDepth> {
        let finest = self.blocks.iter().flatten().max()?;
        Some(if *finest > 23 {
            BitDepth::Finer
        } else {
            // One more for the sign; 8 bits is the least there is.
            BitDepth::Bits((finest + 1).max(8))
        })
    }
}

/// How many times 1 is halved to get the finest step in `sample`: its lowest
/// set bit. 24 for anything finer than 24-bit audio has.
fn halvings(sample: f32) -> u8 {
    let bits = sample.to_bits();
    let exponent = ((bits >> 23) & 0xff) as i32;
    if exponent == 0 {
        return 24;
    }
    let mantissa = (bits & 0x7f_ffff) | 0x80_0000;
    let lowest = mantissa.trailing_zeros() as i32;
    // The value is mantissa × 2^(exponent − 150).
    (150 - exponent - lowest).clamp(0, 24) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lowest_bit_of_a_sample_is_found() {
        assert_eq!(halvings(1.0), 0);
        assert_eq!(halvings(-0.5), 1);
        assert_eq!(halvings(1.0 / 32_768.0), 15);
        assert_eq!(halvings(12_345.0 / 32_768.0), 15);
        assert_eq!(halvings(1.0 / 8_388_608.0), 23);
        assert_eq!(halvings(0.1), 24);
        assert_eq!(halvings(f32::MIN_POSITIVE / 2.0), 24);
    }
}
