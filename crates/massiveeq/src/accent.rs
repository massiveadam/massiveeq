//! The interface accent color: the desktop's accent when it shares one, a
//! preset, or a custom color. The choice is kept in
//! `~/.config/massiveeq/appearance.json`; the CSS and every drawn accent
//! (EQ curve, knobs, tone marker, readouts) follow it.
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::{Cell, RefCell};

/// MassiveEQ's original orange, used when the desktop has no accent color.
pub const CLASSIC: Rgb = Rgb(1.0, 0x7a as f64 / 255.0, 0x1a as f64 / 255.0);

/// The choices offered in the menu: libadwaita's accent palette plus the
/// original orange.
const PRESETS: &[(&str, &str)] = &[
    ("Orange", "#ff7a1a"),
    ("Blue", "#3584e4"),
    ("Teal", "#2190a4"),
    ("Green", "#3a944a"),
    ("Yellow", "#c88800"),
    ("Red", "#e62d42"),
    ("Pink", "#d56199"),
    ("Purple", "#9141ac"),
    ("Slate", "#6f8396"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb(pub f64, pub f64, pub f64);

impl Rgb {
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.trim().strip_prefix('#')?;
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Self(
            f64::from(byte(0)?) / 255.0,
            f64::from(byte(2)?) / 255.0,
            f64::from(byte(4)?) / 255.0,
        ))
    }

    pub fn hex(self) -> String {
        let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!(
            "#{:02x}{:02x}{:02x}",
            byte(self.0),
            byte(self.1),
            byte(self.2)
        )
    }

    fn mix(self, other: Self, amount: f64) -> Self {
        let lerp = |a: f64, b: f64| a + (b - a) * amount;
        Self(
            lerp(self.0, other.0),
            lerp(self.1, other.1),
            lerp(self.2, other.2),
        )
    }

    fn luminance(self) -> f64 {
        let linear = |c: f64| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(self.0) + 0.7152 * linear(self.1) + 0.0722 * linear(self.2)
    }

    /// The lighter tone used for accent text on the dark interface.
    pub fn text(self) -> Self {
        self.mix(Self(1.0, 1.0, 1.0), 0.12)
    }

    /// Text drawn on an accent background: dark or light, whichever reads better.
    pub fn on_accent(self) -> Self {
        let dark = Self(0.0, 0.0, 0.0).mix(self, 0.1);
        let light = Self(1.0, 1.0, 1.0);
        let contrast = |a: f64, b: f64| (a.max(b) + 0.05) / (a.min(b) + 0.05);
        let l = self.luminance();
        if contrast(l, dark.luminance()) >= contrast(l, light.luminance()) {
            dark
        } else {
            light
        }
    }

    pub fn rgba(self, alpha: f64) -> (f64, f64, f64, f64) {
        (self.0, self.1, self.2, alpha)
    }
}

thread_local! {
    static CURRENT: Cell<Rgb> = const { Cell::new(CLASSIC) };
    static CHOICE: RefCell<String> = RefCell::new(load_choice());
    static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
}

/// The accent color in effect.
pub fn current() -> Rgb {
    CURRENT.with(Cell::get)
}

/// The accent as `#rrggbb`, for Pango markup.
pub fn hex() -> String {
    current().hex()
}

fn settings_path() -> Option<std::path::PathBuf> {
    Some(gtk::glib::user_config_dir().join("massiveeq/appearance.json"))
}

/// "system", or a `#rrggbb` color.
fn load_choice() -> String {
    settings_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("accent")?.as_str().map(str::to_owned))
        .filter(|choice| choice == "system" || Rgb::parse(choice).is_some())
        .unwrap_or_else(|| "system".to_owned())
}

fn save_choice(choice: &str) {
    let Some(path) = settings_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::json!({ "accent": choice }).to_string();
    let temporary = path.with_extension("json.tmp");
    if std::fs::write(&temporary, text).is_ok() {
        let _ = std::fs::rename(&temporary, &path);
    }
}

/// The desktop's accent color, when it shares one through the settings portal.
fn system_accent() -> Option<Rgb> {
    let manager = adw::StyleManager::default();
    manager.is_system_supports_accent_colors().then(|| {
        let rgba = manager.accent_color_rgba();
        Rgb(
            f64::from(rgba.red()),
            f64::from(rgba.green()),
            f64::from(rgba.blue()),
        )
    })
}

