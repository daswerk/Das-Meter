//! Audio files: for the Quality Meter's file check, and for the Tonal
//! Balance Meter, decoded with Symphonia and
//! analysed into a summary far faster than real time, on a thread of their
//! own, for a Target's songs (Add files… ▸ Reference songs, or files dropped
//! on the Meter) or a mix to compare (Add files… ▸ A bounce of your mix).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use dasmeter_analysis::QualityAnalyser;
use dasmeter_analysis::quality::Memory;
use dasmeter_analysis::tonal_balance::{FrameAnalyser, Parts, Summary, summarise};
use dasmeter_core::{FileCheck, FileCheckState, FileFormat};
use symphonia::core::codecs::audio::{AudioCodecId, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

/// The file extensions offered and looked for in dropped folders.
pub const EXTENSIONS: &[&str] = &[
    "wav", "wave", "aif", "aiff", "aifc", "flac", "mp3", "ogg", "oga", "m4a", "mp4", "aac", "caf",
];

/// The longest a file may be: a Target's song or a mix, not a DJ set.
const MAX_SECONDS: f64 = 2.0 * 3600.0;

fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The audio files among `paths`, folders searched through, in name order.
pub fn audio_files_in(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack: Vec<PathBuf> = paths.to_vec();
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                stack.extend(entries.filter_map(Result::ok).map(|e| e.path()));
            }
        } else if is_audio(&path) {
            found.push(path);
        }
    }
    found.sort();
    found.dedup();
    found
}

/// A file's name without its folder or extension: a song's name.
pub fn song_name(path: &Path) -> String {
    path.file_stem()
        .map_or_else(|| "Song".to_owned(), |s| s.to_string_lossy().into_owned())
}

/// Decodes `path`, handing `each` its audio as interleaved stereo (mono
/// doubled, beyond two channels the first two) with its sample rate.
pub fn decode(path: &Path, mut each: impl FnMut(&[f32], u32)) -> Result<(), String> {
    decode_while(path, |audio, rate| {
        each(audio, rate);
        true
    })
}

/// As [`decode`], stopping early when `each` returns false.
pub fn decode_while(path: &Path, each: impl FnMut(&[f32], u32) -> bool) -> Result<(), String> {
    read(path, each).map(|_| ())
}

/// The names of a file's container and of the codec in it, and whether the
/// codec keeps every sample.
fn names(container: &str, codec: AudioCodecId, codec_name: &str) -> (String, String, bool) {
    use symphonia::core::codecs::audio::well_known::{CODEC_ID_ALAC, CODEC_ID_FLAC};
    let container = match container {
        "wave" => "WAV".to_owned(),
        "isomp4" => "M4A".to_owned(),
        other => other.to_ascii_uppercase(),
    };
    // "pcm_s16le" and its like; A-law and µ-law are PCM by name only.
    let pcm = codec_name.starts_with("pcm") && !codec_name.ends_with("law");
    let codec_name = if pcm {
        "PCM".to_owned()
    } else {
        codec_name.to_ascii_uppercase().replace("_", " ")
    };
    let lossless = pcm || codec == CODEC_ID_FLAC || codec == CODEC_ID_ALAC;
    (container, codec_name, lossless)
}

