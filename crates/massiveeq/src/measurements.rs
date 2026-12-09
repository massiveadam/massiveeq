//! The measurement import workspace. Draft changes stay here until Apply.
use crate::client::Client;
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};
use massiveeq_core::{
    Curves, MAX_MEASUREMENT_POINTS, MAX_MEASUREMENT_TAKES, MeasurementChannels, MeasurementEar,
    MeasurementOutput, MeasurementSet, MeasurementTake, alignment_level, curve_at,
    measurement_ear_hint,
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

struct Input {
    name: String,
    ear: Option<MeasurementEar>,
    points: Vec<massiveeq_core::CurvePoint>,
}

struct Manager {
    window: gtk::glib::WeakRef<adw::Window>,
    client: Client,
    profile: String,
    inputs: RefCell<Vec<Input>>,
    output: Cell<MeasurementOutput>,
    align: Cell<bool>,
    busy: Cell<bool>,
    rows: gtk::Box,
    summary: gtk::Label,
    error: gtk::Label,
    preview: gtk::DrawingArea,
    averages: RefCell<Option<MeasurementChannels>>,
    apply: gtk::Button,
    cancel: gtk::Button,
    add: gtk::Button,
    options: adw::WrapBox,
    applied: Rc<dyn Fn(Curves)>,
}

fn background<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
    done: impl FnOnce(Result<T, String>) + 'static,
) {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    let mut done = Some(done);
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(30), move || {
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return gtk::glib::ControlFlow::Continue,
            Err(_) => Err("The measurement operation stopped. Try again.".into()),
        };
        if let Some(done) = done.take() {
            done(result);
        }
        gtk::glib::ControlFlow::Break
    });
}

