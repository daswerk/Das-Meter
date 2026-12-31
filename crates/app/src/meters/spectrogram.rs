//! The Spectrogram: the Spectrum over time, newest at the right edge,
//! log-frequency from the bottom up, each level a colour from the Theme's
//! Spectrum fill, line and accent up to its text colour at the top of the
//! range; the box being dragged to zoom into, and the zoom window showing
//! that box's frequencies finer and scrolling slower; the frequency and note
//! under the pointer, in either.

use dasmeter_analysis::note_name;
use dasmeter_core::meters::ZOOM_TITLE_HEIGHT;
use dasmeter_core::{Colour, Role, SpectrogramMeterSettings, SpectrogramZoom};

use super::labels::Align;
use super::shapes::Area;
use super::spectrum::{fraction_of, frequency_marks, hertz, pitch_label, text_width};
use super::{Canvas, map, mix};

/// Levels up to this one stay the panel's colour; the colours fade in over
/// the next [`FADE_IN`] levels, so quiet parts have no hard edge.
const FIRST_LEVEL: usize = 8;
const FADE_IN: usize = 16;

const FREQUENCY_MARKS: [(f32, &str); 8] = [
    (50.0, "50"),
    (100.0, "100"),
    (200.0, "200"),
    (500.0, "500"),
    (1_000.0, "1k"),
    (2_000.0, "2k"),
    (5_000.0, "5k"),
    (10_000.0, "10k"),
];

/// The colour of each level, from the quietest (faint fill) to the loudest.
fn colours(c: &Canvas) -> [Colour; 256] {
    let stops = [
        (0.0, c.colour(Role::SpectrumFill).faded(0.15)),
        (0.35, c.colour(Role::SpectrumFill)),
        (0.65, c.colour(Role::SpectrumLine)),
        (0.88, c.colour(Role::Accent)),
        (1.0, c.colour(Role::Text)),
    ];
    std::array::from_fn(|level| {
        let t = level as f32 / 255.0;
        let upper = stops
            .iter()
            .position(|(at, _)| *at >= t)
            .unwrap_or(stops.len() - 1);
        let lower = upper.saturating_sub(1);
        let ((a_at, a), (b_at, b)) = (stops[lower], stops[upper]);
        let span = (b_at - a_at).max(f32::EPSILON);
        let colour = mix(a, b, ((t - a_at) / span).clamp(0.0, 1.0));
        let fade = (level.saturating_sub(FIRST_LEVEL) as f32 / FADE_IN as f32).min(1.0);
        Colour {
            a: (f32::from(colour.a) * fade).round() as u8,
            ..colour
        }
    })
}

/// `meter` is the Meter's whole frame, gaps included, which `pointer` is measured in;
/// `area` the whole picture with its scale, which the box and the zoom
/// window are measured in.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas,
    meter: Area,
    area: Area,
    settings: &SpectrogramMeterSettings,
    columns: &[Vec<u8>],
    range: (f32, f32),
    lag: f32,
    selecting: Option<[f32; 4]>,
    zoom: Option<&SpectrogramZoom>,
    pointer: Option<[f32; 2]>,
) {
    let scale_width = if settings.show_scale { c.px(30.0) } else { 0.0 };
    let plot = Area {
        x: area.x + scale_width,
        width: (area.width - scale_width).max(1.0),
        ..area
    };
    let panel = zoom.map(|zoom| fraction_of(area, zoom.panel));
    // Labels and lines under the zoom window would show through it.
    c.covered = panel;
    let palette = colours(c);
    picture(c, plot, columns, lag, palette, None);
    if settings.show_scale {
        let marks: Vec<(f32, String)> = FREQUENCY_MARKS
            .iter()
            .map(|&(f, name)| (f, name.to_owned()))
            .collect();
        scale(c, area, plot, range, &marks, panel);
    }
    c.covered = None;

    // The box being dragged, or the one zoomed into.
    if let Some(selection) = selecting.or(zoom.map(|zoom| zoom.selection)) {
        let accent = c.colour(Role::Accent);
        let outline = fraction_of(area, selection);
        let thin = c.px(1.0).max(1.0);
        // The box is drawn over the pictures, the zoom window's too: only
        // what's beside that window shows.
        for piece in outside(outline, panel) {
            c.overlay.rect(piece, accent.faded(0.08));
        }
        for edge in [
            Area {
                height: thin,
                ..outline
            },
            Area {
                y: outline.bottom() - thin,
                height: thin,
                ..outline
            },
            Area {
                width: thin,
                ..outline
            },
            Area {
                x: outline.right() - thin,
                width: thin,
                ..outline
            },
        ] {
            for piece in outside(edge, panel) {
                c.overlay.rect(piece, accent.faded(0.8));
            }
        }
    }
    let zoomed = zoom
        .zip(panel)
        .map(|(zoom, panel)| (draw_zoom(c, panel, zoom, palette), zoom.range));

    let Some([x, y]) = pointer else { return };
    let at = [meter.x + x * meter.width, meter.y + y * meter.height];
    // Over the zoom window only its own picture reads out.
    match (panel, zoomed) {
        (Some(panel), Some((zoom_plot, zoom_range))) if contains(panel, at) => {
            readout(c, zoom_plot, zoom_range, at, None);
        }
        _ => readout(c, plot, range, at, panel),
    }
}