/// Decodes `path` as [`decode_while`], returning how it's stored.
fn read(path: &Path, mut each: impl FnMut(&[f32], u32) -> bool) -> Result<FileFormat, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let stream = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|_| "not an audio file Das-Meter can read".to_owned())?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or("no audio in it")?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or("no audio in it")?
        .clone();
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|_| "its audio format isn't supported".to_owned())?;
    let codec = symphonia::default::get_codecs()
        .get_audio_decoder(params.codec)
        .map_or("", |c| c.codec.info.short_name);
    // PCM's bits are in its name ("pcm_f32le").
    let pcm_bits: String = codec
        .strip_prefix("pcm_")
        .map(|format| format.chars().filter(char::is_ascii_digit).collect())
        .unwrap_or_default();
    let float = codec.starts_with("pcm_f");
    let (container, codec, lossless) = names(format.format_info().short_name, params.codec, codec);
    let mut stored = FileFormat {
        extension: path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_uppercase())
            .unwrap_or_default(),
        container,
        codec,
        lossless,
        bits: params
            .bits_per_sample
            .or(params.bits_per_coded_sample)
            .and_then(|bits| u8::try_from(bits).ok())
            .or_else(|| pcm_bits.parse().ok()),
        float,
        kbps: None,
    };
    // For the bitrate: the audio's own bytes, without tags and pictures.
    let (mut bytes, mut seconds) = (0u64, 0f64);
    let mut samples: Vec<f32> = Vec::new();
    let mut stereo: Vec<f32> = Vec::new();
    let mut frames = 0u64;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buffer = match decoder.decode(&packet) {
            Ok(buffer) => buffer,
            // A damaged packet is skipped, as players do.
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        };
        let rate = buffer.spec().rate();
        let channels = buffer.spec().channels().count();
        if channels == 0 || rate == 0 {
            continue;
        }
        buffer.copy_to_vec_interleaved(&mut samples);
        stereo.clear();
        for frame in samples.chunks_exact(channels) {
            let (l, r) = (frame[0], frame[channels.min(2) - 1]);
            stereo.extend_from_slice(&[l, r]);
        }
        bytes += packet.data.len() as u64;
        seconds += (stereo.len() / 2) as f64 / f64::from(rate);
        frames += (stereo.len() / 2) as u64;
        if frames as f64 > MAX_SECONDS * f64::from(rate) {
            return Err("longer than two hours".into());
        }
        if !each(&stereo, rate) {
            break;
        }
    }
    if frames == 0 {
        return Err("no audio in it".into());
    }
    stored.kbps = (seconds > 0.0).then(|| {
        let kbps = (bytes as f64 * 8.0 / seconds / 1_000.0).round() as u32;
        // The silence an encoder adds isn't counted: 320 kbps would read 321.
        [96, 128, 160, 192, 224, 256, 320]
            .into_iter()
            .find(|usual| !stored.lossless && kbps.abs_diff(*usual) <= 2)
            .unwrap_or(kbps)
    });
    Ok(stored)
}

/// Checks a file for the Quality Meter: how it's stored, and what its audio
/// tells about where it comes from.
pub fn check(path: &Path) -> FileCheckState {
    let mut analyser: Option<QualityAnalyser> = None;
    let stored = read(path, |audio, rate| {
        match &mut analyser {
            Some(a) if a.sample_rate() == rate => a,
            _ => analyser.insert(QualityAnalyser::new(rate, Memory::Everything)),
        }
        .process(audio);
        true
    });
    match (stored, analyser) {
        (Ok(format), Some(analyser)) => FileCheckState::Done {
            format,
            reading: analyser.reading(),
        },
        (Err(reason), _) => FileCheckState::Failed(reason),
        (Ok(_), None) => FileCheckState::Failed("no audio in it".into()),
    }
}

/// A file's name as the check shows it.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| "File".to_owned(), |n| n.to_string_lossy().into_owned())
}

/// Analyses a file as the Tonal Balance Meter would hear it: every frame
/// of it summed, over `parts`.
pub fn analyse(path: &Path, mono_cutoff: f32, parts: Parts) -> Result<Summary, String> {
    let mut analyser: Option<FrameAnalyser> = None;
    let mut frames = Vec::new();
    decode(path, |audio, rate| {
        let analyser = match &mut analyser {
            Some(a) if a.sample_rate() == rate => a,
            _ => analyser.insert(FrameAnalyser::new(rate, mono_cutoff)),
        };
        analyser.process(audio);
        frames.extend(analyser.take_frames());
    })?;
    summarise(&frames, parts).ok_or_else(|| "only silence".to_owned())
}

