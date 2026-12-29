use crate::theme;
use gtk4::{DrawingArea, cairo, prelude::*};
use massiveeq_core::{
    ChannelSelection, CurvePoint, Filter, FilterKind, MeasurementField, ProfileAnalysis,
    ProfileDocument, alignment_level, analysis::ResponsePoint, curve_at, is_range,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub const LEFT: f64 = 58.0;
pub const RIGHT: f64 = 24.0;
pub const TOP: f64 = 52.0;
/// The middle of the row above the plot, shared with the buttons there.
const LEGEND_ROW: f64 = 27.0;
pub const BOTTOM: f64 = 42.0;
/// Half the vertical range: ±10 dB for EQ alone, wider behind curves.
const EQ_RANGE_DB: f64 = 10.0;
const CURVE_RANGE_DB: f64 = 20.0;
/// Steps the graph widens to when a band or the curve reaches its edge.
const WIDER_RANGES_DB: [f64; 3] = [20.0, 30.0, 40.0];
/// The narrowest and widest range the user can fix the graph at.
pub const FIXED_RANGE_DB: (f64, f64) = (3.0, 60.0);

thread_local! {
    // Set each draw; read by the hit-testing helpers so points and drags
    // always agree with what is on screen.
    static RANGE_DB: Cell<f64> = const { Cell::new(EQ_RANGE_DB) };
    static RANGE_HELD: Cell<bool> = const { Cell::new(false) };
    static RANGE_FIXED: Cell<Option<f64>> = const { Cell::new(None) };
}

fn range_db() -> f64 {
    RANGE_DB.with(Cell::get)
}

/// Half the vertical range now on screen.
pub fn shown_range() -> f64 {
    range_db()
}

/// The range the user fixed the graph at, or `None` while it fits the EQ.
pub fn fixed_range() -> Option<f64> {
    RANGE_FIXED.with(Cell::get)
}

pub fn fix_range(range: Option<f64>) {
    let (low, high) = FIXED_RANGE_DB;
    RANGE_FIXED.with(|cell| cell.set(range.map(|range| range.round().clamp(low, high))));
}

/// Keep the range while a band is dragged, so the scale never moves under
/// the pointer.
pub fn hold_range(held: bool) {
    RANGE_HELD.with(|cell| cell.set(held));
}

/// The narrowest range that shows every band, and the EQ curve, inside its
/// edges. `base` is the range when nothing needs more.
fn fitted_range(
    base: f64,
    document: Option<&ProfileDocument>,
    analysis: Option<&ProfileAnalysis>,
) -> f64 {
    let mut reach = 0.0_f64;
    // Cut filters and impulse responses fall away without limit, so only
    // bands with a gain can widen the graph downwards.
    let mut bounded = true;
    if let Some(document) = document {
        bounded = document.convolutions.is_empty() && document.graphic_eqs.is_empty();
        for filter in &document.filters {
            if matches!(
                filter.kind,
                FilterKind::Peaking | FilterKind::LowShelf | FilterKind::HighShelf
            ) {
                reach = reach.max(filter.gain_db.abs());
            } else {
                bounded = false;
            }
        }
    }
    if let Some(analysis) = analysis {
        for point in analysis
            .left
            .response
            .iter()
            .chain(&analysis.right.response)
        {
            if point.gain_db > 0.0 || bounded {
                reach = reach.max(point.gain_db.abs());
            }
        }
    }
    std::iter::once(base)
        .chain(WIDER_RANGES_DB.into_iter().filter(|range| *range > base))
        .find(|range| reach < *range - 0.005)
        .unwrap_or(WIDER_RANGES_DB[2])
}

const MIN_FREQUENCY: f64 = 20.0;
const MAX_FREQUENCY: f64 = 20_000.0;
const FINE_FREQUENCY_OCTAVES: f64 = 1.0 / 48.0;
/// The band gain knob's range; arrow keys stay within it.
pub const GAIN_LIMIT_DB: f64 = 24.0;
const Q_STEP_FACTOR: f64 = 1.1;

/// Things drawn on the graph besides the EQ response.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Overlay {
    /// Frequency the tone finder is playing.
    pub tone: Option<f64>,
    /// A headphone measurement and a target (line or range) for this profile.
    /// With placements this is their median.
    pub measurement: Option<Vec<CurvePoint>>,
    pub target: Option<Vec<CurvePoint>>,
    /// The spread of the measurement and its placements, when there are any.
    pub field: Option<MeasurementField>,
    pub measurement_channels: Option<massiveeq_core::MeasurementChannels>,
    /// Curves are hidden, as while tuning by ear.
    pub hidden: bool,
    /// Leave out the STEREO / L R legend, as for a microphone.
    pub no_channel_legend: bool,
    /// The band under the pointer, which a press would pick up.
    pub hovered: Option<usize>,
    /// Where the curve legend starts: after the buttons over the plot's
    /// top left, on their row.
    pub legend_left: f64,
}

