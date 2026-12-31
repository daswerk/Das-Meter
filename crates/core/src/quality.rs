//! The Quality Meter: what its reading says in words, live and for a checked file.

use dasmeter_analysis::{BitDepth, QualityReading, Verdict};

/// The Quality Meter's settings.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct QualityMeterSettings {
    /// The averaged spectrum with its cut-off, beside or under the words.
    /// Default on.
    pub show_spectrum: bool,
}

impl Default for QualityMeterSettings {
    fn default() -> Self {
        QualityMeterSettings {
            show_spectrum: true,
        }
    }
}

/// How a file stores its audio, as it says itself.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct FileFormat {
    /// The file's extension, in capitals ("WAV").
    pub extension: String,
    /// What the file really is ("WAV", "AIFF", "MP3", "M4A"…).
    pub container: String,
    /// What the audio in it is stored as ("PCM", "FLAC", "MP3", "AAC"…).
    pub codec: String,
    /// Whether that keeps every sample.
    pub lossless: bool,
    /// Bits per sample, for lossless ones.
    pub bits: Option<u8>,
    /// Whether the samples are floating point.
    pub float: bool,
    pub kbps: Option<u32>,
}

/// A file checked in place of what's playing.
#[derive(Clone, Debug, PartialEq)]
pub struct FileCheck {
    /// The file's name, with its extension.
    pub name: String,
    /// The file itself: others may have the same name.
    pub path: std::path::PathBuf,
    pub state: FileCheckState,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FileCheckState {
    /// It's being read.
    Reading,
    /// It couldn't be, and why.
    Failed(String),
    Done {
        format: FileFormat,
        reading: QualityReading,
    },
}

/// Good or bad news, for its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Nothing to say either way.
    Neutral,
    Good,
    Doubtful,
    Bad,
}

/// What the Meter says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Findings {
    pub tone: Tone,
    /// The verdict in a few words.
    pub headline: String,
    /// What it's based on.
    pub detail: String,
    /// Rate, bits and, for a file, its format and bitrate.
    pub facts: String,
}

/// A measured frequency: "16.7 kHz".
fn khz(hz: f32) -> String {
    format!("{} kHz", (hz / 100.0).round() / 10.0)
}

/// A sample rate, in full: "44.1 kHz", "22.05 kHz".
fn rate(hz: u32) -> String {
    format!("{} kHz", f64::from(hz) / 1_000.0)
}

fn like(like_kbps: (u16, u16)) -> String {
    format!("{}–{} kbps", like_kbps.0, like_kbps.1)
}

fn cut_off(reading: &QualityReading) -> String {
    format!("Cut off at {}", khz(reading.cutoff.unwrap_or_default()))
}

/// What's said about how the lower rate shows.
fn upsampled(from: u32, or_lower: bool) -> String {
    format!(
        "Really {}{}",
        rate(from),
        if or_lower { " or less" } else { "" }
    )
}

fn findings(
    tone: Tone,
    headline: impl Into<String>,
    detail: impl Into<String>,
    facts: String,
) -> Findings {
    Findings {
        tone,
        headline: headline.into(),
        detail: detail.into(),
        facts,
    }
}

fn low_rate(reading: &QualityReading, facts: String) -> Findings {
    findings(
        Tone::Doubtful,
        "Low sample rate",
        format!("Nothing above {}", khz(reading.sample_rate as f32 / 2.0)),
        facts,
    )
}

fn too_few_highs(facts: String) -> Findings {
    findings(
        Tone::Neutral,
        "Can't tell",
        "Too few highs in this music",
        facts,
    )
}

/// What the live reading says: which format it's like, as what plays has
/// already been decoded.
pub fn live_findings(reading: &QualityReading) -> Findings {
    let bits = match reading.bits {
        Some(BitDepth::Bits(bits)) => format!(" · {bits}-bit"),
        Some(BitDepth::Finer) => " · over 24-bit".to_owned(),
        None => String::new(),
    };
    let facts = rate(reading.sample_rate) + &bits;
    match reading.verdict {
        Verdict::Listening => findings(
            Tone::Neutral,
            "Listening…",
            "Play a few seconds, or drop a file here",
            facts,
        ),
        Verdict::TooFewHighs => too_few_highs(facts),
        Verdict::NoCutOff => findings(
            Tone::Good,
            "Like WAV or FLAC",
            "The highs aren't cut off. Only MP3 or AAC at 256 kbps and up could still hide",
            facts,
        ),
        Verdict::LowRate => low_rate(reading, facts),
        Verdict::MaybeLossy => findings(
            Tone::Doubtful,
            "Like MP3, 320 kbps",
            format!("{}. Some masters are too", cut_off(reading)),
            facts,
        ),
        Verdict::Lossy { like_kbps } => findings(
            Tone::Bad,
            format!("Like MP3 or AAC, {}", like(like_kbps)),
            format!("{}, as lossy files are", cut_off(reading)),
            facts,
        ),
        // A 44.1 kHz song on a 48 kHz output is as good as it was.
        Verdict::Upsampled { from, or_lower } => findings(
            if reading.sample_rate <= 48_000 {
                Tone::Good
            } else {
                Tone::Doubtful
            },
            format!(
                "Like WAV or FLAC, {}{}",
                rate(from),
                if or_lower { " or less" } else { "" }
            ),
            format!("Raised to {} on the way", rate(reading.sample_rate)),
            facts,
        ),
    }
}