/// A song's waveform for A/B: its length and the peak level in each of
/// [`dasmeter_core::OVERVIEW_POINTS`] equal stretches.
pub fn overview(path: &Path) -> Result<dasmeter_core::SongOverview, String> {
    // Peaks of short stretches first: the length isn't known until the end.
    const STRETCH: usize = 256;
    let (mut peaks, mut current, mut in_stretch) = (Vec::new(), 0.0f32, 0usize);
    let (mut frames, mut rate) = (0u64, 0u32);
    decode(path, |audio, from| {
        rate = from;
        for frame in audio.as_chunks::<2>().0 {
            current = current.max(frame[0].abs()).max(frame[1].abs());
            in_stretch += 1;
            if in_stretch == STRETCH {
                peaks.push(current);
                (current, in_stretch) = (0.0, 0);
            }
        }
        frames += (audio.len() / 2) as u64;
    })?;
    if in_stretch > 0 {
        peaks.push(current);
    }
    let points = dasmeter_core::OVERVIEW_POINTS;
    let overview = (0..points)
        .map(|k| {
            let (a, b) = (
                k * peaks.len() / points,
                ((k + 1) * peaks.len() / points).max(k * peaks.len() / points + 1),
            );
            peaks[a.min(peaks.len().saturating_sub(1))..b.min(peaks.len())]
                .iter()
                .copied()
                .fold(0.0f32, f32::max)
                .min(1.0)
        })
        .collect();
    Ok(dasmeter_core::SongOverview {
        seconds: frames as f32 / rate.max(1) as f32,
        peaks: overview,
    })
}

/// What a batch of files is for.
#[derive(Clone, Debug)]
pub enum Purpose {
    /// Songs for the Target called this.
    Target(String),
    /// A mix to compare (the first file only).
    Compare,
}

/// A batch of files for one Meter.
#[derive(Clone, Debug)]
pub struct Job {
    pub meter: usize,
    pub purpose: Purpose,
    pub files: Vec<PathBuf>,
    pub mono_cutoff: f32,
    pub parts: Parts,
}

/// What the background thread is asked for.
enum Work {
    Files(Job),
    Check { meter: usize, path: PathBuf },
}

/// What the background thread reports.
pub enum Report {
    /// A Quality Meter's file is checked.
    Checked { meter: usize, check: FileCheck },
    /// A file is done: its name and its summary, or why it couldn't be read.
    File {
        meter: usize,
        purpose: Purpose,
        parts: Parts,
        name: String,
        /// The file, for listening to it later (A/B).
        path: PathBuf,
        result: Result<Box<Summary>, String>,
    },
    /// The batch is done.
    Done { meter: usize },
}

/// The background thread: batches in, reports out, waking the app for each.
pub struct Uploads {
    work: Sender<Work>,
    reports: Receiver<Report>,
}

impl Uploads {
    pub fn start(wake: Arc<dyn Fn() + Send + Sync>) -> Uploads {
        let (work, queue) = channel::<Work>();
        let (report, reports) = channel();
        std::thread::Builder::new()
            .name("audio files".into())
            .spawn(move || {
                for work in queue {
                    let job = match work {
                        Work::Files(job) => job,
                        Work::Check { meter, path } => {
                            let check = FileCheck {
                                name: file_name(&path),
                                state: check(&path),
                                path,
                            };
                            let _ = report.send(Report::Checked { meter, check });
                            wake();
                            continue;
                        }
                    };
                    for path in &job.files {
                        let result = analyse(path, job.mono_cutoff, job.parts).map(Box::new);
                        let sent = report.send(Report::File {
                            meter: job.meter,
                            purpose: job.purpose.clone(),
                            parts: job.parts,
                            name: song_name(path),
                            path: path.clone(),
                            result,
                        });
                        wake();
                        if sent.is_err() {
                            return;
                        }
                    }
                    let _ = report.send(Report::Done { meter: job.meter });
                    wake();
                }
            })
            .expect("a thread for audio files");
        Uploads { work, reports }
    }

    pub fn add(&self, job: Job) {
        let _ = self.work.send(Work::Files(job));
    }

    pub fn check(&self, meter: usize, path: PathBuf) {
        let _ = self.work.send(Work::Check { meter, path });
    }

