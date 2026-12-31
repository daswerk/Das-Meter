//! The Quality Meter in the app core: its live reading, checked files, and
//! what it says about them.

use std::time::Duration;

use dasmeter_analysis::signals::{both, low_pass, white_noise};
use dasmeter_analysis::{BitDepth, QualityReading, Verdict};
use dasmeter_core::quality::{Tone, file_findings, live_findings};
use dasmeter_core::{
    AppCore, Event, FileCheck, FileCheckState, FileFormat, ListenTo, MeterKind, MeterState,
    MeterView, QualityShown, SendPlugin, SendPluginState,
};

const RATE: u32 = 48_000;

struct App {
    core: AppCore,
    now: Duration,
}

impl App {
    fn new() -> App {
        let mut app = App {
            core: AppCore::new(),
            now: Duration::ZERO,
        };
        app.send(Event::PresetFiles {
            files: &[],
            settings: None,
        });
        app.send(Event::AssignMeter {
            meter: 0,
            kind: MeterKind::Quality,
        });
        app
    }

    fn listening() -> App {
        let mut app = App::new();
        app.send(Event::StartListening);
        app.send(Event::CaptureStarted { sample_rate: RATE });
        app
    }

    fn send(&mut self, event: Event) {
        self.core.handle(event, self.now);
    }

    fn state(&mut self) -> MeterState {
        self.now += Duration::from_millis(40);
        self.core.decide(self.now);
        let scene = self.core.scene().unwrap();
        let mut meters = scene.windows.iter().flat_map(|w| &w.meters);
        meters.find(|m| m.meter == 0).unwrap().state.clone()
    }

    fn shown(&mut self) -> QualityShown {
        match self.state() {
            MeterState::Live(MeterView::Quality { shown, .. }) => shown,
            state => panic!("not a live Quality Meter: {state:?}"),
        }
    }

    fn click(&mut self) {
        let scene = self.core.scene().unwrap();
        let (window, frame) = scene
            .windows
            .iter()
            .find_map(|w| {
                let m = w.meters.iter().find(|m| m.meter == 0)?;
                Some((w.key, m.frame))
            })
            .unwrap();
        let at = [frame.x + frame.width / 2.0, frame.y + frame.height / 2.0];
        self.send(Event::Click { window, at });
    }

    fn play_noise(&mut self, seconds: usize) {
        let mut state = 1u32;
        let audio: Vec<f32> = (0..RATE as usize * seconds * 2)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                // 16-bit samples.
                f32::from((state >> 16) as u16 as i16) / 32_768.0 * 0.5
            })
            .collect();
        for block in audio.chunks(2_048) {
            self.now += Duration::from_secs_f64(1_024.0 / f64::from(RATE));
            self.send(Event::Audio(block));
        }
    }
}

fn reading(verdict: Verdict, cutoff: Option<f32>, bits: u8) -> QualityReading {
    QualityReading {
        sample_rate: 44_100,
        verdict,
        cutoff,
        bits: Some(BitDepth::Bits(bits)),
        seconds: 60.0,
        levels: Vec::new(),
    }
}

fn wav(bits: u8) -> FileFormat {
    FileFormat {
        extension: "WAV".into(),
        container: "WAV".into(),
        codec: "PCM".into(),
        lossless: true,
        bits: Some(bits),
        float: false,
        kbps: Some(1_411),
    }
}

fn mp3(extension: &str, kbps: u32) -> FileFormat {
    FileFormat {
        extension: extension.into(),
        container: "MP3".into(),
        codec: "MP3".into(),
        kbps: Some(kbps),
        ..FileFormat::default()
    }
}

const LIKE_128: Verdict = Verdict::Lossy {
    like_kbps: (96, 128),
};

#[test]
fn it_reads_what_plays_and_a_click_starts_over() {
    let mut app = App::listening();
    app.play_noise(5);
    let QualityShown::Live(reading) = app.shown() else {
        panic!("not live");
    };
    assert_eq!(reading.verdict, Verdict::NoCutOff);
    // At half level the 16-bit steps are one finer.
    assert_eq!(reading.bits, Some(BitDepth::Bits(17)));
    app.click();
    let QualityShown::Live(reading) = app.shown() else {
        panic!("not live");
    };
    assert_eq!(reading.verdict, Verdict::Listening);
}