fn resolve(choice: &str) -> Rgb {
    if choice == "system" {
        system_accent().unwrap_or(CLASSIC)
    } else {
        Rgb::parse(choice).unwrap_or(CLASSIC)
    }
}

fn css(accent: Rgb) -> String {
    format!(
        "@define-color accent_bg_color {};\n\
         @define-color accent_color {};\n\
         @define-color accent_fg_color {};\n",
        accent.hex(),
        accent.text().hex(),
        accent.on_accent().hex(),
    )
}

/// Apply the saved choice and follow the desktop's accent when it changes.
/// Call once, after the application's main stylesheet is installed.
pub fn install() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
    );
    PROVIDER.with(|slot| *slot.borrow_mut() = Some(provider));
    let manager = adw::StyleManager::default();
    manager.connect_accent_color_notify(|_| refresh());
    manager.connect_system_supports_accent_colors_notify(|_| refresh());
    refresh();
}

fn refresh() {
    let accent = CHOICE.with(|choice| resolve(&choice.borrow()));
    let previous = CURRENT.with(|current| current.replace(accent));
    PROVIDER.with(|slot| {
        if let Some(provider) = slot.borrow().as_ref() {
            provider.load_from_string(&css(accent));
        }
    });
    // Drawn widgets cache their output; redraw every one.
    let (from, to) = (previous.hex(), accent.hex());
    for window in gtk::Window::list_toplevels() {
        redraw(&window, &from, &to);
    }
}

/// Redraw a widget tree, and recolor readouts whose markup carries the
/// previous accent, so nothing waits for its next update to change color.
fn redraw(widget: &gtk::Widget, from: &str, to: &str) {
    widget.queue_draw();
    if from != to
        && let Some(label) = widget.downcast_ref::<gtk::Label>()
        && label.uses_markup()
    {
        let markup = label.label();
        if markup.contains(from) {
            label.set_markup(&markup.replace(from, to));
        }
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        redraw(&next, from, to);
        child = next.next_sibling();
    }
}

fn choose(choice: String) {
    save_choice(&choice);
    CHOICE.with(|current| *current.borrow_mut() = choice);
    refresh();
}