fn contains(area: Area, [x, y]: [f32; 2]) -> bool {
    (area.x..=area.right()).contains(&x) && (area.y..=area.bottom()).contains(&y)
}

/// The frequency at `at` in a picture showing `range` over `plot`, if it's over it.
fn frequency_at(plot: Area, (low, high): (f32, f32), at: [f32; 2]) -> Option<f32> {
    let up = (plot.bottom() - at[1]) / plot.height;
    contains(plot, at).then(|| low * (high / low).powf(up))
}

/// The parts of `area` that `hole` doesn't cover: above, below, left and
/// right of it.
fn outside(area: Area, hole: Option<Area>) -> Vec<Area> {
    let Some(hole) = hole else {
        return vec![area];
    };
    let top = hole.y.clamp(area.y, area.bottom());
    let bottom = hole.bottom().clamp(top, area.bottom());
    let left = hole.x.clamp(area.x, area.right());
    let right = hole.right().clamp(left, area.right());
    let beside = Area {
        y: top,
        height: bottom - top,
        ..area
    };
    [
        Area {
            height: top - area.y,
            ..area
        },
        Area {
            y: bottom,
            height: area.bottom() - bottom,
            ..area
        },
        Area {
            width: left - area.x,
            ..beside
        },
        Area {
            x: right,
            width: area.right() - right,
            ..beside
        },
    ]
    .into_iter()
    .filter(|piece| piece.width > 0.0 && piece.height > 0.0)
    .collect()
}

/// `line` across a plot, left out where it would cross `hole`.
fn around(line: Area, hole: Option<Area>) -> Vec<Area> {
    let pieces = match hole {
        Some(hole) if line.bottom() > hole.y && line.y < hole.bottom() => vec![
            Area {
                width: (hole.x - line.x).max(0.0),
                ..line
            },
            Area {
                x: hole.right(),
                width: (line.right() - hole.right()).max(0.0),
                ..line
            },
        ],
        _ => vec![line],
    };
    pieces.into_iter().filter(|p| p.width > 0.0).collect()
}

/// A line across `plot` under the pointer, with its frequency and note beside
/// the pointer, clear of `hole` (the zoom window).
fn readout(c: &mut Canvas, plot: Area, range: (f32, f32), at: [f32; 2], hole: Option<Area>) {
    let Some(frequency) = frequency_at(plot, range, at) else {
        return;
    };
    let [x, y] = at;
    let text = c.colour(Role::Text);
    let thin = c.px(1.0).max(1.0);
    let line = Area {
        y: y - thin / 2.0,
        height: thin,
        ..plot
    };
    // Edged in the panel's colour, to stand out where the picture is bright.
    let edge = Area {
        y: line.y - thin,
        height: 3.0 * thin,
        ..line
    };
    for piece in around(edge, hole) {
        c.overlay.rect(piece, c.colour(Role::Panel).faded(0.7));
    }
    for piece in around(line, hole) {
        c.overlay.rect(piece, text.faded(0.9));
    }

    let label = pitch_label(frequency, note_name(frequency));
    let pad = c.px(3.0);
    let gap = c.px(6.0);
    let width = text_width(c, &label, 11.0) * c.styling.text_scale + 2.0 * pad;
    let height = c.px(11.0) * c.styling.text_scale + 2.0 * pad;
    // The side of the zoom window the pointer is on.
    let (left, right) = match hole {
        Some(hole) if x < hole.x => (plot.x, hole.x),
        Some(hole) if x > hole.right() => (hole.right(), plot.right()),
        _ => (plot.x, plot.right()),
    };
    // Right of the pointer, else left of it; above the line, else under it.
    let start = if x + gap + width <= right {
        x + gap
    } else {
        (x - gap - width).max(left)
    };
    let top = if y - gap - height >= plot.y {
        y - gap - height
    } else {
        y + gap
    };
    // The picture is bright where it's loud: the label needs its own ground.
    let back = Area {
        x: start,
        y: top,
        width,
        height,
    };
    let ground = Colour {
        a: 230,
        ..c.colour(Role::Panel)
    };
    c.overlay.rounded_rect(back, pad, ground);
    c.text(&label, start + pad, top + pad, 11.0, text, Align::Left);
}