pub fn show(
    parent: &adw::ApplicationWindow,
    client: Client,
    profile: String,
    curves: &Curves,
    applied: Rc<dyn Fn(Curves)>,
) {
    let window = adw::Window::builder()
        .title("Measurements")
        .transient_for(parent)
        .modal(true)
        .default_width(820)
        .default_height(860)
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    // The body carries the title; the header holds only the close button.
    header.set_show_title(false);
    toolbar.add_top_bar(&header);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    body.add_css_class("dialog-body");
    body.set_margin_start(24);
    body.set_margin_end(24);
    body.set_margin_top(18);
    body.set_margin_bottom(18);

    let title = gtk::Label::new(Some("Average measurement takes"));
    title.add_css_class("dialog-title");
    title.set_xalign(0.0);
    let intro = gtk::Label::new(Some(
        "Add takes of one headphone on one fixture and assign each to an ear. \
         Originals are kept, so you can change this later.",
    ));
    intro.add_css_class("dialog-lede");
    intro.set_wrap(true);
    intro.set_xalign(0.0);
    let heading = gtk::Box::new(gtk::Orientation::Vertical, 6);
    heading.append(&title);
    heading.append(&intro);
    body.append(&heading);

    let preview = gtk::DrawingArea::builder()
        .height_request(240)
        .hexpand(true)
        .build();
    preview.add_css_class("dialog-graph");
    preview.update_property(&[gtk::accessible::Property::Label(
        "Measurement average preview",
    )]);
    body.append(&preview);

    // Settings in one row: how ears combine, and whether to level the takes.
    // Wraps to two lines in a narrow window.
    let options = adw::WrapBox::builder()
        .child_spacing(28)
        .line_spacing(12)
        .build();
    options.set_valign(gtk::Align::Start);
    let ears = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let ears_caption = gtk::Label::new(Some("EARS"));
    ears_caption.add_css_class("menu-caption");
    ears_caption.set_xalign(0.0);
    let separate = gtk::ToggleButton::with_label("SEPARATE L / R");
    let merged = gtk::ToggleButton::with_label("MERGED");
    merged.set_group(Some(&separate));
    separate.set_tooltip_text(Some(
        "Average the takes of each ear on its own; the profile keeps left and right.",
    ));
    merged.set_tooltip_text(Some(
        "Average both ears into one curve, each ear with equal weight.",
    ));
    let segmented = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    segmented.add_css_class("segmented");
    segmented.add_css_class("linked");
    segmented.update_property(&[gtk::accessible::Property::Label("Measurement output")]);
    segmented.append(&separate);
    segmented.append(&merged);
    ears.append(&ears_caption);
    ears.append(&segmented);
    let levels = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let levels_caption = gtk::Label::new(Some("LEVELS"));
    levels_caption.add_css_class("menu-caption");
    levels_caption.set_xalign(0.0);
    let align = gtk::CheckButton::with_label("Match take levels at 630 Hz");
    align.set_tooltip_text(Some("Align the takes within each ear to its first take, using 315–1260 Hz. Leave off to preserve measured level differences."));
    align.set_size_request(-1, 34);
    levels.append(&levels_caption);
    levels.append(&align);
    options.append(&ears);
    options.append(&levels);
    body.append(&options);

    // The takes: a captioned list with its counts and the add action.
    let takes = gtk::Box::new(gtk::Orientation::Vertical, 0);
    takes.add_css_class("menu-section");
    let takes_head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let takes_caption = gtk::Label::new(Some("TAKES"));
    takes_caption.add_css_class("menu-caption");
    let summary = gtk::Label::new(None);
    summary.add_css_class("level-code");
    summary.set_xalign(0.0);
    summary.set_hexpand(true);
    let add = gtk::Button::with_label("Add files…");
    add.set_valign(gtk::Align::Center);
    add.set_tooltip_text(Some(
        "Text or CSV with frequency and dB per line, as AutoEQ, Squiglink, and REW export.",
    ));
    add.reset_relation(gtk::AccessibleRelation::LabelledBy);
    add.update_property(&[gtk::accessible::Property::Label("Add measurement files…")]);
    takes_head.append(&takes_caption);
    takes_head.append(&summary);
    takes_head.append(&add);
    takes.append(&takes_head);
    let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    rows.add_css_class("take-rows");
    rows.set_margin_top(8);
    takes.append(&rows);
    body.append(&takes);
    let error = gtk::Label::new(None);
    error.set_wrap(true);
    error.set_xalign(0.0);
    error.add_css_class("error");
    body.append(&error);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&body)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&scroll);
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    footer.add_css_class("dialog-footer");
    let cancel = gtk::Button::with_label("Cancel");
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let apply = gtk::Button::with_label("Use measurements");
    apply.add_css_class("suggested-action");
    footer.append(&cancel);
    footer.append(&spacer);
    footer.append(&apply);
    content.append(&footer);
    toolbar.set_content(Some(&content));
    window.set_content(Some(&toolbar));
    let initial = curves
        .measurement_set
        .clone()
        .unwrap_or_else(|| MeasurementSet {
            takes: curves
                .measurement
                .iter()
                .chain(&curves.placements)
                .enumerate()
                .map(|(index, points)| MeasurementTake {
                    name: if index == 0 {
                        "Current measurement".into()
                    } else {
                        format!("Placement {}", index + 1)
                    },
                    ear: MeasurementEar::Both,
                    points: points.clone(),
                })
                .collect(),
            ..Default::default()
        });
    if initial.output == MeasurementOutput::Separate {
        separate.set_active(true);
    } else {
        merged.set_active(true);
    }
    align.set_active(initial.align_takes);
    let manager = Rc::new(Manager {
        window: window.downgrade(),
        client,
        profile,
        inputs: RefCell::new(
            initial
                .takes
                .into_iter()
                .map(|take| Input {
                    name: take.name,
                    ear: Some(take.ear),
                    points: take.points,
                })
                .collect(),
        ),
        output: Cell::new(initial.output),
        align: Cell::new(initial.align_takes),
        busy: Cell::new(false),
        rows,
        summary,
        error,
        preview,
        averages: RefCell::new(None),
        apply,
        cancel: cancel.clone(),
        add,
        options,
        applied,
    });
    manager.rebuild();
    manager.refresh();
    separate.connect_toggled({
        let weak = Rc::downgrade(&manager);
        move |button| {
            if let Some(manager) = weak.upgrade() {
                manager.output.set(if button.is_active() {
                    MeasurementOutput::Separate
                } else {
                    MeasurementOutput::Merged
                });
                manager.refresh();
            }
        }
    });
    align.connect_toggled({
        let weak = Rc::downgrade(&manager);
        move |check| {
            if let Some(manager) = weak.upgrade() {
                manager.align.set(check.is_active());
                manager.refresh();
            }
        }
    });
    manager.preview.set_draw_func({
        let weak = Rc::downgrade(&manager);
        move |area, cr, width, height| {
            crate::theme::use_palette_for(area);
            if let Some(manager) = weak.upgrade() {
                manager.draw(cr, width as f64, height as f64);
            }
        }
    });
    manager.add.connect_clicked({
        let weak = Rc::downgrade(&manager);
        move |_| {
            if let Some(manager) = weak.upgrade() {
                manager.choose_files();
            }
        }
    });
    manager.apply.connect_clicked({
        let weak = Rc::downgrade(&manager);
        move |_| {
            if let Some(manager) = weak.upgrade() {
                manager.save();
            }
        }
    });
    cancel.connect_clicked({
        let window = window.downgrade();
        move |_| {
            if let Some(window) = window.upgrade() {
                window.close();
            }
        }
    });
    // The window owns the state; callbacks in its children use weak references.
    window.connect_close_request(move |_| {
        if manager.busy.get() {
            gtk::glib::Propagation::Stop
        } else {
            gtk::glib::Propagation::Proceed
        }
    });
    window.present();
}

