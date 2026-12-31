//! The quality analyser on signals with known cut-offs, rates and bit depths.
//! (Real encoders: `quality_of_files` in the app's `audio_files.rs`.)

use dasmeter_analysis::quality::Memory;
use dasmeter_analysis::{BitDepth, QualityAnalyser, QualityReading, Verdict};

/// Stereo noise.
fn noise(frames: usize, level: f32) -> Vec<f32> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    (0..frames * 2)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 40) as f32 / (1u64 << 23) as f32 - 1.0) * level
        })
        .collect()
}

/// A steep low-pass (windowed sinc), as an encoder's.
fn low_pass(stereo: &[f32], rate: u32, cutoff: f32) -> Vec<f32> {
    // As steep in Hz at every rate.
    let count = (401 * (rate as i32 / 96_000).max(1)) | 1;
    let f = cutoff / rate as f32;
    let taps: Vec<f32> = (0..count)
        .map(|i| {
            let n = (i - count / 2) as f32;
            let sinc = if n == 0.0 {
                2.0 * f
            } else {
                (std::f32::consts::TAU * f * n).sin() / (std::f32::consts::PI * n)
            };
            let x = std::f32::consts::TAU * i as f32 / (count - 1) as f32;
            sinc * (0.42 - 0.5 * x.cos() + 0.08 * (2.0 * x).cos())
        })
        .collect();
    (0..stereo.len())
        .map(|i| {
            taps.iter()
                .enumerate()
                .map(|(t, tap)| i.checked_sub(t * 2).map_or(0.0, |at| stereo[at] * tap))
                .sum()
        })
        .collect()
}

fn to_bits(audio: &mut [f32], bits: i32) {
    let steps = 2f32.powi(bits - 1);
    for sample in audio {
        *sample = (*sample * steps).round() / steps;
    }
}

fn reading(audio: &[f32], rate: u32) -> QualityReading {
    let mut analyser = QualityAnalyser::new(rate, Memory::Everything);
    analyser.process(audio);
    analyser.reading()
}

#[test]
fn full_range_audio_has_no_cut_off() {
    for rate in [44_100, 48_000, 96_000, 192_000] {
        let r = reading(&noise(rate as usize * 4, 0.3), rate);
        assert_eq!((r.verdict, r.cutoff), (Verdict::NoCutOff, None), "{rate}");
        assert_eq!(r.levels.len(), dasmeter_analysis::quality::LEVEL_POINTS);
    }
}

#[test]
fn a_cut_off_is_measured_and_read_as_lossy() {
    let audio = noise(44_100 * 4, 0.3);
    for (hz, verdict) in [
        // LAME at 64 kbps.
        (
            11_000.0,
            Verdict::Lossy {
                like_kbps: (32, 96),
            },
        ),
        (
            16_000.0,
            Verdict::Lossy {
                like_kbps: (96, 128),
            },
        ),
        (
            17_800.0,
            Verdict::Lossy {
                like_kbps: (128, 160),
            },
        ),
        (
            18_900.0,
            Verdict::Lossy {
                like_kbps: (192, 256),
            },
        ),
        (20_200.0, Verdict::MaybeLossy),
    ] {
        let mut cut = low_pass(&audio, 44_100, hz);
        to_bits(&mut cut, 16);
        let r = reading(&cut, 44_100);
        assert!(
            (r.cutoff.unwrap() - hz).abs() < 500.0,
            "{hz}: {:?}",
            r.cutoff
        );
        assert_eq!(r.verdict, verdict, "{hz}");
    }
}

#[test]
fn audio_raised_from_a_lower_rate_is_told() {
    for (from, cutoff, rate) in [
        (44_100, 21_200.0, 96_000),
        (44_100, 21_200.0, 192_000),
        (96_000, 46_500.0, 192_000),
    ] {
        let audio = low_pass(&noise(rate as usize * 4, 0.3), rate, cutoff);
        assert_eq!(
            reading(&audio, rate).verdict,
            Verdict::Upsampled {
                from,
                or_lower: false
            },
            "{from} to {rate}"
        );
    }
}

#[test]
fn without_highs_it_doesnt_guess() {
    let sine: Vec<f32> = (0..44_100 * 4)
        .flat_map(|i| {
            let x = (i as f32 * 220.0 / 44_100.0).fract() * std::f32::consts::TAU;
            [x.sin() * 0.3; 2]
        })
        .collect();
    assert_eq!(reading(&sine, 44_100).verdict, Verdict::TooFewHighs);
    // Too short, or silent.
    assert_eq!(
        reading(&noise(44_100, 0.3), 44_100).verdict,
        Verdict::Listening
    );
    let silent = reading(&vec![0.0; 44_100 * 10], 44_100);
    assert_eq!((silent.verdict, silent.bits), (Verdict::Listening, None));
    assert!(silent.levels.is_empty());
}

#[test]
fn the_bits_really_used_are_counted() {
    let audio = noise(44_100 * 2, 0.3);
    for bits in [8, 16, 20, 24] {
        let mut stored = audio.clone();
        to_bits(&mut stored, bits);
        assert_eq!(
            reading(&stored, 44_100).bits,
            Some(BitDepth::Bits(bits as u8))
        );
    }
    // Turned down on the way, 16-bit audio no longer sits on its steps.
    let mut quieter = audio;
    to_bits(&mut quieter, 16);
    quieter.iter_mut().for_each(|s| *s *= 0.7);
    assert_eq!(reading(&quieter, 44_100).bits, Some(BitDepth::Finer));
}

#[test]
fn a_live_reading_starts_over_after_a_pause() {
    let mut live = QualityAnalyser::new(44_100, Memory::Recent);
    let audio = noise(44_100 * 4, 0.3);
    live.process(&low_pass(&audio, 44_100, 16_000.0));
    assert!(matches!(live.reading().verdict, Verdict::Lossy { .. }));
    // A short gap within a song keeps it.
    live.process(&vec![0.0; 44_100]);
    live.process(&audio[..44_100]);
    assert_ne!(live.reading().verdict, Verdict::Listening);
    live.process(&vec![0.0; 44_100 * 3]);
    live.process(&audio);
    assert_eq!(live.reading().verdict, Verdict::NoCutOff);
}

#[test]
fn odd_samples_dont_break_it() {
    let mut audio = noise(44_100 * 4, 0.3);
    audio[5_000] = f32::NAN;
    audio[90_001] = f32::INFINITY;
    let r = reading(&audio, 44_100);
    assert_eq!(r.verdict, Verdict::NoCutOff);
    assert!(r.levels.iter().all(|l| l.is_finite()));
}
