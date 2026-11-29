//! The display palette and type, shared by the stylesheet and everything
//! drawn with Cairo. A black instrument display with four signal colours:
//! blue, green, white and red, each kept to one meaning wherever it appears.
//! The accent (see `accent.rs`) is separate: it marks interface state, such
//! as what is on or selected.
use gtk4::cairo;

pub type Rgb = (f64, f64, f64);

const fn hex(value: u32) -> Rgb {
    (
        ((value >> 16) & 0xff) as f64 / 255.0,
        ((value >> 8) & 0xff) as f64 / 255.0,
        (value & 0xff) as f64 / 255.0,
    )
}

/// Primary marks: the EQ response, values, the band being edited.
pub const WHITE: Rgb = hex(0xf2f2ee);
/// Left ear, frequency, the low end.
pub const BLUE: Rgb = hex(0x6f82ff);
/// What you hear: the corrected measurement, gain, levels that are fine.
pub const GREEN: Rgb = hex(0x35e08f);
/// Right ear, Q, the test tone, anything that needs attention.
pub const RED: Rgb = hex(0xff4f5e);
/// Secondary text and reference curves.
pub const DIM: Rgb = hex(0x8a8a90);
/// Hairlines and the grid.
pub const RULE: Rgb = hex(0x2a2a2f);

/// The colours one surface draws with. The Output view is a black
/// display; the Input view is the same instrument printed on paper, so the
/// two can never be mistaken for each other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub ink: Rgb,
    pub ground: Rgb,
    pub blue: Rgb,
    pub green: Rgb,
    pub red: Rgb,
    pub dim: Rgb,
    pub rule: Rgb,
}

pub const DISPLAY: Palette = Palette {
    ink: WHITE,
    ground: hex(0x000000),
    blue: BLUE,
    green: GREEN,
    red: RED,
    dim: DIM,
    rule: RULE,
};

/// Ink on off-white, with deeper signal colours that hold their contrast.
pub const PAPER: Palette = Palette {
    ink: hex(0x0b0b0c),
    ground: hex(0xefeee9),
    blue: hex(0x2f45d8),
    green: hex(0x0a9a5a),
    red: hex(0xdd2a3c),
    dim: hex(0x6a6a70),
    rule: hex(0xd3d2cc),
};

thread_local! {
    static ACTIVE: std::cell::Cell<Palette> = const { std::cell::Cell::new(DISPLAY) };
}

/// The palette the current drawing uses.
pub fn palette() -> Palette {
    ACTIVE.with(std::cell::Cell::get)
}

/// Pick the palette for a widget about to draw: paper inside a `.paper`
/// view, the display everywhere else.
pub fn use_palette_for(widget: &impl gtk4::prelude::IsA<gtk4::Widget>) {
    use gtk4::prelude::*;
    let mut node = Some(widget.as_ref().clone());
    let mut paper = false;
    while let Some(current) = node {
        if current.has_css_class("paper") {
            paper = true;
            break;
        }
        node = current.parent();
    }
    ACTIVE.with(|active| active.set(if paper { PAPER } else { DISPLAY }));
}

/// A display colour as the active palette draws it: the paper view uses
/// deeper versions of the same signal colours.
pub fn adapt(color: Rgb) -> Rgb {
    let active = palette();
    match color {
        c if c == DISPLAY.blue => active.blue,
        c if c == DISPLAY.green => active.green,
        c if c == DISPLAY.red => active.red,
        c if c == DISPLAY.ink => active.ink,
        c => c,
    }
}

pub fn source(cr: &cairo::Context, color: Rgb, alpha: f64) {
    cr.set_source_rgba(color.0, color.1, color.2, alpha);
}

/// Labels on the display: small, medium weight. Cairo's simple font API
/// knows only regular and bold, so weights are picked by family name.
pub fn label_font(cr: &cairo::Context, size: f64) {
    cr.select_font_face(
        "Inter Medium",
        cairo::FontSlant::Normal,
        cairo::FontWeight::Normal,
    );
    cr.set_font_size(size);
}

/// Emphasised labels, such as band numbers.
pub fn strong_font(cr: &cairo::Context, size: f64) {
    cr.select_font_face(
        "Inter SemiBold",
        cairo::FontSlant::Normal,
        cairo::FontWeight::Normal,
    );
    cr.set_font_size(size);
}

/// Pango markup for a value in one of the signal colours.
pub fn span(color: Rgb, text: &str) -> String {
    let byte = |v: f64| (v * 255.0).round() as u8;
    format!(
        "<span foreground='#{:02x}{:02x}{:02x}'>{text}</span>",
        byte(color.0),
        byte(color.1),
        byte(color.2)
    )
}

/// Pango markup for a small caption before a value, as in "RATE 48.0 kHz",
/// on the Output display.
pub fn caption(text: &str) -> String {
    caption_in(DISPLAY, text)
}

/// A caption in a given palette's secondary colour, so it keeps its contrast
/// on the paper view too.
pub fn caption_in(palette: Palette, text: &str) -> String {
    let byte = |v: f64| (v * 255.0).round() as u8;
    format!(
        "<span size='88%' foreground='#{:02x}{:02x}{:02x}'>{text}</span>",
        byte(palette.dim.0),
        byte(palette.dim.1),
        byte(palette.dim.2)
    )
}