/// Whether it's the computer's output or a track in a DAW, the likely format
/// is named: 16-bit audio cut off at 16 kHz, then the same with its highs.
#[test]
fn it_names_the_format_of_what_it_listens_to() {
    const DAW_RATE: u32 = 44_100;
    let to_16_bit = |audio: &mut Vec<f32>| {
        for sample in audio {
            *sample = (*sample * 32_768.0).round() / 32_768.0;
        }
    };
    for plugin in [false, true] {
        let rate = if plugin { DAW_RATE } else { RATE };
        let mut wav = both(&white_noise(rate as usize * 5, -12.0, 7));
        let mut mp3 = low_pass(&wav, rate, 16_000.0);
        to_16_bit(&mut wav);
        to_16_bit(&mut mp3);
        for (audio, headline) in [
            (mp3, "Like MP3 or AAC, 96–128 kbps"),
            (wav, "Like WAV or FLAC"),
        ] {
            let mut app = App::listening();
            if plugin {
                app.send(Event::SetListenTo(ListenTo::SendPlugins));
                app.send(Event::SendPlugins(&[SendPlugin {
                    id: 1,
                    name: "Master".into(),
                    colour: 0,
                    mono: false,
                    sample_rate: rate,
                    state: SendPluginState::Live,
                    outdated: false,
                    host_pid: 1,
                }]));
            }
            for block in audio.chunks(1_024) {
                app.now += Duration::from_secs_f64(512.0 / f64::from(rate));
                app.send(if plugin {
                    Event::SendPluginAudio {
                        id: 1,
                        frames: block,
                        timing: None,
                    }
                } else {
                    Event::Audio(block)
                });
            }
            let QualityShown::Live(reading) = app.shown() else {
                panic!("not live");
            };
            let f = live_findings(&reading);
            assert_eq!(f.headline, headline, "plugin: {plugin}");
            let khz = if plugin { "44.1 kHz" } else { "48 kHz" };
            assert_eq!(f.facts, format!("{khz} · 16-bit"));
        }
    }
}

#[test]
fn a_file_is_checked_without_listening_and_a_click_closes_it() {
    let mut app = App::new();
    assert_eq!(app.state(), MeterState::NotListening);
    let mut check = FileCheck {
        name: "song.wav".into(),
        path: "a/song.wav".into(),
        state: FileCheckState::Reading,
    };
    app.send(Event::CheckFile {
        meter: 0,
        check: Some(&check),
    });
    assert!(matches!(app.shown(), QualityShown::File(_)));
    check.state = FileCheckState::Done {
        format: wav(16),
        reading: reading(LIKE_128, Some(16_000.0), 16),
    };
    app.send(Event::CheckFile {
        meter: 0,
        check: Some(&check),
    });
    assert_eq!(app.shown(), QualityShown::File(Box::new(check.clone())));
    app.click();
    assert_eq!(app.state(), MeterState::NotListening);
    // A result that comes in after it was closed doesn't open it again.
    app.send(Event::CheckFile {
        meter: 0,
        check: Some(&check),
    });
    assert_eq!(app.state(), MeterState::NotListening);
}

#[test]
fn of_two_files_with_one_name_the_last_ones_result_is_shown() {
    let mut app = App::new();
    let check = |path: &str, state| FileCheck {
        name: "song.wav".into(),
        path: path.into(),
        state,
    };
    let done = |verdict| FileCheckState::Done {
        format: wav(16),
        reading: reading(verdict, None, 16),
    };
    let (first, second) = (
        check("a/song.wav", done(Verdict::NoCutOff)),
        check("b/song.wav", done(LIKE_128)),
    );
    for check in [
        check("a/song.wav", FileCheckState::Reading),
        check("b/song.wav", FileCheckState::Reading),
        first,
        second.clone(),
    ] {
        app.send(Event::CheckFile {
            meter: 0,
            check: Some(&check),
        });
    }
    assert_eq!(app.shown(), QualityShown::File(Box::new(second)));
}