/// The picture, on the GPU: newest against the right edge, scrolling
/// smoothly by the columns still to come in.
fn picture(
    c: &mut Canvas,
    plot: Area,
    columns: &[Vec<u8>],
    lag: f32,
    palette: [Colour; 256],
    back: Option<Colour>,
) {
    let rows = columns.first().map_or(0, Vec::len);
    c.heatmap.draw(
        plot,
        columns,
        dasmeter_analysis::spectrogram::COLUMNS,
        rows,
        lag,
        palette,
        back,
    );
}

/// The frequency scale: faint lines across `plot` (around `hole`, where the
/// zoom window is), labels right-aligned on its left.
fn scale(
    c: &mut Canvas,
    area: Area,
    plot: Area,
    range: (f32, f32),
    marks: &[(f32, String)],
    hole: Option<Area>,
) {
    let (grid, dim) = (c.colour(Role::Grid), c.dim());
    let (low, high) = (range.0.max(1.0).ln(), range.1.max(1.0).ln());
    let y_of = |f: f32| map(f.max(1.0).ln(), (low, high), plot.bottom(), plot.y);
    let thin = c.px(1.0).max(1.0);
    let mut last_label: Option<f32> = None;
    for (frequency, name) in marks {
        let frequency = *frequency;
        if frequency < range.0 || frequency > range.1 {
            continue;
        }
        let y = y_of(frequency);
        let line = Area {
            y: y - thin / 2.0,
            height: thin,
            ..plot
        };
        for piece in around(line, hole) {
            c.overlay.rect(piece, grid.faded(0.35));
        }
        let clear = last_label.is_none_or(|last| last - y > c.px(12.0));
        if clear && y - c.px(6.0) > area.y && y + c.px(6.0) < area.bottom() {
            c.text(
                name,
                plot.x - c.px(4.0),
                y - c.px(6.0),
                9.0,
                dim,
                Align::Right,
            );
            last_label = Some(y);
        }
    }
}