impl Overlay {
    fn has_curves(&self) -> bool {
        !self.hidden && (self.measurement.is_some() || self.target.is_some())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NudgeDirection {
    Up,
    Down,
    Left,
    Right,
}

pub fn response_graph(
    analysis: Rc<RefCell<Option<ProfileAnalysis>>>,
    document: Rc<RefCell<Option<ProfileDocument>>>,
    selected_filter: Rc<Cell<Option<usize>>>,
    overlay: Rc<RefCell<Overlay>>,
) -> DrawingArea {
    let area = DrawingArea::builder()
        .height_request(160)
        .hexpand(true)
        .build();
    // The hover and tone markers are painted separately. Keep the expensive
    // curve layer until its data, palette or geometry changes.
    let cache = RefCell::new(None::<(Overlay, Option<ProfileAnalysis>, _, cairo::Pattern)>);
    area.set_draw_func(move |widget, context, width, height| {
        theme::use_palette_for(widget);
        let width = width as f64;
        let height = height as f64;
        let foreground = widget.color();
        let foreground = (
            foreground.red() as f64,
            foreground.green() as f64,
            foreground.blue() as f64,
        );
        let overlay_state = overlay.borrow();
        let base = if overlay_state.has_curves() {
            CURVE_RANGE_DB
        } else {
            EQ_RANGE_DB
        };
        let shown_range = if let Some(range) = fixed_range() {
            range
        } else if RANGE_HELD.with(Cell::get) {
            range_db()
        } else {
            fitted_range(base, document.borrow().as_ref(), analysis.borrow().as_ref())
        };
        if RANGE_DB.with(|range| range.replace(shown_range)) != shown_range {
            // The band panel sits beside its node, which just moved.
            let widget = widget.downgrade();
            gtk4::glib::idle_add_local_once(move || {
                if let Some(parent) = widget.upgrade().and_then(|widget| widget.parent()) {
                    parent.queue_allocate();
                }
            });
        }
        draw_background(context, width, height, foreground);
        if !overlay_state.hidden {
            let analysis = analysis.borrow();
            let key = (
                width,
                height,
                theme::palette(),
                widget.scale_factor(),
                shown_range,
            );
            let mut cached = cache.borrow_mut();
            if let Some((old, _, _, _)) = cached.as_mut() {
                old.hovered = overlay_state.hovered;
                old.tone = overlay_state.tone;
            }
            if cached
                .as_ref()
                .is_none_or(|(old, a, k, _)| *k != key || old != &*overlay_state || a != &*analysis)
            {
                context.push_group();
                draw_curves(context, &overlay_state, analysis.as_ref(), width, height);
                *cached = context
                    .pop_group()
                    .ok()
                    .map(|pattern| (overlay_state.clone(), analysis.clone(), key, pattern));
            }
            if let Some((_, _, _, pattern)) = cached.as_ref() {
                let _ = context.set_source(pattern);
                let _ = context.paint();
            }
        }

        if let Some(result) = analysis.borrow().as_ref() {
            let stereo = responses_match(&result.left.response, &result.right.response);
            draw_combined(
                context,
                &result.left.response,
                &result.right.response,
                width,
                height,
            );
            if stereo {
                draw_curve(
                    context,
                    &result.left.response,
                    width,
                    height,
                    (
                        theme::palette().ink.0,
                        theme::palette().ink.1,
                        theme::palette().ink.2,
                        0.96,
                    ),
                );
            } else {
                draw_curve(
                    context,
                    &result.left.response,
                    width,
                    height,
                    (
                        theme::palette().blue.0,
                        theme::palette().blue.1,
                        theme::palette().blue.2,
                        0.96,
                    ),
                );
                draw_curve(
                    context,
                    &result.right.response,
                    width,
                    height,
                    (
                        theme::palette().red.0,
                        theme::palette().red.1,
                        theme::palette().red.2,
                        0.96,
                    ),
                );
            }
            let _ = context.save();
            if overlay_state.has_curves() && width < 430.0 {
                context.translate(0.0, 14.0);
            }
            if !overlay_state.no_channel_legend {
                draw_channel_legend(
                    context,
                    width,
                    stereo && overlay_state.measurement_channels.is_none(),
                );
            }
            let _ = context.restore();
        }

        if let Some(profile) = document.borrow().as_ref() {
            draw_filter_points(
                context,
                profile,
                selected_filter.get(),
                overlay_state.hovered,
                width,
                height,
            );
        }
        if let Some(frequency) = overlay_state.tone {
            draw_tone_marker(context, frequency, width, height);
        }
    });
    area
}

/// A dotted grid: faint hairlines at the labelled frequencies and levels,
/// with a dot where they cross, as on an instrument display.
fn draw_background(cr: &cairo::Context, width: f64, height: f64, _foreground: (f64, f64, f64)) {
    let (plot_width, plot_height) = plot_size(width, height);
    theme::label_font(cr, 10.0);

    let frequencies: &[f64] = if plot_width < 640.0 {
        &[20.0, 100.0, 500.0, 1000.0, 5000.0, 20000.0]
    } else {
        &[
            20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 20000.0,
        ]
    };
    let range = range_db();
    let levels = [-range, -range / 2.0, 0.0, range / 2.0, range];
    cr.set_line_width(1.0);
    for frequency in frequencies {
        let x = x_for(*frequency, width).round() + 0.5;
        theme::source(cr, theme::palette().rule, 0.55);
        cr.move_to(x, TOP);
        cr.line_to(x, TOP + plot_height);
        let _ = cr.stroke();

        let label = frequency_label(*frequency);
        let extents = cr.text_extents(label).ok();
        let label_width = extents.map_or(0.0, |value| value.width());
        let label_x = (x - label_width / 2.0).clamp(LEFT, LEFT + plot_width - label_width);
        theme::source(cr, theme::palette().dim, 0.9);
        cr.move_to(label_x, height - 14.0);
        let _ = cr.show_text(label);
    }

    for db in levels {
        let y = y_for(db, height).round() + 0.5;
        if db == 0.0 {
            theme::source(cr, theme::palette().ink, 0.22);
        } else {
            theme::source(cr, theme::palette().rule, 0.55);
        }
        cr.move_to(LEFT, y);
        cr.line_to(LEFT + plot_width, y);
        let _ = cr.stroke();

        let label = if db == 0.0 {
            "0".to_owned()
        } else {
            // Half of an odd range falls between whole decibels.
            let digits = usize::from(db.fract() != 0.0);
            format!("{db:+.digits$}").replace('-', "−")
        };
        let extents = cr.text_extents(&label).ok();
        let label_width = extents.map_or(0.0, |value| value.width());
        theme::source(cr, theme::palette().dim, 0.9);
        cr.move_to(LEFT - label_width - 12.0, y + 3.5);
        let _ = cr.show_text(&label);
    }

    // Dots where the grid crosses, and a finer row of dots between levels.
    for on_level in [true, false] {
        for frequency in frequencies {
            let x = x_for(*frequency, width).round() + 0.5;
            for index in 0..=8 {
                let db = -range + range * index as f64 / 4.0;
                let y = y_for(db, height).round() + 0.5;
                if (index % 2 == 0) != on_level {
                    continue;
                }
                theme::source(cr, theme::palette().ink, if on_level { 0.42 } else { 0.16 });
                cr.new_sub_path();
                cr.arc(
                    x,
                    y,
                    if on_level { 1.3 } else { 0.9 },
                    0.0,
                    std::f64::consts::TAU,
                );
            }
        }
        let _ = cr.fill();
    }

    theme::source(cr, theme::palette().dim, 0.9);
    theme::label_font(cr, 10.0);
    let db_width = cr.text_extents("dB").map_or(10.0, |e| e.width());
    // In the corner, beside the frequencies: the gear is over the numbers.
    cr.move_to(LEFT - db_width - 12.0, height - 14.0);
    let _ = cr.show_text("dB");
}

fn draw_combined(
    cr: &cairo::Context,
    left: &[ResponsePoint],
    right: &[ResponsePoint],
    width: f64,
    height: f64,
) {
    let count = left.len().min(right.len());
    if count == 0 {
        return;
    }
    cr.new_path();
    for index in 0..count {
        let point = &left[index];
        let gain = (point.gain_db + right[index].gain_db) / 2.0;
        let x = x_for(point.frequency, width);
        let y = y_for(gain, height);
        if index == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    let last_x = x_for(left[count - 1].frequency, width);
    let first_x = x_for(left[0].frequency, width);
    let zero = y_for(0.0, height);
    cr.line_to(last_x, zero);
    cr.line_to(first_x, zero);
    cr.close_path();
    theme::source(cr, theme::palette().ink, 0.035);
    let _ = cr.fill();
}

fn draw_curve(
    cr: &cairo::Context,
    points: &[ResponsePoint],
    width: f64,
    height: f64,
    color: (f64, f64, f64, f64),
) {
    cr.new_path();
    cr.set_source_rgba(color.0, color.1, color.2, color.3);
    cr.set_line_width(2.0);
    cr.set_line_join(cairo::LineJoin::Round);
    for (index, point) in points.iter().enumerate() {
        let x = x_for(point.frequency, width);
        let y = y_for(point.gain_db, height);
        if index == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    let _ = cr.stroke();
}

/// Band nodes: hollow rings in their ear's colour, numbered. The selected
/// band is a solid disc with a fine outer ring; the one under the pointer
/// grows a little and gets a faint ring, so it is clear what a press takes.
fn draw_filter_points(
    cr: &cairo::Context,
    profile: &ProfileDocument,
    selected: Option<usize>,
    hovered: Option<usize>,
    width: f64,
    height: f64,
) {
    for (index, filter) in profile.filters.iter().enumerate() {
        if !filter.enabled {
            continue;
        }
        let (x, y) = filter_point_position(filter.frequency, filter.gain_db, width, height);
        let is_selected = selected == Some(index);
        let ear = match filter.channels {
            ChannelSelection::Left => theme::palette().blue,
            ChannelSelection::Right => theme::palette().red,
            ChannelSelection::All => theme::palette().ink,
        };
        let is_hovered = hovered == Some(index) && !is_selected;
        let radius = if is_selected {
            9.5
        } else if is_hovered {
            9.0
        } else {
            8.0
        };
        if is_selected || is_hovered {
            cr.new_sub_path();
            theme::source(cr, ear, if is_selected { 0.55 } else { 0.3 });
            cr.set_line_width(1.0);
            cr.arc(x, y, radius + 4.5, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
        }

        // Start every point as a fresh sub-path. Without this, Cairo joins the
        // previous text position to the next arc with a visible diagonal line.
        cr.new_sub_path();
        cr.arc(x, y, radius, 0.0, std::f64::consts::TAU);
        if is_selected {
            theme::source(cr, ear, 1.0);
            let _ = cr.fill();
        } else {
            theme::source(cr, theme::palette().ground, 0.92);
            let _ = cr.fill_preserve();
            theme::source(cr, ear, 0.95);
            cr.set_line_width(1.4);
            let _ = cr.stroke();
        }

        if is_selected {
            theme::source(cr, theme::palette().ground, 1.0);
        } else {
            theme::source(cr, ear, 0.98);
        }
        theme::strong_font(cr, 10.0);
        let label = (index + 1).to_string();
        let extents = cr.text_extents(&label).ok();
        let (label_width, x_bearing) =
            extents.map_or((0.0, 0.0), |value| (value.width(), value.x_bearing()));
        cr.move_to(x - label_width / 2.0 - x_bearing, y + 3.4);
        let _ = cr.show_text(&label);
    }
}

fn responses_match(left: &[ResponsePoint], right: &[ResponsePoint]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| (left.gain_db - right.gain_db).abs() < 0.01)
}

fn draw_channel_legend(cr: &cairo::Context, width: f64, stereo: bool) {
    theme::label_font(cr, 10.0);
    if stereo {
        theme::source(cr, theme::palette().dim, 0.95);
        cr.move_to(width - RIGHT - 44.0, 18.0);
        let _ = cr.show_text("STEREO");
    } else {
        theme::source(cr, theme::palette().blue, 1.0);
        cr.move_to(width - RIGHT - 62.0, 18.0);
        let _ = cr.show_text("L");
        theme::source(cr, theme::palette().red, 1.0);
        cr.move_to(width - RIGHT - 22.0, 18.0);
        let _ = cr.show_text("R");
    }
}

pub(crate) use massiveeq_core::analysis::response_at as eq_at;

/// Target (range or line), the measurement (a band when placements were
/// added), and the measurement with the current EQ applied. Each is aligned
/// to 0 dB at 630 Hz ± one octave, a common normalisation window, so
/// imported curves line up the way they were published.
fn draw_curves(
    cr: &cairo::Context,
    overlay: &Overlay,
    analysis: Option<&ProfileAnalysis>,
    width: f64,
    height: f64,
) {
    const POINTS: usize = 400;
    static GRID: std::sync::OnceLock<Vec<f64>> = std::sync::OnceLock::new();
    let frequencies = GRID.get_or_init(|| {
        (0..POINTS)
            .map(|index| 20.0 * 1000.0_f64.powf(index as f64 / (POINTS - 1) as f64))
            .collect::<Vec<_>>()
    });
    let trace = |values: &dyn Fn(f64) -> f64, offset: f64, within: (f64, f64)| {
        let mut started = false;
        for frequency in frequencies
            .iter()
            .filter(|frequency| (within.0..=within.1).contains(*frequency))
        {
            let (x, y) = (
                x_for(*frequency, width),
                y_for(values(*frequency) - offset, height),
            );
            if started {
                cr.line_to(x, y);
            } else {
                cr.move_to(x, y);
                started = true;
            }
        }
    };
    let everywhere = (0.0, f64::INFINITY);
    let stroke_at =
        |values: &dyn Fn(f64) -> f64, offset: f64, rgba: (f64, f64, f64, f64), line: f64| {
            trace(values, offset, everywhere);
            cr.set_source_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
            cr.set_line_width(line);
            let _ = cr.stroke();
        };
    let stroke = |values: &dyn Fn(f64) -> f64, rgba, line| {
        stroke_at(values, alignment_level(values), rgba, line)
    };
    let band = |points: &[CurvePoint], offset: f64, rgba: (f64, f64, f64, f64)| {
        trace(
            &|frequency| curve_at(points, frequency).1,
            offset,
            everywhere,
        );
        for frequency in frequencies.iter().rev() {
            let (low, _) = curve_at(points, *frequency);
            cr.line_to(x_for(*frequency, width), y_for(low - offset, height));
        }
        cr.close_path();
        cr.set_source_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
        let _ = cr.fill();
    };

    let bounds = overlay.target.as_deref().filter(|target| is_range(target));
    if let Some(target) = &overlay.target {
        let center = |frequency: f64| {
            let (low, high) = curve_at(target, frequency);
            (low + high) / 2.0
        };
        if bounds.is_some() {
            // A range: a faint body with fine dotted edges.
            let offset = alignment_level(&center);
            band(
                target,
                offset,
                (
                    theme::palette().ink.0,
                    theme::palette().ink.1,
                    theme::palette().ink.2,
                    0.045,
                ),
            );
            cr.set_dash(&[1.0, 3.0], 0.0);
            cr.set_line_cap(cairo::LineCap::Round);
            stroke_at(
                &|f| curve_at(target, f).0,
                offset,
                (
                    theme::palette().ink.0,
                    theme::palette().ink.1,
                    theme::palette().ink.2,
                    0.5,
                ),
                1.1,
            );
            stroke_at(
                &|f| curve_at(target, f).1,
                offset,
                (
                    theme::palette().ink.0,
                    theme::palette().ink.1,
                    theme::palette().ink.2,
                    0.5,
                ),
                1.1,
            );
            cr.set_line_cap(cairo::LineCap::Butt);
        } else {
            cr.set_dash(&[6.0, 4.0], 0.0);
            stroke(
                &center,
                (
                    theme::palette().ink.0,
                    theme::palette().ink.1,
                    theme::palette().ink.2,
                    0.55,
                ),
                1.2,
            );
        }
        cr.set_dash(&[], 0.0);
    }

    if let Some(measurement) = &overlay.measurement {
        let raw = |frequency: f64| curve_at(measurement, frequency).0;
        if let Some(field) = &overlay.field {
            let offset = alignment_level(&raw);
            band(
                &field.outer,
                offset,
                (
                    theme::palette().dim.0,
                    theme::palette().dim.1,
                    theme::palette().dim.2,
                    0.10,
                ),
            );
            band(
                &field.inner,
                offset,
                (
                    theme::palette().dim.0,
                    theme::palette().dim.1,
                    theme::palette().dim.2,
                    0.16,
                ),
            );
        }
        if let Some(channels) = &overlay.measurement_channels {
            let offset = alignment_level(&raw);
            stroke_at(
                &|f| curve_at(&channels.left, f).0,
                offset,
                (
                    theme::palette().blue.0,
                    theme::palette().blue.1,
                    theme::palette().blue.2,
                    0.45,
                ),
                1.2,
            );
            stroke_at(
                &|f| curve_at(&channels.right, f).0,
                offset,
                (
                    theme::palette().red.0,
                    theme::palette().red.1,
                    theme::palette().red.2,
                    0.45,
                ),
                1.2,
            );
        } else {
            stroke(
                &raw,
                (
                    theme::palette().dim.0,
                    theme::palette().dim.1,
                    theme::palette().dim.2,
                    0.85,
                ),
                1.2,
            );
        }
        if let Some(analysis) = analysis {
            let ears = if overlay.measurement_channels.is_none()
                && responses_match(&analysis.left.response, &analysis.right.response)
            {
                vec![(
                    "",
                    &analysis.left.response,
                    (
                        theme::palette().green.0,
                        theme::palette().green.1,
                        theme::palette().green.2,
                        0.95,
                    ),
                )]
            } else {
                vec![
                    (
                        "L ",
                        &analysis.left.response,
                        (
                            theme::palette().blue.0,
                            theme::palette().blue.1,
                            theme::palette().blue.2,
                            0.95,
                        ),
                    ),
                    (
                        "R ",
                        &analysis.right.response,
                        (
                            theme::palette().red.0,
                            theme::palette().red.1,
                            theme::palette().red.2,
                            0.95,
                        ),
                    ),
                ]
            };
            let common_offset = overlay.measurement_channels.as_ref().map(|channels| {
                alignment_level(&|f| {
                    (curve_at(&channels.left, f).0
                        + eq_at(&analysis.left.response, f)
                        + curve_at(&channels.right, f).0
                        + eq_at(&analysis.right.response, f))
                        / 2.0
                })
            });
            for (ear, response, color) in ears {
                let source = overlay
                    .measurement_channels
                    .as_ref()
                    .map(|channels| {
                        if ear == "L " {
                            channels.left.as_slice()
                        } else {
                            channels.right.as_slice()
                        }
                    })
                    .unwrap_or(measurement);
                let corrected =
                    |frequency: f64| curve_at(source, frequency).0 + eq_at(response, frequency);
                let offset = common_offset.unwrap_or_else(|| alignment_level(&corrected));
                stroke_at(&corrected, offset, color, 2.0);
            }
        }
    }

    // Legend, above the plot on the left: a short line, then its name.
    theme::label_font(cr, if width < 330.0 { 9.5 } else { 10.0 });
    let mut x = (if width < 330.0 { LEFT } else { LEFT + 8.0 }).max(overlay.legend_left + 16.0);
    let mut key = |label: &str, rgb: theme::Rgb, dotted: bool| {
        theme::source(cr, rgb, 0.95);
        cr.set_line_width(if dotted { 1.4 } else { 2.0 });
        if dotted {
            cr.set_dash(&[1.0, 3.0], 0.0);
            cr.set_line_cap(cairo::LineCap::Round);
        }
        cr.move_to(x, LEGEND_ROW);
        cr.line_to(x + 14.0, LEGEND_ROW);
        let _ = cr.stroke();
        cr.set_dash(&[], 0.0);
        cr.set_line_cap(cairo::LineCap::Butt);
        theme::source(cr, theme::palette().dim, 1.0);
        cr.move_to(x + 20.0, LEGEND_ROW + 3.5);
        let _ = cr.show_text(label);
        x += 34.0
            + cr.text_extents(label)
                .map(|extents| extents.width())
                .unwrap_or(60.0);
    };
    if overlay.measurement.is_some() {
        match &overlay.field {
            Some(field) => key(
                &format!("MEASURED ×{}", field.count),
                theme::palette().dim,
                false,
            ),
            None => key(
                if overlay.measurement_channels.is_some() {
                    "MEASURED L/R"
                } else {
                    "MEASURED"
                },
                theme::palette().dim,
                false,
            ),
        }
        key("PREDICTED", theme::palette().green, false);
    }
    if overlay.target.is_some() {
        key(
            if bounds.is_some() {
                "TARGET RANGE"
            } else {
                "TARGET"
            },
            theme::palette().ink,
            bounds.is_some(),
        );
    }
}

/// The test tone: a red playhead with its frequency.
fn draw_tone_marker(cr: &cairo::Context, frequency: f64, width: f64, height: f64) {
    let x = x_for(frequency, width).round() + 0.5;
    theme::source(cr, theme::palette().red, 0.95);
    cr.set_line_width(1.0);
    cr.move_to(x, TOP);
    cr.line_to(x, height - BOTTOM);
    let _ = cr.stroke();
    cr.new_sub_path();
    cr.arc(x, TOP, 3.0, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();
    theme::label_font(cr, 10.0);
    let label = if frequency >= 1000.0 {
        format!("TONE {:.2} kHz", frequency / 1000.0)
    } else {
        format!("TONE {frequency:.0} Hz")
    };
    let text_width = cr
        .text_extents(&label)
        .map(|extents| extents.width())
        .unwrap_or(60.0);
    let left = (x + 8.0).min(width - RIGHT - text_width);
    cr.move_to(left, TOP + 14.0);
    let _ = cr.show_text(&label);
}

/// The enabled band a press at `x`, `y` would pick up: the nearest one
/// within reach.
pub fn band_at(
    profile: &ProfileDocument,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Option<usize> {
    profile
        .filters
        .iter()
        .enumerate()
        .filter(|(_, filter)| filter.enabled)
        .map(|(index, filter)| {
            let (px, py) = filter_point_position(filter.frequency, filter.gain_db, width, height);
            (index, ((px - x).powi(2) + (py - y).powi(2)).sqrt())
        })
        .filter(|(_, distance)| *distance <= BAND_REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

/// How far from a band's node a press still picks it up.
pub const BAND_REACH: f64 = 34.0;

pub fn point_position(frequency: f64, gain: f64, width: f64, height: f64) -> (f64, f64) {
    (x_for(frequency, width), y_for(gain, height))
}

pub fn filter_point_position(
    frequency: f64,
    filter_gain: f64,
    width: f64,
    height: f64,
) -> (f64, f64) {
    point_position(frequency, filter_gain, width, height)
}

pub fn gain_after_drag(start_gain: f64, delta_y: f64, height: f64) -> f64 {
    let (_, plot_height) = plot_size(1.0 + LEFT + RIGHT, height);
    // A range past the gain knob's shows more but doesn't allow more, and a
    // band waiting past the edge of a fixed range keeps its gain.
    let limit = range_db().min(GAIN_LIMIT_DB).max(start_gain.abs());
    (start_gain - delta_y / plot_height * (2.0 * range_db())).clamp(-limit, limit)
}

pub fn values_at_position(x: f64, y: f64, width: f64, height: f64) -> Option<(f64, f64)> {
    let (plot_width, plot_height) = plot_size(width, height);
    if x < LEFT || x > LEFT + plot_width || y < TOP || y > TOP + plot_height {
        return None;
    }
    let frequency_position = ((x - LEFT) / plot_width).clamp(0.0, 1.0);
    let frequency = MIN_FREQUENCY * (MAX_FREQUENCY / MIN_FREQUENCY).powf(frequency_position);
    let gain_position = ((y - TOP) / plot_height).clamp(0.0, 1.0);
    let gain = range_db() - gain_position * (2.0 * range_db());
    Some((frequency, gain))
}

/// Arrow keys on the selected band: Up/Down for gain in 0.1 dB (Shift: 1 dB),
/// Left/Right for frequency, Shift+Left/Right for Q. `repeat` scales a held
/// key's step so holding it goes faster.
pub fn nudge_filter(filter: &mut Filter, direction: NudgeDirection, shifted: bool, repeat: f64) {
    match direction {
        NudgeDirection::Up | NudgeDirection::Down => {
            let sign = if direction == NudgeDirection::Up {
                1.0
            } else {
                -1.0
            };
            let step = if shifted { 1.0 } else { 0.1 };
            // Never pull an imported gain beyond the knob's range back in.
            let limit = GAIN_LIMIT_DB.max(filter.gain_db.abs());
            let gain = filter.gain_db + sign * step * repeat;
            // Land on the step grid so 0.1 dB steps read cleanly.
            filter.gain_db = ((gain / step).round() * step).clamp(-limit, limit);
        }
        NudgeDirection::Left | NudgeDirection::Right => {
            let sign = if direction == NudgeDirection::Right {
                1.0
            } else {
                -1.0
            };
            if shifted {
                filter.set_q((filter.q * Q_STEP_FACTOR.powf(sign * repeat)).clamp(0.01, 1_000.0));
            } else {
                filter.frequency = (filter.frequency
                    * 2.0_f64.powf(sign * FINE_FREQUENCY_OCTAVES * repeat))
                .clamp(MIN_FREQUENCY, MAX_FREQUENCY);
            }
        }
    }
}

fn plot_size(width: f64, height: f64) -> (f64, f64) {
    (
        (width - LEFT - RIGHT).max(1.0),
        (height - TOP - BOTTOM).max(1.0),
    )
}

fn x_for(frequency: f64, width: f64) -> f64 {
    let (plot_width, _) = plot_size(width, 1.0 + TOP + BOTTOM);
    LEFT + ((frequency / 20.0).ln() / (20000.0_f64 / 20.0).ln()).clamp(0.0, 1.0) * plot_width
}

fn y_for(db: f64, height: f64) -> f64 {
    let (_, plot_height) = plot_size(1.0 + LEFT + RIGHT, height);
    TOP + plot_height
        * (1.0 - ((db.clamp(-range_db(), range_db()) + range_db()) / (2.0 * range_db())))
}

fn frequency_label(frequency: f64) -> &'static str {
    match frequency as u32 {
        20 => "20 Hz",
        50 => "50",
        100 => "100",
        200 => "200",
        500 => "500",
        1000 => "1k",
        2000 => "2k",
        5000 => "5k",
        10000 => "10k",
        _ => "20 kHz",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_handle_is_independent_of_output_preamp() {
        assert_eq!(
            filter_point_position(1_000.0, 9.0, 1_000.0, 500.0),
            point_position(1_000.0, 9.0, 1_000.0, 500.0)
        );
    }

    #[test]
    fn display_and_drag_use_the_ten_db_range() {
        let height = 500.0;
        let (_, plot_height) = plot_size(1.0 + LEFT + RIGHT, height);
        assert_eq!(point_position(1_000.0, 10.0, 1_000.0, height).1, TOP);
        assert_eq!(
            point_position(1_000.0, -10.0, 1_000.0, height).1,
            TOP + plot_height
        );
        assert_eq!(gain_after_drag(0.0, -plot_height / 2.0, height), 10.0);
        assert_eq!(gain_after_drag(0.0, plot_height / 2.0, height), -10.0);
    }

    #[test]
    fn a_wide_range_does_not_drag_past_the_gain_knob() {
        let height = 500.0;
        let (_, plot_height) = plot_size(1.0 + LEFT + RIGHT, height);
        RANGE_DB.with(|range| range.set(40.0));
        let dragged = gain_after_drag(0.0, -plot_height / 2.0, height);
        let imported = gain_after_drag(30.0, -plot_height / 2.0, height);
        RANGE_DB.with(|range| range.set(EQ_RANGE_DB));
        assert_eq!(dragged, GAIN_LIMIT_DB);
        assert_eq!(imported, 30.0);
    }

    #[test]
    fn a_band_past_a_fixed_range_keeps_its_gain() {
        let height = 500.0;
        let (_, plot_height) = plot_size(1.0 + LEFT + RIGHT, height);
        RANGE_DB.with(|range| range.set(6.0));
        let sideways = gain_after_drag(10.0, 0.0, height);
        let down = gain_after_drag(10.0, plot_height / 4.0, height);
        let within = gain_after_drag(0.0, -plot_height, height);
        RANGE_DB.with(|range| range.set(EQ_RANGE_DB));
        assert_eq!(sideways, 10.0);
        assert_eq!(down, 7.0);
        assert_eq!(within, 6.0);
    }

    #[test]
    fn a_fixed_range_stays_within_its_limits() {
        fix_range(Some(500.0));
        assert_eq!(fixed_range(), Some(60.0));
        fix_range(Some(0.0));
        assert_eq!(fixed_range(), Some(3.0));
        fix_range(None);
        assert_eq!(fixed_range(), None);
    }

    #[test]
    fn the_range_widens_only_when_the_eq_needs_it() {
        let range = |text: &str, base: f64| {
            let document = massiveeq_core::parse_text("t", text);
            let analysis = massiveeq_core::analyze_profile(&document, 48_000.0, 0.0);
            fitted_range(base, Some(&document), Some(&analysis))
        };
        let peak = |gain: f64| format!("Filter: ON PK Fc 1000 Hz Gain {gain} dB Q 1\n");
        assert_eq!(range("", EQ_RANGE_DB), 10.0);
        assert_eq!(range(&peak(9.9), EQ_RANGE_DB), 10.0);
        // A band dragged to the edge gets room to go on.
        assert_eq!(range(&peak(10.0), EQ_RANGE_DB), 20.0);
        assert_eq!(range(&peak(-15.0), EQ_RANGE_DB), 20.0);
        assert_eq!(range(&peak(24.0), EQ_RANGE_DB), 30.0);
        assert_eq!(range(&peak(5.0), CURVE_RANGE_DB), 20.0);
        assert_eq!(range(&peak(24.0), CURVE_RANGE_DB), 30.0);
        // Bands that add up past the edge count too.
        assert_eq!(range(&peak(7.0).repeat(2), EQ_RANGE_DB), 20.0);
        // A high-pass falls away without limit and doesn't flatten the rest.
        assert_eq!(range("Filter: ON HPQ Fc 100 Hz Q 0.7\n", EQ_RANGE_DB), 10.0);
    }

    #[test]
    fn graph_coordinates_round_trip_to_frequency_and_gain() {
        let width = 1_000.0;
        let height = 500.0;
        for (frequency, gain) in [(20.0, 10.0), (632.455_532, 0.0), (20_000.0, -10.0)] {
            let (x, y) = point_position(frequency, gain, width, height);
            let (actual_frequency, actual_gain) =
                values_at_position(x, y, width, height).expect("point should be inside graph");
            assert!((actual_frequency - frequency).abs() < 0.001);
            assert!((actual_gain - gain).abs() < 0.001);
        }
        assert!(values_at_position(0.0, 0.0, width, height).is_none());
    }

    #[test]
    fn keyboard_nudges_gain_frequency_and_q() {
        let mut filter = Filter {
            enabled: true,
            kind: massiveeq_core::FilterKind::Peaking,
            frequency: 1_000.0,
            gain_db: 0.0,
            q: 1.0,
            bandwidth: None,
            channels: ChannelSelection::All,
        };

        nudge_filter(&mut filter, NudgeDirection::Up, false, 1.0);
        assert!((filter.gain_db - 0.1).abs() < 1e-9);
        nudge_filter(&mut filter, NudgeDirection::Up, true, 1.0);
        assert!((filter.gain_db - 1.0).abs() < 1e-9, "{}", filter.gain_db);
        nudge_filter(&mut filter, NudgeDirection::Down, false, 1.0);
        assert!((filter.gain_db - 0.9).abs() < 1e-9);
        // Held keys take bigger steps, still on the 0.1 dB grid.
        nudge_filter(&mut filter, NudgeDirection::Up, false, 5.0);
        assert!((filter.gain_db - 1.4).abs() < 1e-9);
        for _ in 0..40 {
            nudge_filter(&mut filter, NudgeDirection::Up, true, 1.0);
        }
        assert_eq!(filter.gain_db, GAIN_LIMIT_DB);

        nudge_filter(&mut filter, NudgeDirection::Right, false, 1.0);
        assert!(filter.frequency > 1_000.0 && filter.frequency < 1_020.0);
        nudge_filter(&mut filter, NudgeDirection::Left, false, 1.0);
        assert!((filter.frequency - 1_000.0).abs() < 1e-6);
        assert_eq!(filter.q, 1.0, "plain arrows leave Q alone");

        nudge_filter(&mut filter, NudgeDirection::Right, true, 1.0);
        assert!((filter.q - 1.1).abs() < 1e-9);
        nudge_filter(&mut filter, NudgeDirection::Left, true, 1.0);
        assert!((filter.q - 1.0).abs() < 1e-9);
        assert!(
            (filter.frequency - 1_000.0).abs() < 1e-6,
            "Shift+Left/Right leave frequency alone"
        );
    }
}
