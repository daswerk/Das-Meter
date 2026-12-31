//! The Quality Meter: its verdict in words, with a dot in the verdict's
//! colour, the facts under it, and the averaged spectrum with a line where it's
//! cut off. Short and wide, as in the Bar, the spectrum sits beside the words.

use dasmeter_analysis::QualityReading;
use dasmeter_core::quality::{Findings, Tone, file_findings, live_findings};
use dasmeter_core::{Colour, FileCheckState, QualityMeterSettings, QualityShown, Role};

use super::labels::Align;
use super::shapes::Area;
use super::{Canvas, map};

/// Shorter than this (logical px), the spectrum sits beside the words.
const COMPACT_HEIGHT: f32 = 150.0;
/// A character's width as a fraction of the text's size.
const CHAR: f32 = 0.6;
/// The levels the spectrum shows, in dB.
const LEVELS: (f32, f32) = (-130.0, -20.0);
/// The smallest text that's still read, in logical px.
const SMALLEST: f32 = 8.0;

/// The least contrast text can be read at (WCAG's for large text).
const READABLE: f32 = 3.0;

/// How far apart two colours are in brightness, from 1 to 21 (WCAG).
fn contrast(a: Colour, b: Colour) -> f32 {
    let luminance = |c: Colour| {
        let linear = |x: u8| (f32::from(x) / 255.0).powf(2.2);
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// A line of the words: its text, size and colour, and whether it's bold.
struct Line {
    text: String,
    size: f32,
    colour: Colour,
    bold: bool,
}

pub fn draw(c: &mut Canvas, area: Area, settings: &QualityMeterSettings, shown: &QualityShown) {
    let (name, said, reading) = match shown {
        QualityShown::Live(reading) => (None, live_findings(reading), Some(reading)),
        QualityShown::File(check) => {
            let name = Some(check.name.as_str());
            match &check.state {
                FileCheckState::Reading => (name, plain("Checking the file…", ""), None),
                FileCheckState::Failed(reason) => (name, plain("Couldn't read it", reason), None),
                FileCheckState::Done { format, reading } => {
                    (name, file_findings(format, reading), Some(reading))
                }
            }
        }
    };
    let tone = match said.tone {
        Tone::Neutral => c.dim(),
        Tone::Good => c.colour(Role::CorrelationPositive),
        Tone::Doubtful => c.colour(Role::TunerOff),
        Tone::Bad => c.colour(Role::CorrelationNegative),
    };
    // A Theme may keep a correlation colour almost as dark as its panels.
    let tone = if contrast(tone, c.colour(Role::Panel)) < READABLE {
        c.colour(Role::Text)
    } else {
        tone
    };
    let spectrum = reading.filter(|r| settings.show_spectrum && !r.levels.is_empty());
    let compact = area.height < c.px(COMPACT_HEIGHT);
    let gap = c.px(10.0);
    let (words, plot) = match spectrum {
        None => (area, None),
        Some(_) if compact => {
            let (words, plot) = area.split_right(area.width * 0.42);
            let plot = (plot.width > c.px(90.0)).then_some(plot);
            (if plot.is_some() { words } else { area }, plot)
        }
        Some(_) => {
            let (words, plot) =
                area.split_top((area.height * 0.38).max(c.px(112.0) * c.styling.text_scale));
            (words, Some(plot))
        }
    };
    let words = Area {
        width: (words.width - if compact { gap } else { 0.0 }).max(1.0),
        ..words
    };
    draw_words(c, words, name, &said, tone, compact);
    if let (Some(plot), Some(reading)) = (plot, spectrum) {
        draw_spectrum(c, plot, reading, tone);
    }
}

fn plain(headline: &str, detail: &str) -> Findings {
    Findings {
        tone: Tone::Neutral,
        headline: headline.to_owned(),
        detail: detail.to_owned(),
        facts: String::new(),
    }
}

/// `text` in lines of at most `chars`, broken between words.
fn wrap(text: &str, chars: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.chars().count() + 1 + word.chars().count() <= chars => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}

/// `text`, its middle left out if it's longer than `chars` (a file's name
/// keeps its start and its extension).
fn shorten(text: &str, chars: usize) -> String {
    let count = text.chars().count();
    if count <= chars || chars < 5 {
        return text.to_owned();
    }
    let end = (chars / 3).max(4).min(chars - 1);
    let start = chars - 1 - end;
    let head: String = text.chars().take(start).collect();
    let tail: String = text.chars().skip(count - end).collect();
    format!("{head}…{tail}")
}

fn draw_words(
    c: &mut Canvas,
    area: Area,
    name: Option<&str>,
    said: &Findings,
    tone: Colour,
    compact: bool,
) {
    let (text, dim) = (c.colour(Role::Text), c.dim());
    let unit = c.scale * c.styling.text_scale;
    let dot = c.px(8.0);
    let indent = dot + c.px(8.0);
    let chars = |size: f32, width: f32| (width / (CHAR * size * unit)).floor().max(1.0) as usize;
    // The largest size (up to `most`) `text` fits the width at.
    let fitting = |text: &str, most: f32, width: f32| {
        (width / (CHAR * unit * text.chars().count().max(1) as f32)).clamp(SMALLEST, most)
    };
    let largest = if compact { 18.0 } else { 30.0 };
    let headline = fitting(&said.headline, largest, area.width - indent);
    let small = if compact { 10.0 } else { 12.0 };

    let mut lines = vec![Line {
        text: shorten(&said.headline, chars(headline, area.width - indent)),
        size: headline,
        colour: text,
        bold: true,
    }];
    let quiet = |text: String, size: f32, colour: Colour| Line {
        text,
        size,
        colour,
        bold: false,
    };
    if !said.facts.is_empty() {
        let size = fitting(&said.facts, small, area.width);
        lines.push(quiet(
            shorten(&said.facts, chars(size, area.width)),
            size,
            text,
        ));
    }
    // One less, for the … if there's no room for all of it.
    let details = wrap(
        &said.detail,
        chars(small, area.width).saturating_sub(1).max(1),
    );
    for line in &details {
        lines.push(quiet(line.clone(), small, dim));
    }
    if let Some(name) = name {
        let line = quiet(shorten(name, chars(small, area.width)), small, dim);
        // A file's name leads, where there's room for it.
        lines.insert(if compact { lines.len() } else { 0 }, line);
    }

    // As many lines as fit, the last ones left out first.
    let height = |line: &Line| line.size * unit * 1.35;
    let mut total = 0.0;
    let fitting_lines = lines
        .iter()
        .take_while(|line| {
            let fits = total == 0.0 || total + height(line) <= area.height;
            if fits {
                total += height(line);
            }
            fits
        })
        .count();
    let cut_short = fitting_lines < lines.len() && !details.is_empty();
    lines.truncate(fitting_lines);
    if cut_short
        && let Some(last) = lines.last_mut()
        && details.contains(&last.text)
        && details.last() != Some(&last.text)
    {
        last.text.push('…');
    }
    let mut y = area.y + ((area.height - total) / 2.0).max(0.0);
    for line in &lines {
        let mut x = area.x;
        if line.bold {
            let middle = y + line.size * unit * 0.62;
            c.shapes.rounded_rect(
                Area {
                    x,
                    y: middle - dot / 2.0,
                    width: dot,
                    height: dot,
                },
                dot / 2.0,
                tone,
            );
            x += indent;
            c.bold(&line.text, x, y, line.size, line.colour, Align::Left);
        } else {
            c.text(&line.text, x, y, line.size, line.colour, Align::Left);
        }
        y += height(line);
    }
}

fn draw_spectrum(c: &mut Canvas, area: Area, reading: &QualityReading, tone: Colour) {
    let nyquist = reading.sample_rate as f32 / 2.0;
    let (plot, labels) = area.split_bottom(c.px(13.0) * c.styling.text_scale);
    let x_of = |hz: f32| map(hz, (0.0, nyquist), plot.x, plot.right());
    let y_of = |db: f32| map(db.clamp(LEVELS.0, LEVELS.1), LEVELS, plot.bottom(), plot.y);
    let (grid, dim) = (c.colour(Role::Grid), c.dim());
    // Every 5 kHz, further apart where they'd run into each other.
    let mut step = 5_000.0;
    while plot.width / nyquist * step < c.px(34.0) * c.styling.text_scale {
        step *= 2.0;
    }
    let mut hz = step;
    while hz < nyquist {
        let x = x_of(hz);
        c.shapes.rect(
            Area {
                x,
                width: c.px(1.0).max(1.0),
                ..plot
            },
            grid,
        );
        if x + c.px(14.0) < plot.right() {
            let label = format!("{:.0}k", hz / 1_000.0);
            c.text(&label, x, labels.y + c.px(1.0), 9.0, dim, Align::Centre);
        }
        hz += step;
    }
    let count = reading.levels.len() as f32;
    let points: Vec<[f32; 2]> = reading
        .levels
        .iter()
        .enumerate()
        .map(|(i, db)| [x_of((i as f32 + 0.5) / count * nyquist), y_of(*db)])
        .collect();
    let (line, fill) = (c.colour(Role::SpectrumLine), c.colour(Role::SpectrumFill));
    c.shapes
        .fill_under(&points, plot.bottom(), fill.faded(0.5), fill.faded(0.1));
    let width = c.stroke(1.5);
    c.shapes.polyline(&points, width, line);
    if let Some(cutoff) = reading.cutoff {
        let x = x_of(cutoff);
        let width = c.stroke(2.0);
        c.shapes.rect(
            Area {
                x: x - width / 2.0,
                width,
                ..plot
            },
            tone,
        );
        // Beside the line, where there's room.
        let label = format!("{:.1} kHz", cutoff / 1_000.0);
        let room = CHAR * 10.0 * c.scale * c.styling.text_scale * label.len() as f32 + c.px(6.0);
        if x - room > plot.x {
            c.text(&label, x - c.px(5.0), plot.y, 10.0, tone, Align::Right);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_keeps_its_start_and_its_extension() {
        assert_eq!(shorten("short.wav", 20), "short.wav");
        let short = shorten("A very long name of a song (Extended Mix).wav", 20);
        assert_eq!(short.chars().count(), 20);
        assert!(short.starts_with("A very") && short.ends_with(".wav"));
    }

    #[test]
    fn a_colour_as_dark_as_the_panel_isnt_readable() {
        let panel = Colour::rgb(0x1e, 0x1a, 0x19);
        assert!(contrast(Colour::rgb(0x50, 0x10, 0x14), panel) < READABLE);
        assert!(contrast(Colour::rgb(0xf0, 0x3e, 0x3e), panel) > READABLE);
    }

    #[test]
    fn details_wrap_between_words() {
        assert_eq!(
            wrap("Cut off at 16 kHz, like MP3", 12),
            ["Cut off at", "16 kHz, like", "MP3"]
        );
    }
}