#[test]
fn a_wav_that_was_an_mp3_is_called_out() {
    let f = file_findings(&wav(16), &reading(LIKE_128, Some(16_000.0), 16));
    assert_eq!((f.tone, f.headline.as_str()), (Tone::Bad, "Not a real WAV"));
    assert!(f.detail.contains("16 kHz") && f.detail.contains("96–128 kbps"));
    assert_eq!(f.facts, "WAV · 44.1 kHz · 16-bit · 1411 kbps");
    // Where 320 kbps MP3s end, some real masters do too: only a maybe.
    let f = file_findings(&wav(16), &reading(Verdict::MaybeLossy, Some(20_200.0), 16));
    assert_eq!(f.tone, Tone::Doubtful);
}

#[test]
fn an_mp3_renamed_to_wav_is_called_out() {
    let r = reading(Verdict::MaybeLossy, Some(20_200.0), 24);
    let f = file_findings(&mp3("WAV", 320), &r);
    assert_eq!((f.tone, f.headline.as_str()), (Tone::Bad, "Not a real WAV"));
    assert_eq!(f.detail, "There's MP3 audio inside");
}

#[test]
fn an_honest_mp3_is_just_named_and_a_blown_up_one_called_out() {
    let f = file_findings(&mp3("MP3", 128), &reading(LIKE_128, Some(16_700.0), 24));
    assert_eq!(
        (f.tone, f.headline.as_str()),
        (Tone::Neutral, "MP3, 128 kbps")
    );
    let f = file_findings(&mp3("MP3", 320), &reading(LIKE_128, Some(16_700.0), 24));
    assert_eq!(f.tone, Tone::Bad);
    assert_eq!(f.headline, "MP3 made from a worse one");
}

#[test]
fn a_real_wav_and_padded_or_raised_ones_are_told_apart() {
    let real = reading(Verdict::NoCutOff, None, 24);
    let f = file_findings(&wav(24), &real);
    assert_eq!(
        (f.tone, f.headline.as_str()),
        (Tone::Good, "No sign of a fake")
    );
    let padded = reading(Verdict::NoCutOff, None, 16);
    assert_eq!(file_findings(&wav(24), &padded).headline, "Really 16-bit");
    let raised = QualityReading {
        sample_rate: 96_000,
        ..reading(
            Verdict::Upsampled {
                from: 44_100,
                or_lower: false,
            },
            Some(22_000.0),
            24,
        )
    };
    let f = file_findings(&wav(24), &raised);
    assert_eq!(f.headline, "Really 44.1 kHz");
    assert!(!f.facts.contains("really"));
    // Raised and padded: both are told.
    let both = QualityReading {
        bits: Some(BitDepth::Bits(16)),
        ..raised
    };
    let f = file_findings(&wav(24), &both);
    assert_eq!(f.headline, "Really 44.1 kHz");
    assert_eq!(f.facts, "WAV · 96 kHz · 24-bit (really 16) · 1411 kbps");
}

#[test]
fn live_it_names_the_likely_format() {
    let f = live_findings(&reading(Verdict::NoCutOff, None, 16));
    assert_eq!(f.headline, "Like WAV or FLAC");
    assert_eq!(f.facts, "44.1 kHz · 16-bit");
    let f = live_findings(&reading(LIKE_128, Some(16_000.0), 16));
    assert_eq!(
        (f.tone, f.headline.as_str()),
        (Tone::Bad, "Like MP3 or AAC, 96–128 kbps")
    );
    // A 44.1 kHz song on a 48 kHz output isn't worse for it.
    let raised = Verdict::Upsampled {
        from: 44_100,
        or_lower: false,
    };
    let f = live_findings(&QualityReading {
        sample_rate: 48_000,
        ..reading(raised, Some(22_000.0), 24)
    });
    assert_eq!(
        (f.tone, f.headline.as_str()),
        (Tone::Good, "Like WAV or FLAC, 44.1 kHz")
    );
}