impl FileFormat {
    /// "WAV · 44.1 kHz · 16-bit · 1411 kbps".
    fn facts(&self, reading: &QualityReading) -> String {
        let mut facts = self.container.clone();
        if !self.codec.is_empty() && self.codec != self.container && self.codec != "PCM" {
            facts += &format!(" ({})", self.codec);
        }
        facts += &format!(" · {}", rate(reading.sample_rate));
        if let Some(bits) = self.bits.filter(|_| self.lossless) {
            facts += &format!(" · {bits}-bit{}", if self.float { " float" } else { "" });
            if let Some(used) = self.padded(reading) {
                facts += &format!(" (really {used})");
            }
        }
        if let Some(kbps) = self.kbps {
            facts += &format!(" · {kbps} kbps");
        }
        facts
    }

    /// The bits really used, where 16 or fewer are stored as more.
    fn padded(&self, reading: &QualityReading) -> Option<u8> {
        match (self.bits, reading.bits) {
            (Some(stored), Some(BitDepth::Bits(used))) if used <= 16 && stored > 16 => Some(used),
            _ => None,
        }
    }

    /// What someone who sees the file takes it for: "WAV", "FLAC", "ALAC".
    fn called(&self) -> &str {
        if self.codec == "PCM" || self.codec.is_empty() {
            &self.container
        } else {
            &self.codec
        }
    }

    /// Whether the extension promises a lossless file.
    fn promises_lossless(&self) -> bool {
        matches!(
            self.extension.as_str(),
            "WAV" | "WAVE" | "AIF" | "AIFF" | "AIFC" | "FLAC"
        )
    }
}

/// What a checked file's reading says.
pub fn file_findings(format: &FileFormat, reading: &QualityReading) -> Findings {
    let facts = format.facts(reading);
    if !format.lossless {
        return lossy_file(format, reading, facts);
    }
    let called = format.called();
    // Cut-offs first: they say more than unused bits.
    match reading.verdict {
        Verdict::Lossy { like_kbps } => {
            return findings(
                Tone::Bad,
                format!("Not a real {called}"),
                format!(
                    "Was lossy before: cut off at {}, like MP3 or AAC at {}{}",
                    khz(reading.cutoff.unwrap_or_default()),
                    like(like_kbps),
                    // Audio raised from a low sample rate ends there too.
                    if like_kbps.0 < 96 {
                        ". Or raised from a low sample rate"
                    } else {
                        ""
                    }
                ),
                facts,
            );
        }
        Verdict::MaybeLossy => {
            return findings(
                Tone::Doubtful,
                format!("Maybe not a real {called}"),
                format!(
                    "{}, like an MP3 at 320 kbps. Some masters are too",
                    cut_off(reading)
                ),
                facts,
            );
        }
        Verdict::Upsampled { from, or_lower } => {
            return findings(
                Tone::Doubtful,
                upsampled(from, or_lower),
                format!("Raised to {}", rate(reading.sample_rate)),
                facts,
            );
        }
        _ => {}
    }
    if let (Some(stored), Some(used)) = (format.bits, format.padded(reading)) {
        return findings(
            Tone::Doubtful,
            format!("Really {used}-bit"),
            format!("Stored as {stored}-bit, the rest is empty"),
            facts,
        );
    }
    match reading.verdict {
        Verdict::NoCutOff => findings(
            Tone::Good,
            "No sign of a fake",
            "The highs aren't cut off. Only MP3 or AAC at 256 kbps and up could still hide",
            facts,
        ),
        Verdict::LowRate => low_rate(reading, facts),
        Verdict::Listening => findings(
            Tone::Neutral,
            "Can't tell",
            "Too short, or too quiet",
            facts,
        ),
        _ => too_few_highs(facts),
    }
}

/// A file that says it's lossy, unless its extension promises more.
fn lossy_file(format: &FileFormat, reading: &QualityReading, facts: String) -> Findings {
    let codec = format.called();
    if format.promises_lossless() {
        return findings(
            Tone::Bad,
            format!("Not a real {}", format.extension),
            format!("There's {codec} audio inside"),
            facts,
        );
    }
    let headline = match format.kbps {
        Some(kbps) => format!("{codec}, {kbps} kbps"),
        None => codec.to_owned(),
    };
    // Its highs end far lower than its bitrate would need.
    if let (Verdict::Lossy { like_kbps }, Some(kbps)) = (reading.verdict, format.kbps)
        && kbps > u32::from(like_kbps.1) * 3 / 2
    {
        return findings(
            Tone::Bad,
            format!("{codec} made from a worse one"),
            format!("{}, like {}", cut_off(reading), like(like_kbps)),
            facts,
        );
    }
    let detail = match reading.cutoff {
        Some(_) => format!("A lossy file. {}", cut_off(reading)),
        None => "A lossy file, with its highs kept".to_owned(),
    };
    findings(Tone::Neutral, headline, detail, facts)
}