/// The zoom window: a frame and title bar with a close button, then the
/// box's frequencies as their own picture with their own scale. Returns where
/// that picture is.
fn draw_zoom(c: &mut Canvas, panel: Area, zoom: &SpectrogramZoom, palette: [Colour; 256]) -> Area {
    let (text, dim) = (c.colour(Role::Text), c.dim());
    let opaque = |colour: Colour| Colour { a: 255, ..colour };
    let back = opaque(c.colour(Role::Panel));
    // Only the frame's edges: the overlay goes over the zoom picture.
    let edge = opaque(c.colour(Role::Grid));
    let thin = c.px(1.0);
    for side in [
        Area {
            height: thin,
            ..panel
        },
        Area {
            y: panel.bottom() - thin,
            height: thin,
            ..panel
        },
        Area {
            width: thin,
            ..panel
        },
        Area {
            x: panel.right() - thin,
            width: thin,
            ..panel
        },
    ] {
        c.overlay.rect(side, edge);
    }
    let inside = panel.inset(thin);
    let title_height = c.px(ZOOM_TITLE_HEIGHT);
    let (title, body) = inside.split_top(title_height);
    c.overlay.rect(title, back);
    let label = format!("{} – {}", hertz(zoom.range.0), hertz(zoom.range.1));
    let close = Area {
        x: title.right() - title_height,
        width: title_height,
        ..title
    };
    c.text(
        &label,
        title.x + c.px(8.0),
        title.y + c.px(4.0),
        10.0,
        dim,
        Align::Left,
    );
    c.overlay
        .rect(close.inset(c.px(3.0)), c.colour(Role::Grid).faded(0.6));
    c.text(
        "×",
        close.x + close.width / 2.0,
        close.y + c.px(2.0),
        13.0,
        text,
        Align::Centre,
    );

    let scale_width = c.px(36.0);
    let plot = Area {
        x: body.x + scale_width,
        width: (body.width - scale_width - c.px(4.0)).max(1.0),
        height: (body.height - c.px(4.0)).max(1.0),
        ..body
    };
    // The scale's strip, then the picture over the panel's colour.
    c.overlay.rect(
        Area {
            width: scale_width,
            ..body
        },
        back,
    );
    c.overlay.rect(
        Area {
            x: plot.right(),
            width: (body.right() - plot.right()).max(0.0),
            ..body
        },
        back,
    );
    c.overlay.rect(
        Area {
            y: plot.bottom(),
            height: (body.bottom() - plot.bottom()).max(0.0),
            ..body
        },
        back,
    );
    picture(c, plot, &zoom.columns, zoom.lag, palette, Some(back));
    let marks = frequency_marks(zoom.range);
    scale(c, body, plot, zoom.range, &marks, None);
    plot
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLOT: Area = Area {
        x: 40.0,
        y: 10.0,
        width: 400.0,
        height: 300.0,
    };

    #[test]
    fn the_frequency_under_the_pointer_runs_up_the_picture() {
        let at = |y: f32| frequency_at(PLOT, (20.0, 20_000.0), [200.0, y]).unwrap();
        assert!((at(310.0) - 20.0).abs() < 0.01, "the bottom edge");
        assert!((at(10.0) - 20_000.0).abs() < 5.0, "the top edge");
        // Two thirds of three decades up: 2 kHz.
        assert!((at(110.0) - 2_000.0).abs() < 1.0, "{}", at(110.0));
    }

    #[test]
    fn beside_the_picture_there_is_no_frequency() {
        for at in [[20.0, 100.0], [450.0, 100.0], [200.0, 5.0], [200.0, 315.0]] {
            assert_eq!(frequency_at(PLOT, (20.0, 20_000.0), at), None, "{at:?}");
        }
    }

    #[test]
    fn the_box_shows_only_beside_the_zoom_window() {
        let boxed = Area {
            x: 100.0,
            y: 100.0,
            width: 200.0,
            height: 100.0,
        };
        // Every combination of a window over a corner, an edge, the middle,
        // all of the box and none of it.
        for (x, y, width, height) in [
            (50.0, 50.0, 100.0, 300.0),
            (50.0, 50.0, 100.0, 100.0),
            (150.0, 120.0, 50.0, 30.0),
            (0.0, 0.0, 500.0, 500.0),
            (400.0, 100.0, 50.0, 50.0),
        ] {
            let window = Area {
                x,
                y,
                width,
                height,
            };
            let covered = {
                let w = (window.right().min(300.0) - x.max(100.0)).max(0.0);
                let h = (window.bottom().min(200.0) - y.max(100.0)).max(0.0);
                w * h
            };
            let pieces = outside(boxed, Some(window));
            for piece in &pieces {
                assert!(
                    piece.right() <= window.x
                        || piece.x >= window.right()
                        || piece.bottom() <= window.y
                        || piece.y >= window.bottom(),
                    "{piece:?} is under {window:?}"
                );
            }
            let shown: f32 = pieces.iter().map(|p| p.width * p.height).sum();
            assert_eq!(shown, 20_000.0 - covered, "{window:?}");
        }
        assert_eq!(outside(boxed, None), vec![boxed]);
    }

    #[test]
    fn a_line_stops_at_the_zoom_window() {
        let line = Area {
            y: 100.0,
            height: 1.0,
            ..PLOT
        };
        let hole = Area {
            x: 240.0,
            y: 20.0,
            width: 190.0,
            height: 280.0,
        };
        let pieces = around(line, Some(hole));
        assert_eq!(pieces.len(), 2);
        assert_eq!((pieces[0].x, pieces[0].right()), (40.0, 240.0));
        assert_eq!((pieces[1].x, pieces[1].right()), (430.0, 440.0));
        // Under it, the line goes all the way.
        assert_eq!(around(Area { y: 305.0, ..line }, Some(hole)).len(), 1);
    }
}
