//! The interface accent color: the desktop's accent when it shares one, a
//! preset, or a custom color. The choice is kept in
//! `~/.config/massiveeq/appearance.json`; the CSS and every drawn accent
//! (EQ curve, knobs, tone marker, readouts) follow it.
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::{Cell, RefCell};

/// The display's green, used when the desktop has no accent color.
pub const DEFAULT: Rgb = Rgb(
    crate::theme::GREEN.0,
    crate::theme::GREEN.1,
    crate::theme::GREEN.2,
);

/// The choices offered in the menu: the display's signal colours, the
/// amber and cyan of a fluorescent hi-fi display, and the original orange.
const PRESETS: &[(&str, &str)] = &[
    ("Green", "#35e08f"),
    ("Blue", "#6f82ff"),
    ("Red", "#ff4f5e"),
    ("White", "#f2f2ee"),
    ("Amber", "#ffb000"),
    ("Cyan", "#3fd8d0"),
    ("Orange", "#ff7a1a"),
    ("Purple", "#b07cff"),
    ("Pink", "#ff6fb5"),
    ("Slate", "#8a9bb0"),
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

    /// The WCAG contrast ratio between two colours.
    fn contrast(self, other: Self) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// This colour moved toward white (on a dark ground) or black (on a
    /// light one) just far enough to reach `ratio` against `ground`, so even
    /// a black accent stays visible on the black display.
    pub fn readable_on(self, ground: Self, ratio: f64) -> Self {
        let toward = if ground.luminance() < 0.5 {
            Self(1.0, 1.0, 1.0)
        } else {
            Self(0.0, 0.0, 0.0)
        };
        (0..=50)
            .map(|step| self.mix(toward, f64::from(step) / 50.0))
            .find(|colour| colour.contrast(ground) >= ratio)
            .unwrap_or(toward)
    }

    /// The lighter tone used for accent text on the dark interface.
    pub fn text(self) -> Self {
        self.mix(Self(1.0, 1.0, 1.0), 0.12)
            .readable_on(DISPLAY_GROUND, 4.5)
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
}

/// The Output display's ground and the Input view's paper (see theme.rs).
const DISPLAY_GROUND: Rgb = Rgb(0.0, 0.0, 0.0);
const PAPER_GROUND: Rgb = Rgb(
    0xbc as f64 / 255.0,
    0xbc as f64 / 255.0,
    0xb8 as f64 / 255.0,
);

thread_local! {
    static CURRENT: Cell<Rgb> = const { Cell::new(DEFAULT) };
    static CHOICE: RefCell<String> = RefCell::new(load_choice());
    static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
}

/// The accent color in effect.
pub fn current() -> Rgb {
    CURRENT.with(Cell::get)
}

fn settings_path() -> Option<std::path::PathBuf> {
    Some(gtk::glib::user_config_dir().join("massiveeq/appearance.json"))
}

fn load_settings() -> serde_json::Map<String, serde_json::Value> {
    settings_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

/// One saved appearance setting.
pub fn setting(key: &str) -> Option<serde_json::Value> {
    load_settings().get(key).cloned()
}

/// Store one appearance setting, keeping the others.
pub fn save_setting(key: &str, value: serde_json::Value) {
    let Some(path) = settings_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut settings = load_settings();
    settings.insert(key.to_owned(), value);
    let text = serde_json::Value::Object(settings).to_string();
    let temporary = path.with_extension("json.tmp");
    if std::fs::write(&temporary, text).is_ok() {
        let _ = std::fs::rename(&temporary, &path);
    }
}

/// "system", or a `#rrggbb` color.
fn load_choice() -> String {
    load_settings()
        .get("accent")
        .and_then(|value| value.as_str().map(str::to_owned))
        .filter(|choice| choice == "system" || Rgb::parse(choice).is_some())
        .unwrap_or_else(|| "system".to_owned())
}

fn save_choice(choice: &str) {
    save_setting("accent", serde_json::Value::from(choice));
}

/// Minimize, maximize and close, for desktops whose own titlebar setting
/// leaves them out (some tiling setups and KDE without GTK settings).
const ALL_WINDOW_BUTTONS: &str = "menu:minimize,maximize,close";

/// The saved graph range in dB, or `None` for automatic.
fn graph_range() -> Option<u32> {
    let saved = setting("graph_range_db")?.as_u64()?;
    crate::graph::RANGES_DB
        .into_iter()
        .find(|range| u64::from(*range) == saved)
}

fn window_buttons_forced() -> bool {
    load_settings()
        .get("window_buttons")
        .and_then(serde_json::Value::as_str)
        == Some("always")
}

/// Follow the desktop's titlebar buttons, or show all three. Setting the
/// layout on GtkSettings reaches every header bar, including later windows.
fn apply_window_buttons(always: bool) {
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    let layout = if always {
        Some(ALL_WINDOW_BUTTONS.to_owned())
    } else {
        kwin_layout()
    };
    match layout {
        Some(layout) => settings.set_gtk_decoration_layout(Some(&layout)),
        None => settings.reset_property("gtk-decoration-layout"),
    }
}

/// On KDE Plasma, the buttons KWin puts on its own titlebars. Plasma passes
/// them to GTK through its GTK settings bridge, which some setups lack, so
/// GTK apps there can end up with none. Elsewhere GTK's own setting wins.
fn kwin_layout() -> Option<String> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if !desktop
        .split(':')
        .any(|name| name.eq_ignore_ascii_case("KDE"))
    {
        return None;
    }
    let kwinrc =
        std::fs::read_to_string(gtk::glib::user_config_dir().join("kwinrc")).unwrap_or_default();
    Some(kwin_to_gtk_layout(&kwinrc))
}

/// Turn kwinrc's ButtonsOnLeft/ButtonsOnRight (one letter per button) into
/// GTK's `left:right` layout. Buttons GTK lacks are left out.
fn kwin_to_gtk_layout(kwinrc: &str) -> String {
    let mut left = "MS".to_owned();
    let mut right = "HIAX".to_owned();
    let mut in_section = false;
    for line in kwinrc.lines().map(str::trim) {
        if line.starts_with('[') {
            in_section = line == "[org.kde.kdecoration2]";
        } else if in_section && let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "ButtonsOnLeft" => left = value.trim().to_owned(),
                "ButtonsOnRight" => right = value.trim().to_owned(),
                _ => {}
            }
        }
    }
    let side = |letters: &str| {
        letters
            .chars()
            .filter_map(|letter| match letter {
                'I' => Some("minimize"),
                'A' => Some("maximize"),
                'X' => Some("close"),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    format!("{}:{}", side(&left), side(&right))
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

/// The chosen accent, lifted if needed to stay visible on the display.
fn resolve(choice: &str) -> Rgb {
    let chosen = if choice == "system" {
        system_accent().unwrap_or(DEFAULT)
    } else {
        Rgb::parse(choice).unwrap_or(DEFAULT)
    };
    chosen.readable_on(DISPLAY_GROUND, 3.0)
}

/// The accent as each surface uses it. Fills and outlines keep 3:1 against
/// the black display and text 4.5:1; the paper view gets its own darker
/// version for text and outlines.
fn css(accent: Rgb) -> String {
    format!(
        "@define-color accent_bg_color {};\n\
         @define-color accent_color {};\n\
         @define-color accent_fg_color {};\n\
         @define-color accent_paper {};\n",
        accent.hex(),
        accent.text().hex(),
        accent.on_accent().hex(),
        accent.readable_on(PAPER_GROUND, 4.5).hex(),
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
        // Over the main stylesheet (see install_css).
        gtk::STYLE_PROVIDER_PRIORITY_USER + 2,
    );
    PROVIDER.with(|slot| *slot.borrow_mut() = Some(provider));
    apply_window_buttons(window_buttons_forced());
    crate::graph::set_fixed_range(graph_range());
    let manager = adw::StyleManager::default();
    manager.connect_accent_color_notify(|_| refresh());
    manager.connect_system_supports_accent_colors_notify(|_| refresh());
    refresh();
}

fn refresh() {
    let accent = CHOICE.with(|choice| resolve(&choice.borrow()));
    CURRENT.with(|current| current.set(accent));
    PROVIDER.with(|slot| {
        if let Some(provider) = slot.borrow().as_ref() {
            provider.load_from_string(&css(accent));
        }
    });
    // Drawn widgets cache their output; redraw every one. Readouts carry
    // the fixed signal colours, never the accent, so text needs no update.
    for window in gtk::Window::list_toplevels() {
        redraw(&window);
    }
}

fn redraw(widget: &gtk::Widget) {
    widget.queue_draw();
    let mut child = widget.first_child();
    while let Some(next) = child {
        redraw(&next);
        child = next.next_sibling();
    }
}

/// Move the band panels to where the new graph range puts their nodes.
fn relayout(widget: &gtk::Widget) {
    if widget.is::<gtk::Overlay>() {
        widget.queue_allocate();
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        relayout(&next);
        child = next.next_sibling();
    }
}

fn choose(choice: String) {
    save_choice(&choice);
    CHOICE.with(|current| *current.borrow_mut() = choice);
    refresh();
}

fn brand_image(svg: &str, paper: bool, fallback: &str) -> gtk::Widget {
    let svg = if paper {
        svg.replace("#FCFBF7", "#161B18").into_bytes()
    } else {
        svg.as_bytes().to_vec()
    };
    let stream = gtk::gio::MemoryInputStream::from_bytes(&gtk::glib::Bytes::from_owned(svg));
    match gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        -1,
        22,
        true,
        gtk::gio::Cancellable::NONE,
    ) {
        Ok(pixbuf) => {
            let picture = gtk::Picture::for_paintable(&gtk::gdk::Texture::for_pixbuf(&pixbuf));
            picture.set_can_shrink(false);
            picture.set_halign(gtk::Align::Center);
            picture.set_valign(gtk::Align::Center);
            picture.upcast()
        }
        Err(_) => gtk::Label::new(Some(fallback)).upcast(),
    }
}

/// The MASSIVE wordmark also opens the appearance menu.
pub fn brand_menu(paper: bool) -> (gtk::MenuButton, gtk::Stack) {
    let brand = gtk::Stack::new();
    brand.set_hhomogeneous(false);
    brand.add_css_class("brand");
    brand.add_named(
        &brand_image(include_str!("../assets/wordmark.svg"), paper, "MASSIVE"),
        Some("wordmark"),
    );
    brand.add_named(
        &brand_image(include_str!("../assets/monogram.svg"), paper, "M"),
        Some("monogram"),
    );
    let menu = gtk::MenuButton::new();
    menu.set_child(Some(&brand));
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
         through the settings portal). Falls back to the display green when there is none.",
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
            let rgb = Rgb::parse(color).unwrap_or(DEFAULT);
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

    let buttons_title = gtk::Label::new(Some("WINDOW BUTTONS"));
    buttons_title.add_css_class("panel-title");
    buttons_title.set_xalign(0.0);
    buttons_title.set_margin_top(6);
    content.append(&buttons_title);
    let always_buttons = gtk::CheckButton::with_label("Always show");
    always_buttons.set_tooltip_text(Some(
        "Show minimize, maximize and close even when your desktop hides them. \
         Off follows the desktop (on KDE Plasma, KWin's titlebar buttons).",
    ));
    always_buttons.set_active(window_buttons_forced());
    always_buttons.connect_toggled(|button| {
        let always = button.is_active();
        save_setting(
            "window_buttons",
            serde_json::Value::from(if always { "always" } else { "desktop" }),
        );
        apply_window_buttons(always);
    });
    content.append(&always_buttons);

    let range_title = gtk::Label::new(Some("GRAPH RANGE (± dB)"));
    range_title.add_css_class("panel-title");
    range_title.set_xalign(0.0);
    range_title.set_margin_top(6);
    content.append(&range_title);
    let ranges = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    ranges.add_css_class("linked");
    ranges.add_css_class("segmented");
    ranges.set_tooltip_text(Some(
        "How far the graph reaches above and below 0 dB. Auto shows 10 dB, or 20 dB with \
         measurement curves.",
    ));
    let mut range_buttons: Vec<(gtk::ToggleButton, Option<u32>)> = Vec::new();
    for range in std::iter::once(None).chain(crate::graph::RANGES_DB.map(Some)) {
        let label = range.map_or_else(|| "Auto".to_owned(), |db| db.to_string());
        let button = gtk::ToggleButton::with_label(&label);
        button.set_hexpand(true);
        if let Some((first, _)) = range_buttons.first() {
            button.set_group(Some(first));
        }
        button.set_active(range == graph_range());
        button.connect_toggled(move |button| {
            if button.is_active() && range != graph_range() {
                save_setting("graph_range_db", serde_json::json!(range));
                crate::graph::set_fixed_range(range);
                for window in gtk::Window::list_toplevels() {
                    redraw(&window);
                }
                // The graph takes the range up as it draws; place panels after.
                gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(50), || {
                    for window in gtk::Window::list_toplevels() {
                        relayout(&window);
                    }
                });
            }
        });
        ranges.append(&button);
        range_buttons.push((button, range));
    }
    content.append(&ranges);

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
                    None => "Your desktop shares no accent color; using green.".to_owned(),
                }
            } else {
                choice.clone()
            });
            syncing.set(false);
        }
    };
    popover.connect_show({
        let sync = sync.clone();
        let always_buttons = always_buttons.clone();
        // The Output and Input headers each have this menu; show the saved value.
        move |_| {
            sync();
            always_buttons.set_active(window_buttons_forced());
            for (button, range) in &range_buttons {
                if *range == graph_range() {
                    button.set_active(true);
                }
            }
        }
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
    (menu, brand)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLASSIC: Rgb = Rgb(1.0, 0x7a as f64 / 255.0, 0x1a as f64 / 255.0);

    #[test]
    fn reads_kwin_buttons() {
        // KWin's defaults when kwinrc does not set them.
        assert_eq!(kwin_to_gtk_layout(""), ":minimize,maximize,close");
        let custom = "[General]\nButtonsOnRight=X\n\n[org.kde.kdecoration2]\n\
                      ButtonsOnLeft=XIA\nButtonsOnRight=\n";
        assert_eq!(kwin_to_gtk_layout(custom), "close,minimize,maximize:");
    }

    #[test]
    fn parses_and_prints_hex() {
        assert_eq!(Rgb::parse("#ff7a1a"), Some(CLASSIC));
        assert_eq!(CLASSIC.hex(), "#ff7a1a");
        assert_eq!(Rgb::parse("ff7a1a"), None);
        assert_eq!(Rgb::parse("#ff7a1"), None);
        assert_eq!(Rgb::parse("#gg7a1a"), None);
    }

    #[test]
    fn dark_accents_stay_visible_on_both_surfaces() {
        let black = Rgb(0.0, 0.0, 0.0);
        let lifted = black.readable_on(DISPLAY_GROUND, 3.0);
        assert!(lifted.contrast(DISPLAY_GROUND) >= 3.0);
        assert!(black.text().contrast(DISPLAY_GROUND) >= 4.5);
        let white = Rgb(1.0, 1.0, 1.0);
        assert!(white.readable_on(PAPER_GROUND, 4.5).contrast(PAPER_GROUND) >= 4.5);
        // A colour that already reads is left alone.
        assert_eq!(CLASSIC.readable_on(DISPLAY_GROUND, 3.0), CLASSIC);
    }

    #[test]
    fn text_on_accent_stays_readable() {
        // The original orange keeps its dark text.
        assert!(CLASSIC.on_accent().luminance() < 0.05);
        // A dark accent gets light text.
        assert_eq!(Rgb(0.1, 0.1, 0.4).on_accent(), Rgb(1.0, 1.0, 1.0));
    }
}