    pub fn reports(&self) -> impl Iterator<Item = Report> + '_ {
        self.reports.try_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 16-bit stereo WAV of a 55 Hz sine, `seconds` long.
    fn wav(path: &Path, seconds: f64) {
        let rate = 44_100u32;
        let frames = (seconds * f64::from(rate)) as u32;
        let mut data = Vec::new();
        for i in 0..frames {
            let t = f64::from(i) / f64::from(rate);
            let s = ((std::f64::consts::TAU * 55.0 * t).sin() * 0.5 * 32767.0) as i16;
            data.extend_from_slice(&s.to_le_bytes());
            data.extend_from_slice(&s.to_le_bytes());
        }
        let mut file = Vec::new();
        file.extend_from_slice(b"RIFF");
        file.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        file.extend_from_slice(b"WAVEfmt ");
        file.extend_from_slice(&16u32.to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&2u16.to_le_bytes());
        file.extend_from_slice(&rate.to_le_bytes());
        file.extend_from_slice(&(rate * 4).to_le_bytes());
        file.extend_from_slice(&4u16.to_le_bytes());
        file.extend_from_slice(&16u16.to_le_bytes());
        file.extend_from_slice(b"data");
        file.extend_from_slice(&(data.len() as u32).to_le_bytes());
        file.extend_from_slice(&data);
        std::fs::write(path, file).unwrap();
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dasmeter-audio-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn a_wav_file_is_analysed_like_the_live_meter() {
        let path = scratch("sine.wav");
        wav(&path, 4.0);
        let summary = analyse(&path, 120.0, Parts::Whole).unwrap();
        assert!(summary.seconds >= 3.0, "{}", summary.seconds);
        let sub = summary.sub.expect("a Sub note");
        assert_eq!(sub.note.to_string(), "A1");
        assert!((sub.frequency - 55.0).abs() < 1.0);
        assert!(summary.low_end_mono.unwrap() > 0.99);
    }

    #[test]
    fn what_isnt_audio_is_refused_with_a_reason() {
        let path = scratch("notes.wav");
        std::fs::write(&path, b"not audio at all").unwrap();
        assert!(analyse(&path, 120.0, Parts::Loud).is_err());
        assert!(analyse(&scratch("missing.flac"), 120.0, Parts::Loud).is_err());
    }

    /// The quality of every audio file in `DASMETER_QUALITY_FILES`, to try
    /// real encoders: `cargo test -p dasmeter-app quality_of_files -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs a folder of files"]
    fn quality_of_files() {
        let folder = std::env::var_os("DASMETER_QUALITY_FILES").expect("DASMETER_QUALITY_FILES");
        for path in audio_files_in(&[PathBuf::from(folder)]) {
            let name = file_name(&path);
            match check(&path) {
                FileCheckState::Done { format, reading } => {
                    let f = dasmeter_core::quality::file_findings(&format, &reading);
                    println!(
                        "{name:<32} {:<9} {:<28} {:<52} {}",
                        format!("{:?}", f.tone),
                        f.headline,
                        f.facts,
                        f.detail
                    );
                }
                other => println!("{name:<32} {other:?}"),
            }
        }
    }

    #[test]
    fn a_check_reads_how_the_file_is_stored() {
        let path = scratch("stored.wav");
        wav(&path, 4.0);
        let FileCheckState::Done { format, reading } = check(&path) else {
            panic!("not read");
        };
        assert_eq!(
            (format.container.as_str(), format.codec.as_str()),
            ("WAV", "PCM")
        );
        assert_eq!(
            (format.bits, format.float, format.lossless),
            (Some(16), false, true)
        );
        assert_eq!(format.kbps, Some(1_411));
        assert_eq!(reading.sample_rate, 44_100);
        assert_eq!(reading.bits, Some(dasmeter_analysis::BitDepth::Bits(16)));
        let bad = scratch("bad.wav");
        std::fs::write(&bad, b"not audio at all").unwrap();
        assert!(matches!(check(&bad), FileCheckState::Failed(_)));
    }

    #[test]
    fn folders_are_searched_for_audio_files() {
        let dir = scratch("folder");
        std::fs::create_dir_all(dir.join("inner")).unwrap();
        for name in ["b.wav", "a.FLAC", "cover.jpg", "inner/c.mp3"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let found: Vec<String> = audio_files_in(std::slice::from_ref(&dir))
            .iter()
            .map(|p| {
                // "/" between folders on every system, to compare.
                let parts: Vec<String> = p
                    .strip_prefix(&dir)
                    .unwrap()
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                parts.join("/")
            })
            .collect();
        assert_eq!(found, ["a.FLAC", "b.wav", "inner/c.mp3"]);
    }
}