/// The MASSIVE/EQ wordmark as a menu button that holds the accent choice.
pub fn brand_menu() -> gtk::MenuButton {
    let label = gtk::Label::new(Some("MASSIVE/EQ"));
    label.add_css_class("brand");
    let menu = gtk::MenuButton::new();
    menu.set_child(Some(&label));
    menu.add_css_class("brand-menu");
    menu.set_valign(gtk::Align::Center);
    menu.set_tooltip_text(Some("Appearance"));
    menu.update_property(&[gtk::accessible::Property::Label("Appearance")]);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_top(8);
    content.set_margin_bottom(8);
    content.set_margin_start(8);
    content.set_margin_end(8);
    let title = gtk::Label::new(Some("ACCENT COLOR"));
    title.add_css_class("panel-title");
    title.set_xalign(0.0);
    content.append(&title);

    let system = gtk::CheckButton::with_label("Match desktop");
    system.set_tooltip_text(Some(
        "Use the accent color your desktop shares (GNOME, KDE Plasma, and others \
         through the settings portal). Falls back to orange when there is none.",
    ));
    content.append(&system);

    let grid = gtk::FlowBox::new();
    grid.set_selection_mode(gtk::SelectionMode::None);
    grid.set_max_children_per_line(5);
    grid.set_min_children_per_line(5);
    grid.set_column_spacing(6);
    grid.set_row_spacing(6);
    let swatches: Vec<(gtk::ToggleButton, String)> = PRESETS
        .iter()
        .map(|(name, color)| {
            let swatch = gtk::ToggleButton::new();
            swatch.add_css_class("accent-swatch");
            swatch.set_tooltip_text(Some(name));
            swatch.update_property(&[gtk::accessible::Property::Label(&format!("{name} accent"))]);
            let area = gtk::DrawingArea::new();
            area.set_content_width(18);
            area.set_content_height(18);
            let rgb = Rgb::parse(color).unwrap_or(CLASSIC);
            area.set_draw_func(move |_, cr, width, height| {
                let radius = f64::from(width.min(height)) / 2.0;
                cr.arc(
                    f64::from(width) / 2.0,
                    f64::from(height) / 2.0,
                    radius,
                    0.0,
                    std::f64::consts::TAU,
                );
                cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
                let _ = cr.fill();
            });
            swatch.set_child(Some(&area));
            grid.insert(&swatch, -1);
            (swatch, (*color).to_owned())
        })
        .collect();
    content.append(&grid);

    let custom = gtk::Button::with_label("Custom…");
    content.append(&custom);
    let status = gtk::Label::new(None);
    status.add_css_class("level-code");
    status.set_xalign(0.0);
    status.set_wrap(true);
    status.set_max_width_chars(28);
    content.append(&status);

    let popover = gtk::Popover::new();
    popover.set_child(Some(&content));
    menu.set_popover(Some(&popover));

    // Reflect the saved choice whenever the menu opens; `syncing` keeps that
    // from being read back as a new choice.
    let syncing = std::rc::Rc::new(Cell::new(false));
    let sync = {
        let system = system.clone();
        let swatches = swatches.clone();
        let status = status.clone();
        let syncing = syncing.clone();
        move || {
            syncing.set(true);
            let choice = CHOICE.with(|choice| choice.borrow().clone());
            system.set_active(choice == "system");
            for (swatch, color) in &swatches {
                swatch.set_active(color.eq_ignore_ascii_case(&choice));
            }
            status.set_text(&if choice == "system" {
                match system_accent() {
                    Some(color) => format!("Desktop accent {}", color.hex()),
                    None => "Your desktop shares no accent color; using orange.".to_owned(),
                }
            } else {
                choice.clone()
            });
            syncing.set(false);
        }
    };
    popover.connect_show({
        let sync = sync.clone();
        move |_| sync()
    });
    system.connect_toggled({
        let sync = sync.clone();
        let syncing = syncing.clone();
        move |button| {
            if syncing.get() {
                return;
            }
            if button.is_active() {
                choose("system".to_owned());
            } else {
                choose(current().hex());
            }
            sync();
        }
    });
    for (swatch, color) in &swatches {
        let color = color.clone();
        let sync = sync.clone();
        let syncing = syncing.clone();
        swatch.connect_toggled(move |_| {
            if syncing.get() {
                return;
            }
            choose(color.clone());
            sync();
        });
    }
    custom.connect_clicked({
        let popover = popover.clone();
        let menu = menu.clone();
        move |_| {
            popover.popdown();
            let dialog = gtk::ColorDialog::new();
            dialog.set_title("Accent color");
            dialog.set_with_alpha(false);
            let window = menu.root().and_downcast::<gtk::Window>();
            let start = current();
            let initial = gtk::gdk::RGBA::new(start.0 as f32, start.1 as f32, start.2 as f32, 1.0);
            dialog.choose_rgba(
                window.as_ref(),
                Some(&initial),
                gtk::gio::Cancellable::NONE,
                |result| {
                    if let Ok(rgba) = result {
                        choose(
                            Rgb(
                                f64::from(rgba.red()),
                                f64::from(rgba.green()),
                                f64::from(rgba.blue()),
                            )
                            .hex(),
                        );
                    }
                },
            );
        }
    });
    menu
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_prints_hex() {
        assert_eq!(Rgb::parse("#ff7a1a"), Some(CLASSIC));
        assert_eq!(CLASSIC.hex(), "#ff7a1a");
        assert_eq!(Rgb::parse("ff7a1a"), None);
        assert_eq!(Rgb::parse("#ff7a1"), None);
        assert_eq!(Rgb::parse("#gg7a1a"), None);
    }

    #[test]
    fn text_on_accent_stays_readable() {
        // The original orange keeps its dark text.
        assert!(CLASSIC.on_accent().luminance() < 0.05);
        // A dark accent gets light text.
        assert_eq!(Rgb(0.1, 0.1, 0.4).on_accent(), Rgb(1.0, 1.0, 1.0));
    }
}