impl Manager {
    fn snapshot(&self) -> Result<MeasurementSet, String> {
        let takes = self
            .inputs
            .borrow()
            .iter()
            .map(|input| {
                Ok(MeasurementTake {
                    name: input.name.clone(),
                    ear: input
                        .ear
                        .ok_or_else(|| format!("Choose an ear for {}.", input.name))?,
                    points: input.points.clone(),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(MeasurementSet {
            takes,
            output: self.output.get(),
            align_takes: self.align.get(),
        })
    }
    fn refresh(&self) {
        let result = self.snapshot().and_then(|set| set.averages());
        let inputs = self.inputs.borrow();
        let count = |ear| {
            inputs
                .iter()
                .filter(|input| input.ear == Some(ear) || input.ear == Some(MeasurementEar::Both))
                .count()
        };
        self.summary.set_text(&if inputs.is_empty() {
            "No files yet".to_owned()
        } else {
            format!(
                "{} files · {} left · {} right",
                inputs.len(),
                count(MeasurementEar::Left),
                count(MeasurementEar::Right)
            )
        });
        self.apply.set_sensitive(result.is_ok() && !self.busy.get());
        self.cancel.set_sensitive(!self.busy.get());
        self.add
            .set_sensitive(!self.busy.get() && inputs.len() < MAX_MEASUREMENT_TAKES);
        self.options.set_sensitive(!self.busy.get());
        self.rows.set_sensitive(!self.busy.get());
        match result {
            Ok(averages) => {
                *self.averages.borrow_mut() = Some(averages);
                self.error.set_text("");
            }
            Err(error) => {
                *self.averages.borrow_mut() = None;
                self.error
                    .set_text(if inputs.is_empty() { "" } else { &error });
            }
        }
        self.preview.queue_draw();
    }
    fn rebuild(self: &Rc<Self>) {
        while let Some(child) = self.rows.first_child() {
            self.rows.remove(&child);
        }
        for (index, input) in self.inputs.borrow().iter().enumerate() {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.add_css_class("take-row");
            let label = gtk::Label::new(Some(&input.name));
            label.set_xalign(0.0);
            label.set_hexpand(true);
            label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            label.set_width_chars(10);
            label.set_tooltip_text(Some(&input.name));
            let ear = gtk::DropDown::from_strings(&["Choose ear", "Left", "Right", "Both / mono"]);
            ear.update_property(&[gtk::accessible::Property::Label(&format!(
                "Ear for {}",
                input.name
            ))]);
            ear.set_selected(match input.ear {
                None => 0,
                Some(MeasurementEar::Left) => 1,
                Some(MeasurementEar::Right) => 2,
                Some(MeasurementEar::Both) => 3,
            });
            ear.connect_selected_notify({
                let weak = Rc::downgrade(self);
                move |dropdown| {
                    if let Some(manager) = weak.upgrade() {
                        if let Some(input) = manager.inputs.borrow_mut().get_mut(index) {
                            input.ear = match dropdown.selected() {
                                1 => Some(MeasurementEar::Left),
                                2 => Some(MeasurementEar::Right),
                                3 => Some(MeasurementEar::Both),
                                _ => None,
                            };
                        }
                        manager.refresh();
                    }
                }
            });
            let remove = gtk::Button::from_icon_name("window-close-symbolic");
            remove.add_css_class("flat");
            remove.set_tooltip_text(Some(&format!("Remove {}", input.name)));
            remove.update_property(&[gtk::accessible::Property::Label(&format!(
                "Remove {}",
                input.name
            ))]);
            remove.connect_clicked({
                let weak = Rc::downgrade(self);
                move |_| {
                    if let Some(manager) = weak.upgrade() {
                        manager.inputs.borrow_mut().remove(index);
                        manager.rebuild();
                        manager.refresh();
                    }
                }
            });
            row.append(&label);
            row.append(&ear);
            row.append(&remove);
            self.rows.append(&row);
        }
    }
    fn choose_files(self: &Rc<Self>) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Frequency response (TXT, CSV)"));
        for pattern in ["*.txt", "*.csv", "*.TXT", "*.CSV"] {
            filter.add_pattern(pattern);
        }
        let chooser = gtk::FileDialog::builder()
            .title("Add left and right measurement files")
            .accept_label("Add measurements")
            .default_filter(&filter)
            .build();
        let weak = Rc::downgrade(self);
        chooser.open_multiple(Some(&window), gtk::gio::Cancellable::NONE, move |result| {
            let (Some(manager), Ok(files)) = (weak.upgrade(), result) else {
                return;
            };
            let paths = (0..files.n_items())
                .map(|index| {
                    files
                        .item(index)
                        .and_then(|item| item.downcast::<gtk::gio::File>().ok())
                        .and_then(|file| file.path())
                        .ok_or_else(|| "Choose local measurement files.".to_owned())
                })
                .collect::<Result<Vec<_>, _>>();
            let paths = match paths {
                Ok(paths) => paths,
                Err(error) => {
                    manager.error.set_text(&error);
                    return;
                }
            };
            if paths.len() + manager.inputs.borrow().len() > MAX_MEASUREMENT_TAKES {
                manager.error.set_text(&format!(
                    "Use at most {MAX_MEASUREMENT_TAKES} files. Remove a take before adding more."
                ));
                return;
            }
            manager.busy.set(true);
            manager.refresh();
            manager.error.set_text("Reading measurements…");
            let weak = Rc::downgrade(&manager);
            background(
                move || read_files(paths),
                move |result| {
                    if let Some(manager) = weak.upgrade() {
                        manager.busy.set(false);
                        match result {
                            Ok(inputs) => {
                                manager.inputs.borrow_mut().extend(inputs);
                                manager.rebuild();
                                manager.refresh();
                            }
                            Err(error) => {
                                manager.refresh();
                                manager.error.set_text(&error);
                            }
                        }
                    }
                },
            );
        });
    }
    fn save(self: &Rc<Self>) {
        let Ok(set) = self.snapshot() else {
            return;
        };
        if set.averages().is_err() || self.busy.replace(true) {
            return;
        }
        self.refresh();
        self.error.set_text("Saving measurements…");
        let client = self.client.clone();
        let id = self.profile.clone();
        let weak = Rc::downgrade(self);
        background(
            move || {
                client
                    .set_measurements(&id, &set)
                    .map_err(|e| format!("{e:#}"))
            },
            move |result| {
                if let Some(manager) = weak.upgrade() {
                    manager.busy.set(false);
                    match result {
                        Ok(curves) => {
                            (manager.applied)(curves);
                            if let Some(window) = manager.window.upgrade() {
                                window.close();
                            }
                        }
                        Err(error) => {
                            manager.refresh();
                            manager.error.set_text(&error);
                        }
                    }
                }
            },
        );
    }
    fn draw(&self, cr: &gtk::cairo::Context, width: f64, height: f64) {
        use crate::theme;
        let palette = theme::palette();
        let left = 42.0;
        let top = 26.0;
        let w = (width - 56.0).max(1.0);
        let h = (height - 54.0).max(1.0);
        let x = |f: f64| left + (f / 20.0).log10() / 3.0 * w;
        let y = |v: f64| top + (20.0 - v) / 40.0 * h;
        // The display's dotted grid.
        cr.set_line_width(1.0);
        for level in [-20, -10, 0, 10, 20] {
            theme::source(
                cr,
                if level == 0 {
                    palette.ink
                } else {
                    palette.rule
                },
                if level == 0 { 0.22 } else { 0.55 },
            );
            cr.move_to(left, y(level as f64).round() + 0.5);
            cr.line_to(left + w, y(level as f64).round() + 0.5);
            let _ = cr.stroke();
        }
        for frequency in [20.0, 100.0, 1000.0, 10000.0, 20000.0] {
            theme::source(cr, palette.rule, 0.55);
            cr.move_to(x(frequency).round() + 0.5, top);
            cr.line_to(x(frequency).round() + 0.5, top + h);
            let _ = cr.stroke();
            for level in [-20, -10, 0, 10, 20] {
                theme::source(cr, palette.ink, 0.4);
                cr.new_sub_path();
                cr.arc(
                    x(frequency).round() + 0.5,
                    y(level as f64).round() + 0.5,
                    1.2,
                    0.0,
                    std::f64::consts::TAU,
                );
                let _ = cr.fill();
            }
        }
        theme::label_font(cr, 10.0);
        theme::source(cr, palette.dim, 1.0);
        for (frequency, label) in [
            (20.0, "20 Hz"),
            (100.0, "100"),
            (1000.0, "1k"),
            (10000.0, "10k"),
            (20000.0, "20 kHz"),
        ] {
            // In a narrow window 10k would run into 20 kHz.
            if frequency == 10000.0 && w < 440.0 {
                continue;
            }
            let label_width = cr.text_extents(label).map_or(0.0, |e| e.width());
            let at = (x(frequency) - label_width / 2.0).clamp(left, left + w - label_width);
            cr.move_to(at, top + h + 18.0);
            let _ = cr.show_text(label);
        }
        for level in [-20, 0, 20] {
            let label = if level == 0 {
                "0".to_owned()
            } else {
                format!("{level:+}").replace('-', "−")
            };
            let label_width = cr.text_extents(&label).map_or(0.0, |e| e.width());
            cr.move_to(left - label_width - 10.0, y(level as f64) + 3.5);
            let _ = cr.show_text(&label);
        }
        // Legend, top left; with nothing loaded, say what will appear.
        theme::label_font(cr, 10.0);
        let merged_view = self.output.get() == MeasurementOutput::Merged;
        let keys: &[(&str, theme::Rgb)] = if merged_view {
            &[("AVERAGE", palette.ink)]
        } else {
            &[("LEFT", palette.blue), ("RIGHT", palette.red)]
        };
        let mut key_x = left;
        for (label, color) in keys {
            theme::source(cr, *color, 1.0);
            cr.set_line_width(2.0);
            cr.move_to(key_x, 12.5);
            cr.line_to(key_x + 14.0, 12.5);
            let _ = cr.stroke();
            theme::source(cr, palette.dim, 1.0);
            cr.move_to(key_x + 20.0, 16.0);
            let _ = cr.show_text(label);
            key_x += 34.0 + cr.text_extents(label).map_or(40.0, |e| e.width());
        }
        if self.averages.borrow().is_none() {
            theme::label_font(cr, 11.0);
            let note = "ADD MEASUREMENT FILES TO SEE THEIR AVERAGE";
            let note_width = cr.text_extents(note).map_or(0.0, |e| e.width());
            theme::source(cr, palette.dim, 1.0);
            cr.move_to(left + (w - note_width) / 2.0, top + h / 2.0 - 10.0);
            let _ = cr.show_text(note);
        }
        let averages = self.averages.borrow();
        let Some(averages) = averages.as_ref() else {
            return;
        };
        let merged = averages.merged();
        let offset = alignment_level(&|f| curve_at(&merged, f).0);
        let _ = cr.save();
        cr.rectangle(left, top, w, h);
        cr.clip();
        let stroke = |points: &[massiveeq_core::CurvePoint], color: (f64, f64, f64)| {
            let mut started = false;
            for point in points
                .iter()
                .filter(|point| (20.0..=20000.0).contains(&point.frequency))
            {
                if started {
                    cr.line_to(x(point.frequency), y(point.low - offset));
                } else {
                    cr.move_to(x(point.frequency), y(point.low - offset));
                    started = true;
                }
            }
            cr.set_source_rgb(color.0, color.1, color.2);
            cr.set_line_width(2.0);
            let _ = cr.stroke();
        };
        let palette = crate::theme::palette();
        if self.output.get() == MeasurementOutput::Merged {
            stroke(&merged, palette.ink);
        } else {
            stroke(&averages.left, palette.blue);
            stroke(&averages.right, palette.red);
        }
        let _ = cr.restore();
    }
}

fn read_files(paths: Vec<PathBuf>) -> Result<Vec<Input>, String> {
    let mut inputs = Vec::new();
    let mut total = 0;
    for path in paths {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let size = std::fs::metadata(&path)
            .map_err(|error| format!("{name}: {error}"))?
            .len();
        if size > 4_000_000 {
            return Err(format!(
                "{name} exceeds 4 MB. Export fewer frequency points."
            ));
        }
        let text = std::fs::read_to_string(&path).map_err(|error| format!("{name}: {error}"))?;
        let points = massiveeq_core::parse_curve(&text, massiveeq_core::CurveKind::Measurement)
            .map_err(|error| format!("{name}: {error}"))?;
        total += points.len();
        if total > MAX_MEASUREMENT_POINTS {
            return Err(format!(
                "Use at most {MAX_MEASUREMENT_POINTS} frequency points across the files."
            ));
        }
        inputs.push(Input {
            ear: measurement_ear_hint(&name),
            name,
            points,
        });
    }
    Ok(inputs)
}
