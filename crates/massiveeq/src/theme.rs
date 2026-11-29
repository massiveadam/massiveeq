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

/// Pango markup for a small caption before a value, as in "RATE 48.0 kHz".
pub fn caption(text: &str) -> String {
    format!("<span size='88%' foreground='#8a8a90'>{text}</span>")
}
