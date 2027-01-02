mod accent;
mod account;
mod band_panel;
mod client;
mod editor_tasks;
mod glyph;
mod graph;
mod input_ui;
mod knob;
mod live_client;
mod measurements;
mod menu;
mod theme;
mod update;
mod view_settings;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use massiveeq_core::{
    COMPARISON_BYPASS_ID, ChannelSelection, ComparisonSet, DeviceInfo, Filter, FilterKind,
    ImpulseLayout, MAX_COMPARISON_PROFILES, MAX_FILTERS_PER_CHANNEL, MAX_TILT_DB_PER_OCTAVE,
    ProfileAnalysis, ProfileDocument, ProfileInfo, analysis::ResponsePoint,
    analyze_profile_preview, editing, parse_text, serialize_profile, sort_profiles,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use client::Client;

type SaveContinuation = Box<dyn FnOnce(bool)>;
struct Model {
    sync_base: RefCell<String>,
    after_save: RefCell<Option<SaveContinuation>>,
    tasks: editor_tasks::EditorTasks,
    client: Client,
    /// The service status from the latest background poll. Reading it here
    /// keeps D-Bus round trips off the UI thread.
    service_status: RefCell<serde_json::Value>,
    profiles: RefCell<Vec<ProfileInfo>>,
    devices: RefCell<Vec<DeviceInfo>>,
    comparisons: RefCell<HashMap<String, ComparisonSet>>,
    current_id: RefCell<Option<String>>,
    document: Rc<RefCell<Option<ProfileDocument>>>,
    analysis: Rc<RefCell<Option<ProfileAnalysis>>>,
    selected_filter: Rc<Cell<Option<usize>>>,
    bands: RefCell<Option<BandUi>>,
    listening: RefCell<Option<ListeningUi>>,
    graph_tone: RefCell<Option<GraphToneUi>>,
    curves: RefCell<massiveeq_core::Curves>,
    /// Set while the target sliders are moved to the saved values, so that
    /// is not saved back.
    applying_adjustment: Cell<bool>,
    /// Counts slider moves, so only the last of a drag is saved.
    adjustment_generation: Cell<u64>,
    curve_context: RefCell<Option<gtk::Label>>,
    analysis_label: RefCell<Option<gtk::Label>>,
    curves_ui: RefCell<Option<Rc<CurvesUi>>>,
    history: RefCell<editing::History>,
    reference: RefCell<Option<editing::Snapshot>>,
    restoring_history: Cell<bool>,
    syncing_text: Cell<bool>,
    last_submitted: RefCell<Option<String>>,
    bank_names_dirty: Cell<bool>,
    saved_canonical: RefCell<(String, String)>,
    unsaved: Cell<bool>,
    hear_reference: Cell<bool>,
    /// Output gain held while the tone generator plays, taken when it
    /// started, so a band change is heard as itself rather than also moving
    /// the whole output's level through matching and safety.
    tone_hold: Cell<Option<f64>>,
    live_worker: live_client::LiveClient,
    live_revision: Cell<u64>,
    pending_live: RefCell<Option<gtk::glib::SourceId>>,
    graph_dragging: Cell<bool>,
    manual_trim: Cell<f64>,
    sample_rate: Cell<f64>,
    loading: Cell<bool>,
    syncing_device: Cell<bool>,
    pending_device_bypass: RefCell<Option<PendingDeviceBypass>>,
    syncing_engine: Cell<bool>,
    /// Engine switch is off, so no output is being filtered.
    engine_off: Cell<bool>,
    /// Debounced profile save; focus changes wait for it so edits land on the right profile.
    pending_checkpoint: Rc<RefCell<Option<gtk::glib::SourceId>>>,
    /// Output (storage key) the editor should jump to once no save is pending.
    pending_focus: RefCell<Option<String>>,
    /// Set while the device list is rebuilt so restoring the selection keeps profile focus.
    restoring_device: Cell<bool>,
    live: RefCell<Option<LiveIndicators>>,
    /// The impulse response's own curve per ear (service analysis minus the
    /// EQ), so live previews while dragging include it.
    ir_curve: RefCell<Option<[Vec<ResponsePoint>; 2]>>,
    overlay: Rc<RefCell<graph::Overlay>>,
    /// Last click, key press, or scroll anywhere in the window.
    last_input: Cell<Option<std::time::Instant>>,
    /// Set while the bank is rebuilt in place, so re-selecting the open profile
    /// does not reload it into the editor.
    reordering_profiles: Cell<bool>,
    /// Save and revert, shown while the open profile has unsaved edits.
    save_ui: RefCell<Option<SaveUi>>,
    /// Set once the user chose to save or discard, so closing proceeds.
    close_confirmed: Cell<bool>,
}

struct SaveUi {
    save: gtk::Button,
    revert: gtk::Button,
    profile_menu: gtk::MenuButton,
}

impl Model {
    fn stop_editor(&self) {
        self.tasks.close();
        if let Some(timer) = self.pending_checkpoint.borrow_mut().take() {
            timer.remove();
        }
        if let Some(timer) = self.pending_live.borrow_mut().take() {
            timer.remove();
        }
        self.live_worker.shutdown();
    }
}

/// Widgets that show which profile is actually playing.
#[derive(Clone)]
struct LiveIndicators {
    profile_status: gtk::Label,
    output_status: gtk::Label,
    profile_list: gtk::ListBox,
    device_drop: gtk::DropDown,
    /// Turns light while the open profile is playing.
    profile_tile: gtk::Box,
    /// Open menus hold off focus changes from newly connected outputs.
    menus: Vec<gtk::MenuButton>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingDeviceBypass {
    device_key: String,
    bypassed: bool,
}

#[derive(Clone)]
struct ConvolutionUi {
    file_name: gtk::Label,
    file_path: gtk::Label,
    channel: gtk::DropDown,
    choose: gtk::Button,
    remove: gtk::Button,
    syncing: Rc<Cell<bool>>,
    /// Layout of the open profile's impulse response, as reported by the service.
    layout: Rc<Cell<Option<ImpulseLayout>>>,
    /// Mark the editor tab for the visible page.
    sync_tabs: Rc<dyn Fn()>,
}

/// The footer's volume menu for the selected output.
struct VolumeUi {
    menu: gtk::MenuButton,
    label: gtk::Label,
    in_dsp: gtk::Switch,
    block_jumps: gtk::Switch,
    level: gtk::Label,
    blocked: gtk::Label,
    /// The last service status, to show another output without waiting.
    status: RefCell<serde_json::Value>,
    syncing: Cell<bool>,
}

struct ComparisonUi {
    menu: gtk::MenuButton,
    stack: gtk::Stack,
    candidates: gtk::Box,
    checks: Rc<RefCell<Vec<(String, gtk::ToggleButton)>>>,
    listening: gtk::Box,
    save: gtk::Button,
    edit: gtk::Button,
    delete: gtk::Button,
    status: gtk::Label,
    device_state: gtk::Label,
    assign: gtk::Button,
    bypass: gtk::ToggleButton,
}

fn main() {
    let app = adw::Application::builder()
        .application_id("org.massiveeq.MassiveEQ")
        .build();
    app.connect_activate(build_ui);
    app.run();
}

fn workspace_switcher() -> gtk::StackSwitcher {
    let switcher = gtk::StackSwitcher::new();
    switcher.add_css_class("workspace-switcher");
    switcher.set_valign(gtk::Align::Center);
    switcher.set_hexpand(false);
    switcher.set_margin_start(4);
    switcher.set_margin_end(4);
    switcher.update_property(&[gtk::accessible::Property::Label("Audio workspace")]);
    switcher
}

fn build_ui(app: &adw::Application) {
    if let Some(window) = app.active_window() {
        window.present();
        return;
    }
    install_css();
    // Measure text with the same hinted metrics it is drawn with, so labels
    // set in Inter are not ellipsized a few pixels short of their own width.
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_hint_font_metrics(true);
    }
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    accent::install();
    view_settings::load();
    let client = match Client::connect() {
        Ok(client) => client,
        Err(error) => {
            show_startup_error(app, &error.to_string());
            return;
        }
    };
    let profiles = match client.profiles() {
        Ok(profiles) => profiles,
        Err(error) => {
            show_startup_error(app, &format!("Could not load profiles: {error}"));
            return;
        }
    };
    let devices = match client.devices() {
        Ok(devices) => devices,
        Err(error) => {
            show_startup_error(app, &format!("Could not load audio outputs: {error}"));
            return;
        }
    };
    let comparisons = match client.comparisons() {
        Ok(comparisons) => comparisons,
        Err(error) => {
            show_startup_error(app, &format!("Could not load comparison banks: {error}"));
            return;
        }
    };
    let engine_status = match client.status() {
        Ok(status) => status,
        Err(error) => {
            show_startup_error(app, &format!("Could not read audio engine status: {error}"));
            return;
        }
    };
    let active_sample_rate = engine_status
        .pointer("/engine/active/0/sample_rate")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(48_000) as f64;
    let model = Rc::new(Model {
        tasks: editor_tasks::EditorTasks::default(),
        profiles: RefCell::new(profiles),
        devices: RefCell::new(devices),
        comparisons: RefCell::new(comparisons),
        client: client.clone(),
        sync_base: RefCell::default(),
        after_save: RefCell::default(),
        current_id: RefCell::new(None),
        document: Rc::new(RefCell::new(None)),
        analysis: Rc::new(RefCell::new(None)),
        selected_filter: Rc::new(Cell::new(None)),
        bands: RefCell::new(None),
        listening: RefCell::new(None),
        graph_tone: RefCell::new(None),
        curves: RefCell::new(massiveeq_core::Curves::default()),
        applying_adjustment: Cell::new(false),
        adjustment_generation: Cell::new(0),
        curve_context: RefCell::new(None),
        analysis_label: RefCell::new(None),
        curves_ui: RefCell::new(None),
        history: RefCell::new(editing::History::default()),
        reference: RefCell::new(None),
        restoring_history: Cell::new(false),
        syncing_text: Cell::new(false),
        last_submitted: RefCell::new(None),
        bank_names_dirty: Cell::new(false),
        saved_canonical: RefCell::default(),
        unsaved: Cell::new(false),
        save_ui: RefCell::new(None),
        close_confirmed: Cell::new(false),
        hear_reference: Cell::new(false),
        tone_hold: Cell::new(None),
        live_worker: live_client::LiveClient::new(client.clone()),
        service_status: RefCell::new(engine_status.clone()),
        live_revision: Cell::new(0),
        pending_live: RefCell::new(None),
        graph_dragging: Cell::new(false),
        manual_trim: Cell::new(0.0),
        sample_rate: Cell::new(active_sample_rate),
        loading: Cell::new(false),
        syncing_device: Cell::new(false),
        pending_device_bypass: RefCell::new(None),
        syncing_engine: Cell::new(false),
        engine_off: Cell::new(false),
        pending_checkpoint: Rc::new(RefCell::new(None)),
        pending_focus: RefCell::new(None),
        restoring_device: Cell::new(false),
        live: RefCell::new(None),
        ir_curve: RefCell::new(None),
        overlay: Rc::new(RefCell::new(graph::Overlay::default())),
        last_input: Cell::new(None),
        reordering_profiles: Cell::new(false),
    });

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("MassiveEQ")
        .default_width(1280)
        .default_height(860)
        .build();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_css_class("instrument-root");
    let header = adw::HeaderBar::new();
    header.add_css_class("instrument-header");
    let brand = accent::brand(false);
    header.pack_start(&brand);
    // Primary navigation comes before profile/history controls so it cannot
    // be clipped behind the output selector when the header gets crowded.
    let output_switcher = workspace_switcher();
    header.pack_start(&output_switcher);
    // What plays where, and the engine's numbers, as one status strip.
    let header_status = gtk::Label::new(None);
    header_status.add_css_class("header-status");
    header_status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    header_status.set_xalign(0.0);
    header_status.set_hexpand(true);
    header_status.set_margin_start(10);
    // Left-aligned after A/B rather than centred, so it uses all the room
    // between the preset bar and the output controls.
    // No centred title: the start side may then use the full width.
    header.set_show_title(false);

    let profile_popover = gtk::Popover::new();
    let profile_popover_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    profile_popover_box.set_margin_top(12);
    profile_popover_box.set_margin_bottom(12);
    profile_popover_box.set_margin_start(12);
    profile_popover_box.set_margin_end(12);
    profile_popover_box.set_size_request(320, -1);
    let profile_list = gtk::ListBox::new();
    profile_list.add_css_class("profile-bank");
    profile_list.set_selection_mode(gtk::SelectionMode::Single);
    let profile_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .min_content_height(110)
        .max_content_height(330)
        .child(&profile_list)
        .build();

    let profile_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    profile_buttons.set_homogeneous(true);
    let add_button = gtk::Button::from_icon_name("list-add-symbolic");
    add_button.set_tooltip_text(Some("New profile"));
    let import_button = gtk::Button::from_icon_name("document-open-symbolic");
    import_button.set_tooltip_text(Some("Import .txt profile"));
    let duplicate_button = gtk::Button::from_icon_name("edit-copy-symbolic");
    duplicate_button.set_tooltip_text(Some("Duplicate profile"));
    let export_button = gtk::Button::from_icon_name("document-save-as-symbolic");
    export_button.set_tooltip_text(Some("Export profile"));
    let delete_button = gtk::Button::from_icon_name("user-trash-symbolic");
    delete_button.set_tooltip_text(Some("Delete profile"));
    profile_buttons.append(&add_button);
    profile_buttons.append(&import_button);
    profile_buttons.append(&duplicate_button);
    profile_buttons.append(&export_button);
    profile_buttons.append(&delete_button);
    profile_popover.set_child(Some(&profile_popover_box));

    let profile_menu = gtk::MenuButton::new();
    let profile_menu_label = gtk::Label::new(Some("Choose profile"));
    profile_menu_label.set_xalign(0.0);
    profile_menu_label.set_hexpand(true);
    profile_menu_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    profile_menu_label.set_max_width_chars(24);
    profile_menu_label.connect_label_notify(|label| label.set_tooltip_text(Some(&label.text())));
    profile_menu.set_child(Some(&profile_menu_label));
    profile_menu.set_always_show_arrow(true);
    profile_menu.set_popover(Some(&profile_popover));
    // Open on the list: focusing the name entry would rename on the first keypress.
    profile_popover.connect_show({
        let list = profile_list.clone();
        move |_| {
            let list = list.clone();
            gtk::glib::idle_add_local_once(move || {
                if let Some(row) = list.selected_row() {
                    row.grab_focus();
                }
            });
        }
    });
    profile_menu.add_css_class("preset-menu");
    profile_menu.update_property(&[gtk::accessible::Property::Label("Profiles")]);
    let header_add_profile = gtk::Button::from_icon_name("list-add-symbolic");
    header_add_profile.add_css_class("profile-add");
    header_add_profile.set_valign(gtk::Align::Center);
    header_add_profile.set_tooltip_text(Some("New profile"));
    let global_bypass = gtk::ToggleButton::new();
    global_bypass.set_icon_name("system-shutdown-symbolic");
    global_bypass.add_css_class("power");
    global_bypass.set_valign(gtk::Align::Center);
    global_bypass.set_active(
        !model
            .client
            .status()
            .ok()
            .and_then(|value| value.get("global_bypass").and_then(|value| value.as_bool()))
            .unwrap_or(false),
    );
    model.engine_off.set(!global_bypass.is_active());
    global_bypass.set_tooltip_text(Some(
        "Master DSP engine. Off is true dry audio at 0 dB with no EQ or level correction.",
    ));
    global_bypass.update_property(&[
        gtk::accessible::Property::Label("Engine enabled"),
        gtk::accessible::Property::Description(
            "Master DSP switch. Turning it off removes EQ and all gain correction.",
        ),
    ]);
    // The brand's inset on the left, mirrored here, so the power button's
    // ring and glow clear the window edge when there are no window controls.
    global_bypass.set_margin_end(10);
    header.pack_end(&global_bypass);
    let global_bypass_label = gtk::Label::new(Some("ENGINE"));
    global_bypass_label.add_css_class("header-data");
    header.pack_end(&account::account_menu(model.client.clone(), &window));
    let update_caption = update::add_update_button(&header, &window);
    toolbar.add_top_bar(&header);

    let profile_status = gtk::Label::new(None);
    profile_status.add_css_class("tile-subtitle");
    profile_status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    profile_status.set_xalign(0.0);
    let name_entry = gtk::Entry::builder()
        .placeholder_text("Profile name")
        .hexpand(true)
        .build();
    name_entry.add_css_class("preset-name");
    let output_status = gtk::Label::new(None);
    output_status.add_css_class("tile-subtitle");
    output_status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    output_status.set_xalign(0.0);
    let device_strings = gtk::StringList::new(
        &model
            .devices
            .borrow()
            .iter()
            .map(|device| device.description.as_str())
            .collect::<Vec<_>>(),
    );
    let device_drop = gtk::DropDown::new(Some(device_strings.clone()), gtk::Expression::NONE);
    device_drop.set_size_request(1, -1);
    device_drop.add_css_class("output-dropdown");
    device_drop.set_factory(Some(&output_picker_factory(24)));
    device_drop.set_list_factory(Some(&ellipsized_string_factory(48)));
    let device_state = gtk::Label::new(Some("Not applied"));
    device_state.set_xalign(0.0);
    device_state.add_css_class("dim-label");
    device_state.add_css_class("device-state");
    device_state.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let assign_button = gtk::Button::with_label("Apply to output");
    assign_button.add_css_class("assign-button");
    // The plugin bypass: lit while this output's filters run.
    let device_bypass = gtk::ToggleButton::new();
    device_bypass.add_css_class("footer-toggle");
    device_bypass.set_valign(gtk::Align::Center);
    {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        content.append(&gtk::Image::from_icon_name("system-shutdown-symbolic"));
        content.append(&gtk::Label::new(Some("FILTERS")));
        device_bypass.set_child(Some(&content));
    }
    device_bypass.set_active(
        model
            .devices
            .borrow()
            .first()
            .is_some_and(|device| !device.bypassed),
    );
    device_bypass.set_tooltip_text(Some(
        "Turn filters on or off. Off retains the active profile's perceived gain correction for fair listening comparisons.",
    ));
    device_bypass.update_property(&[
        gtk::accessible::Property::Label("Filters enabled for selected output"),
        gtk::accessible::Property::Description(
            "Turning filters off retains level matching for a fair comparison.",
        ),
    ]);
    let comparison_popover = gtk::Popover::new();
    comparison_popover.add_css_class("menu-popover");
    // Set like the other menus (menu.rs): a title, then captioned sections.
    // The starting sound's section is inserted above this one once the
    // listening controls exist.
    let comparison_box = menu::panel("A/B", None);
    comparison_box.set_size_request(360, 560);
    let comparison_section = menu::section(&comparison_box, "PROFILE COMPARISON");
    comparison_section.set_vexpand(true);

    let comparison_stack = gtk::Stack::new();
    comparison_stack.set_transition_type(gtk::StackTransitionType::SlideLeftRight);
    comparison_stack.set_transition_duration(160);
    comparison_stack.set_vexpand(true);

    let comparison_setup = gtk::Box::new(gtk::Orientation::Vertical, 10);
    menu::help(
        &comparison_setup,
        "Choose 2–9 profiles to compare at a matched level.",
    );
    let comparison_candidates = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let comparison_scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&comparison_candidates)
        .build();
    comparison_setup.append(&comparison_scroll);
    let comparison_save = gtk::Button::with_label("START COMPARISON");
    comparison_save.add_css_class("menu-primary");
    comparison_setup.append(&comparison_save);
    comparison_stack.add_named(&comparison_setup, Some("setup"));

    let comparison_listen = gtk::Box::new(gtk::Orientation::Vertical, 10);
    menu::help(
        &comparison_listen,
        "Tap a profile to hear it immediately, or press Alt and its number.",
    );
    let comparison_listening_buttons = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let comparison_listening_scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&comparison_listening_buttons)
        .build();
    comparison_listen.append(&comparison_listening_scroll);
    let comparison_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    comparison_actions.set_homogeneous(true);
    let comparison_edit = gtk::Button::with_label("EDIT SET");
    let comparison_delete = gtk::Button::with_label("END COMPARE");
    for button in [&comparison_edit, &comparison_delete] {
        button.add_css_class("menu-secondary");
    }
    comparison_actions.append(&comparison_edit);
    comparison_actions.append(&comparison_delete);
    comparison_listen.append(&comparison_actions);
    comparison_stack.add_named(&comparison_listen, Some("listen"));
    comparison_section.append(&comparison_stack);

    let comparison_status = gtk::Label::new(Some("No comparison bank"));
    comparison_status.set_xalign(0.0);
    comparison_status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    comparison_status.add_css_class("menu-status");
    comparison_status.add_css_class("menu-note");
    comparison_section.append(&comparison_status);
    comparison_popover.set_child(Some(&comparison_box));
    let comparison_menu = gtk::MenuButton::new();
    comparison_menu.set_label("A/B");
    comparison_menu.set_popover(Some(&comparison_popover));
    comparison_menu.add_css_class("bar-menu");
    comparison_menu.set_tooltip_text(Some(
        "Hear the starting sound, or compare profiles at a shared BS.1770 K-weighted level",
    ));
    let comparison_ui = Rc::new(ComparisonUi {
        menu: comparison_menu,
        stack: comparison_stack,
        candidates: comparison_candidates,
        checks: Rc::new(RefCell::new(Vec::new())),
        listening: comparison_listening_buttons,
        save: comparison_save,
        edit: comparison_edit,
        delete: comparison_delete,
        status: comparison_status,
        device_state: device_state.clone(),
        assign: assign_button.clone(),
        bypass: device_bypass.clone(),
    });
    let curves_ui = build_curves_menu();
    *model.curves_ui.borrow_mut() = Some(curves_ui.clone());

    // Preset bar: the profile bank's menu.
    let preset = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    preset.add_css_class("linked");
    preset.add_css_class("preset");
    preset.set_valign(gtk::Align::Center);
    preset.append(&profile_menu);
    // The picker, undo, redo and Save travel together: in the header, or on a
    // row of their own under it when the window is narrow.
    let profile_bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    profile_bar.append(&preset);
    let profile_slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    profile_slot.append(&profile_bar);
    header.pack_start(&profile_slot);
    let profile_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    profile_row.add_css_class("profile-row");
    profile_row.set_visible(false);
    toolbar.add_top_bar(&profile_row);
    let history_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    history_box.set_valign(gtk::Align::Center);
    profile_bar.append(&history_box);
    // Shown while the open profile has unsaved edits; wired in wire_actions.
    let save_button = gtk::Button::with_label("Save");
    save_button.add_css_class("save-button");
    save_button.set_valign(gtk::Align::Center);
    save_button.set_tooltip_text(Some("Save this profile (Ctrl+S)"));
    save_button.set_visible(false);
    // Revert lives in the profile menu, so the header only grows by Save.
    let revert_button = gtk::Button::with_label("Revert to saved");
    revert_button.add_css_class("popover-action");
    revert_button.set_tooltip_text(Some("Throw away unsaved edits to this profile"));
    revert_button.set_visible(false);
    profile_bar.append(&save_button);
    *model.save_ui.borrow_mut() = Some(SaveUi {
        save: save_button,
        revert: revert_button,
        profile_menu: profile_menu.clone(),
    });
    // The output and what the profile does there read as one control: the
    // output picker, whose dot lights while this profile plays there, and
    // the action that applies or removes it. A/B lives in the playback dock.
    let device_slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    device_slot.append(&device_drop);
    let output_group = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    output_group.add_css_class("output-group");
    output_group.set_valign(gtk::Align::Center);
    output_group.append(&device_slot);
    output_group.append(&assign_button);
    header.pack_start(&output_group);
    header.pack_start(&header_status);
    profile_popover_box.append(&name_entry);
    profile_popover_box.append(&profile_status);
    if let Some(ui) = model.save_ui.borrow().as_ref() {
        profile_popover_box.append(&ui.revert);
    }
    profile_popover_box.append(&profile_scroll);
    profile_buttons.add_css_class("bank-actions");
    profile_popover_box.append(&profile_buttons);

    // The graph is the instrument; the selected band's panel floats on it.
    let graph = graph::response_graph(
        model.analysis.clone(),
        model.document.clone(),
        model.selected_filter.clone(),
        model.overlay.clone(),
    );
    graph.set_focusable(true);
    graph.set_focus_on_click(true);
    graph.set_accessible_role(gtk::AccessibleRole::Group);
    graph.add_css_class("response-graph");
    graph.update_property(&[
        gtk::accessible::Property::Label("Frequency response graph"),
        gtk::accessible::Property::Description(
            "Logarithmic 20 hertz to 20 kilohertz response. The decibel range widens to fit the EQ unless View settings fix it. Double-click empty graph space to add a filter. Up and Down change the selected filter's gain by 0.1 decibels, or 1 with Shift; Left and Right change its frequency, or its Q with Shift.",
        ),
    ]);
    graph.set_vexpand(true);
    // With filters or the engine off, dim the graph: what it shows is not what plays.
    let dim_graph = {
        let graph = graph.clone();
        let device_bypass = device_bypass.clone();
        let global_bypass = global_bypass.clone();
        move || {
            if device_bypass.is_active() && global_bypass.is_active() {
                graph.remove_css_class("bypassed");
            } else {
                graph.add_css_class("bypassed");
            }
        }
    };
    dim_graph();
    let dim_graph = Rc::new(dim_graph);
    for button in [&device_bypass, &global_bypass] {
        let dim_graph = dim_graph.clone();
        button.connect_active_notify(move |_| dim_graph());
    }
    let graph_overlay = gtk::Overlay::new();
    graph_overlay.add_css_class("graph-stage");
    graph_overlay.set_child(Some(&graph));
    let analysis_label = gtk::Label::new(Some("AUTO PREAMP —"));
    analysis_label.add_css_class("readouts");
    analysis_label.set_halign(gtk::Align::End);
    *model.analysis_label.borrow_mut() = Some(analysis_label.clone());
    let compact_latency = gtk::Label::new(None);
    compact_latency.add_css_class("readouts");
    compact_latency.set_halign(gtk::Align::End);
    compact_latency.set_visible(false);
    let compact_latency_slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    compact_latency_slot.set_halign(gtk::Align::End);
    compact_latency_slot.set_visible(false);
    compact_latency_slot.append(&compact_latency);
    let readouts_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
    readouts_box.set_halign(gtk::Align::End);
    readouts_box.set_valign(gtk::Align::Start);
    readouts_box.set_margin_end(30);
    readouts_box.set_margin_top(graph::TOP as i32);
    readouts_box.set_can_target(false);
    readouts_box.append(&analysis_label);
    readouts_box.append(&compact_latency_slot);
    graph_overlay.add_overlay(&readouts_box);
    let status = gtk::Label::new(Some("Ready"));
    status.set_xalign(0.0);
    status.set_wrap(true);
    status.add_css_class("console-status");
    let curve_context = gtk::Label::new(None);
    curve_context.set_wrap(true);
    curve_context.set_xalign(0.0);
    curve_context.add_css_class("level-code");
    curve_context.set_visible(false);
    *model.curve_context.borrow_mut() = Some(curve_context.clone());
    let notes = gtk::Box::new(gtk::Orientation::Vertical, 2);
    notes.set_halign(gtk::Align::Start);
    notes.set_can_target(false);
    // The header already shows the route; status shows only when it has news.
    device_state.set_visible(false);
    notes.append(&device_state);
    status.connect_label_notify(|label| {
        let text = label.text();
        label.set_visible(!text.is_empty() && text != "Ready");
    });
    status.set_visible(false);
    notes.append(&status);
    notes.append(&curve_context);
    // An empty notes box would still take the dock's row spacing.
    let sync_notes = {
        let notes = notes.clone();
        move || {
            let mut child = notes.first_child();
            let mut any = false;
            while let Some(widget) = child {
                any |= widget.is_visible();
                child = widget.next_sibling();
            }
            notes.set_visible(any);
        }
    };
    sync_notes();
    for note in [
        device_state.upcast_ref::<gtk::Widget>(),
        status.upcast_ref(),
        curve_context.upcast_ref(),
    ] {
        let sync_notes = sync_notes.clone();
        note.connect_visible_notify(move |_| sync_notes());
    }
    // The bottom of the plot holds the status notes and, under them, the
    // playback controls (bypass, tone, volume, output). Both float over the
    // graph inside its axes, leaving the footer's width to the band chips.
    let plot_foot = gtk::Box::new(gtk::Orientation::Vertical, 8);
    plot_foot.set_halign(gtk::Align::Start);
    plot_foot.set_valign(gtk::Align::End);
    // Inset from the plot's left and bottom axes by the same gap.
    const DOCK_INSET: i32 = 16;
    plot_foot.set_margin_start(graph::LEFT as i32 + DOCK_INSET);
    plot_foot.set_margin_end(graph::RIGHT as i32 + 8);
    plot_foot.set_margin_bottom(graph::BOTTOM as i32 + DOCK_INSET);
    plot_foot.append(&notes);
    plot_foot.add_css_class(band_panel::PANEL_FLOOR_CLASS);
    plot_foot.add_css_class("plot-dock");
    graph_overlay.add_overlay(&plot_foot);
    header_status.set_markup(&header_markup(&engine_status, &model));
    header_status.set_tooltip_text(Some(&engine_tooltip_for(&engine_status, &model)));
    update_compact_output_latency(&compact_latency, &engine_status, &model);

    let output = knob::LabeledKnob::new(
        knob::Knob::new(-24.0, 24.0, 0.0, knob::Taper::Linear, true),
        "Output",
        |value| signed_db(value, 1),
    );
    output.knob.set_tooltip_text(Some(
        "Fine-tune the perceptually matched preamp; safety attenuation still prevents clipping",
    ));
    let trim = output.knob.clone();
    let (tone_page, tone_ui) = build_tone_page();
    let (graph_listen, graph_tone) = build_graph_tone(&tone_ui);
    let listen_play = graph_tone.play.clone();
    *model.graph_tone.borrow_mut() = Some(graph_tone);

    let text_view = gtk::TextView::new();
    text_view.set_monospace(true);
    text_view.set_wrap_mode(gtk::WrapMode::None);
    text_view.buffer().set_enable_undo(true);
    let text_scroll = gtk::ScrolledWindow::builder()
        .min_content_height(160)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .child(&text_view)
        .build();
    text_scroll.add_css_class("code-editor");
    let main_stack = gtk::Stack::new();
    main_stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    main_stack.set_transition_duration(120);
    // The graph, with room under it for the playback dock on narrow windows.
    let graph_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    graph_overlay.set_vexpand(true);
    graph_page.append(&graph_overlay);
    main_stack.add_named(&graph_page, Some("graph"));
    let text_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    text_page.add_css_class("text-page");
    text_scroll.set_vexpand(true);
    text_page.append(&text_scroll);
    main_stack.add_named(&text_page, Some("text"));

    // Band chips select bands; the panel on the graph edits them. They have
    // the footer to themselves apart from the knobs, wrap onto more rows as
    // bands are added, and scroll only past three rows.
    let filter_list = gtk::FlowBox::new();
    filter_list.set_orientation(gtk::Orientation::Horizontal);
    filter_list.set_min_children_per_line(1);
    filter_list.set_max_children_per_line(64);
    filter_list.set_selection_mode(gtk::SelectionMode::None);
    // Equal chips line up in columns, row under row.
    filter_list.set_homogeneous(true);
    filter_list.set_column_spacing(BAND_CHIP_SPACING as u32);
    filter_list.set_row_spacing(BAND_CHIP_SPACING as u32);
    filter_list.set_valign(gtk::Align::Start);
    filter_list.set_halign(gtk::Align::Start);
    filter_list.add_css_class("band-chips");
    let chips_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .propagate_natural_height(true)
        .min_content_height(BAND_CHIP_HEIGHT)
        .max_content_height(3 * BAND_CHIP_HEIGHT + 2 * BAND_CHIP_SPACING)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .child(&filter_list)
        .build();
    let add_filter_button = gtk::Button::from_icon_name("list-add-symbolic");
    add_filter_button.add_css_class("band-chip");
    add_filter_button.add_css_class("add");
    add_filter_button.set_valign(gtk::Align::Center);
    add_filter_button.set_tooltip_text(Some("Add band"));
    add_filter_button.update_property(&[gtk::accessible::Property::Label("Add band")]);
    build_band_editor(
        &model,
        &text_view.buffer(),
        &graph,
        &filter_list,
        &graph_overlay,
        &add_filter_button,
    );

    // The impulse response menu, in the same kit as Curves: what is loaded,
    // which ears it feeds, then the file actions.
    let convolution_page = menu::panel("Impulse response", None);
    let convolution_file = menu::section(&convolution_page, "FILE");
    let convolution_file_name = menu::status(&convolution_file);
    convolution_file_name.set_text("None loaded");
    // A path can be long; show its ends and keep the help text whole.
    let convolution_file_path = menu::help(&convolution_file, "");
    convolution_file_path.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    convolution_file_path.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    convolution_file_path.set_lines(3);
    let convolution_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    convolution_actions.set_margin_top(8);
    let choose_convolution = gtk::Button::with_label("CHOOSE FILE…");
    choose_convolution.add_css_class("menu-primary");
    choose_convolution.set_hexpand(true);
    choose_convolution
        .update_property(&[gtk::accessible::Property::Label("Choose impulse response")]);
    let remove_convolution = gtk::Button::with_label("REMOVE");
    remove_convolution.add_css_class("menu-secondary");
    remove_convolution.set_sensitive(false);
    remove_convolution
        .update_property(&[gtk::accessible::Property::Label("Remove impulse response")]);
    for button in [&choose_convolution, &remove_convolution] {
        button.reset_relation(gtk::AccessibleRelation::LabelledBy);
    }
    convolution_actions.append(&choose_convolution);
    convolution_actions.append(&remove_convolution);
    convolution_file.append(&convolution_actions);
    // Which ears it feeds matters only once one is loaded.
    let convolution_channel_section = menu::section(&convolution_page, "OUTPUT CHANNELS");
    let convolution_channels = gtk::StringList::new(&["All", "Left", "Right"]);
    let convolution_channel = gtk::DropDown::new(Some(convolution_channels), gtk::Expression::NONE);
    convolution_channel.set_selected(0);
    convolution_channel.set_hexpand(true);
    convolution_channel.update_property(&[gtk::accessible::Property::Label("Output channels")]);
    convolution_channel_section.append(&convolution_channel);
    convolution_channel_section.set_visible(false);
    remove_convolution
        .bind_property("sensitive", &convolution_channel_section, "visible")
        .sync_create()
        .build();
    let convolution_actions_section = menu::section(&convolution_page, "WITH THE EQ");
    menu::help(
        &convolution_actions_section,
        "Parametric filters and GraphicEQ apply on top of the impulse response, per ear.",
    );
    let ir_popover = gtk::Popover::new();
    ir_popover.add_css_class("menu-popover");
    ir_popover.set_child(Some(&convolution_page));
    let ir_menu = gtk::MenuButton::new();
    ir_menu.set_label("IR");
    ir_menu.set_popover(Some(&ir_popover));
    ir_menu.add_css_class("layer-button");
    ir_menu.set_tooltip_text(Some("Impulse response"));
    ir_menu.update_property(&[gtk::accessible::Property::Label("Impulse response")]);
    // Graph or text, as a symbol, as on Android.
    let text_toggle = glyph::view_toggle();
    text_toggle.add_css_class("view-toggle");
    text_toggle.set_valign(gtk::Align::Center);
    text_toggle.connect_toggled({
        let stack = main_stack.clone();
        let text_view = text_view.clone();
        let graph = graph.clone();
        move |button| {
            stack.set_visible_child_name(if button.is_active() { "text" } else { "graph" });
            // Land where the typing or arrow keys go next.
            if button.is_active() {
                text_view.grab_focus();
            } else {
                graph.grab_focus();
            }
        }
    });
    curves_ui.menu.add_css_class("layer-button");
    // What else the graph draws: the target and measurement, and the
    // impulse response. They sit over the plot's top left and open down.
    let layers = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    layers.add_css_class("graph-layers");
    layers.add_css_class(band_panel::PANEL_CEILING_CLASS);
    layers.set_halign(gtk::Align::Start);
    layers.set_valign(gtk::Align::Start);
    layers.set_margin_start(graph::LEFT as i32);
    layers.set_margin_top(12);
    layers.append(&curves_ui.menu);
    layers.append(&ir_menu);
    graph_overlay.add_overlay(&layers);
    // On a window too short for both, the band panel covers these buttons
    // instead of showing through them.
    layers.insert_after(&graph_overlay, graph_overlay.child().as_ref());
    view_settings::attach(&graph_overlay, &graph);
    // The curve legend continues the row, after the buttons.
    layers.connect_map({
        let model = model.clone();
        let graph = graph.clone();
        move |layers| {
            let layers = layers.clone();
            let model = model.clone();
            let graph = graph.clone();
            gtk::glib::idle_add_local_once(move || {
                model.overlay.borrow_mut().legend_left =
                    (layers.margin_start() + layers.width()) as f64;
                graph.queue_draw();
            });
        }
    });
    let reset_filters_button = gtk::Button::with_label("Flatten all bands");
    reset_filters_button.add_css_class("popover-action");
    reset_filters_button.set_tooltip_text(Some(
        "Flatten every parametric band to 0 dB without changing its frequency or Q",
    ));
    profile_popover_box.append(&reset_filters_button);
    // The IR button lights while the open profile has an impulse response.
    let sync_tabs: Rc<dyn Fn()> = Rc::new({
        let model = Rc::downgrade(&model);
        let ir_menu = ir_menu.clone();
        move || {
            let has_ir = model.upgrade().is_some_and(|model| {
                model
                    .document
                    .borrow()
                    .as_ref()
                    .is_some_and(|document| !document.convolutions.is_empty())
            });
            if has_ir {
                ir_menu.add_css_class("on");
            } else {
                ir_menu.remove_css_class("on");
            }
        }
    });
    let convolution_ui = ConvolutionUi {
        file_name: convolution_file_name,
        file_path: convolution_file_path,
        channel: convolution_channel,
        choose: choose_convolution,
        remove: remove_convolution,
        syncing: Rc::new(Cell::new(false)),
        layout: Rc::new(Cell::new(None)),
        sync_tabs: sync_tabs.clone(),
    };

    // Listening: the toggle plays a tone at the graph's tone line; its menu
    // holds the sweep, signal, and one-click corrections.
    let listen_box = gtk::Box::new(gtk::Orientation::Vertical, 12);
    listen_box.set_size_request(400, -1);
    listen_box.append(&graph_listen);
    // TONE GEN in the footer plays and stops; the page's own button would repeat it.
    tone_ui.play.set_visible(false);
    listen_box.append(&tone_page);
    let listen_popover = gtk::Popover::new();
    listen_popover.set_child(Some(&listen_box));
    let listen_menu = gtk::MenuButton::new();
    listen_menu.set_icon_name("pan-up-symbolic");
    listen_menu.set_popover(Some(&listen_popover));
    listen_menu.set_tooltip_text(Some("Sweep, signal, and corrections"));
    listen_menu.update_property(&[gtk::accessible::Property::Label("Sweep and signal")]);
    listen_play.add_css_class("footer-toggle");
    let listen_group = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    listen_group.add_css_class("linked");
    listen_group.add_css_class("listen-group");
    listen_group.set_valign(gtk::Align::Center);
    listen_group.append(&listen_play);
    listen_group.append(&listen_menu);
    let volume_ui = build_volume_controls(&model, &device_drop);

    // Playback controls float at the bottom left of the graph.
    // Wraps onto a second row when the graph is narrower than the dock.
    let plot_controls = adw::WrapBox::builder()
        .child_spacing(10)
        .line_spacing(8)
        .build();
    plot_controls.add_css_class("plot-controls");
    plot_controls.set_halign(gtk::Align::Start);
    plot_controls.append(&device_bypass);
    plot_controls.append(&listen_group);
    plot_controls.append(&volume_ui.menu);
    plot_controls.append(&comparison_ui.menu);
    // On narrow windows the output picker and its action move here from the
    // header. One box, so they wrap together.
    let dock_output = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    plot_controls.append(&dock_output);
    plot_foot.append(&plot_controls);
    // Footer, as on a plugin: the bands, then the macro knobs and the
    // secondary editors.
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    footer.add_css_class("footer");
    footer.append(&chips_scroll);
    let footer_end = gtk::Box::new(gtk::Orientation::Horizontal, 20);
    footer_end.set_valign(gtk::Align::Start);
    let macro_knobs = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    footer_end.append(&macro_knobs);
    footer_end.append(&text_toggle);
    footer.append(&footer_end);
    let editor_body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    main_stack.set_vexpand(true);
    editor_body.append(&main_stack);
    editor_body.append(&footer);
    toolbar.set_content(Some(&editor_body));
    let input_view = input_ui::build(&window);
    let workspaces = gtk::Stack::new();
    workspaces.set_transition_type(gtk::StackTransitionType::Crossfade);
    // Each view sets its own minimum width.
    workspaces.set_hhomogeneous(false);
    workspaces.add_titled(&toolbar, Some("output"), "Output");
    workspaces.add_titled(&input_view.root, Some("input"), "Input");
    output_switcher.set_stack(Some(&workspaces));
    let input_switcher = workspace_switcher();
    input_switcher.set_stack(Some(&workspaces));
    input_view.header.pack_start(&input_switcher);
    input_view.header.pack_start(&input_view.history);
    input_view.header.pack_start(&input_view.status);
    workspaces.connect_visible_child_name_notify({
        let model = model.clone();
        move |stack| {
            if stack.visible_child_name().as_deref() == Some("input")
                && let Some(tone) = model.graph_tone.borrow().as_ref()
            {
                tone.tone.play.set_active(false);
            }
        }
    });
    // A last resort for small screens and tiles: anything the breakpoints
    // can't fit scrolls instead of being cut off by the compositor.
    let fit = gtk::ScrolledWindow::builder()
        .child(&workspaces)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .build();
    window.set_size_request(360, 320);
    window.set_content(Some(&fit));

    // The status strip gives way first; narrow windows stack the footer.
    let crowded = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        1180.0,
        adw::LengthUnit::Px,
    ));
    // Below about 1010 px the horizontal footer no longer fits, so it stacks;
    // the header then shortens the wordmark and drops the profile steppers,
    // but undo, redo and the appearance menu stay reachable at every width.
    // Only one breakpoint applies at a time, so each carries all its setters.
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        1010.0,
        adw::LengthUnit::Px,
    ));
    let compact = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        820.0,
        adw::LengthUnit::Px,
    ));
    // Below 720 px the profile controls get a row under the header, and the
    // footer always stacks.
    let tiny = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        720.0,
        adw::LengthUnit::Px,
    ));
    tiny.connect_apply({
        let profile_bar = profile_bar.clone();
        let profile_slot = profile_slot.clone();
        let profile_row = profile_row.clone();
        move |_| {
            if profile_bar.parent().as_ref() == Some(profile_slot.upcast_ref()) {
                profile_slot.remove(&profile_bar);
                profile_row.append(&profile_bar);
            }
        }
    });
    tiny.connect_unapply({
        let profile_bar = profile_bar.clone();
        let profile_slot = profile_slot.clone();
        let profile_row = profile_row.clone();
        move |_| {
            if profile_bar.parent().as_ref() == Some(profile_row.upcast_ref()) {
                profile_row.remove(&profile_bar);
                profile_slot.append(&profile_bar);
            }
        }
    });
    tiny.add_setter(&profile_slot, "visible", Some(&false.to_value()));
    tiny.add_setter(&profile_row, "visible", Some(&true.to_value()));
    for widget in [
        profile_bar.upcast_ref::<gtk::Widget>(),
        preset.upcast_ref(),
        profile_menu.upcast_ref(),
    ] {
        tiny.add_setter(widget, "hexpand", Some(&true.to_value()));
    }
    tiny.add_setter(&input_view.status, "visible", Some(&false.to_value()));
    tiny.add_setter(&footer_end, "spacing", Some(&12.to_value()));
    tiny.add_setter(&macro_knobs, "spacing", Some(&8.to_value()));
    for breakpoint in [&crowded, &narrow, &compact, &tiny] {
        breakpoint.add_setter(&header_status, "visible", Some(&false.to_value()));
        breakpoint.add_setter(&update_caption, "visible", Some(&false.to_value()));
        breakpoint.add_setter(&compact_latency_slot, "visible", Some(&true.to_value()));
    }
    // The footer stacks the band chips over the knobs on narrow windows,
    // but only when there's height to spare; short windows keep one row.
    // Checked each frame, because a tiled resize doesn't always notify the
    // window's size properties; it only acts when the size changed.
    let last_size = Cell::new((0, 0));
    footer.add_tick_callback({
        let window = window.downgrade();
        move |footer, _| {
            let Some(window) = window.upgrade() else {
                return gtk::glib::ControlFlow::Break;
            };
            let size = (window.width(), window.height());
            if size != last_size.get() && size.0 > 0 {
                last_size.set(size);
                let (width, height) = size;
                let stacked = width <= 1010 && (height >= 700 || width <= 520);
                footer.set_orientation(if stacked {
                    gtk::Orientation::Vertical
                } else {
                    gtk::Orientation::Horizontal
                });
            }
            gtk::glib::ControlFlow::Continue
        }
    });
    for breakpoint in [&compact, &tiny] {
        breakpoint.add_setter(&brand, "visible-child-name", Some(&"monogram".to_value()));
        breakpoint.add_setter(
            &input_view.brand,
            "visible-child-name",
            Some(&"monogram".to_value()),
        );
    }
    // Narrow headers have no room for the output picker, so it joins the
    // playback dock until the window widens again.
    for breakpoint in [&narrow, &compact, &tiny] {
        breakpoint.connect_apply({
            let device_slot = device_slot.clone();
            let dock_output = dock_output.clone();
            let device_drop = device_drop.clone();
            move |_| {
                if device_drop.parent().as_ref() == Some(device_slot.upcast_ref()) {
                    device_slot.remove(&device_drop);
                    dock_output.append(&device_drop);
                }
            }
        });
        breakpoint.connect_unapply({
            let device_slot = device_slot.clone();
            let dock_output = dock_output.clone();
            let device_drop = device_drop.clone();
            move |_| {
                if device_drop.parent().as_ref() == Some(dock_output.upcast_ref()) {
                    dock_output.remove(&device_drop);
                    device_slot.append(&device_drop);
                }
            }
        });
        // With the picker in the dock, the header keeps just the action, which
        // leaves room for Save.
        breakpoint.add_setter(&device_slot, "visible", Some(&false.to_value()));
    }
    // A narrow graph has no room to spare, so the dock gets its own row
    // under it instead of covering the curve.
    for breakpoint in [&compact, &tiny] {
        breakpoint.connect_apply({
            let graph_overlay = graph_overlay.clone();
            let graph_page = graph_page.clone();
            let plot_foot = plot_foot.clone();
            move |_| {
                if plot_foot.parent().as_ref() == Some(graph_overlay.upcast_ref()) {
                    graph_overlay.remove_overlay(&plot_foot);
                    graph_page.append(&plot_foot);
                    plot_foot.add_css_class("docked");
                }
            }
        });
        breakpoint.connect_unapply({
            let graph_overlay = graph_overlay.clone();
            let graph_page = graph_page.clone();
            let plot_foot = plot_foot.clone();
            move |_| {
                if plot_foot.parent().as_ref() == Some(graph_page.upcast_ref()) {
                    graph_page.remove(&plot_foot);
                    graph_overlay.add_overlay(&plot_foot);
                    // Back under the band panel, not over it.
                    plot_foot.insert_after(&graph_overlay, graph_overlay.child().as_ref());
                    plot_foot.remove_css_class("docked");
                }
            }
        });
        breakpoint.add_setter(&plot_controls, "child-spacing", Some(&6.to_value()));
        breakpoint.add_setter(&plot_foot, "margin-start", Some(&22.to_value()));
        breakpoint.add_setter(&plot_foot, "margin-end", Some(&22.to_value()));
        breakpoint.add_setter(&plot_foot, "margin-bottom", Some(&14.to_value()));
    }
    // The narrowest header also hands the output's action to the dock, so
    // the picker and Apply/Unassign stay side by side.
    for breakpoint in [&compact, &tiny] {
        breakpoint.connect_apply({
            let output_group = output_group.clone();
            let dock_output = dock_output.clone();
            let assign_button = assign_button.clone();
            move |_| {
                if assign_button.parent().as_ref() == Some(output_group.upcast_ref()) {
                    output_group.remove(&assign_button);
                    dock_output.append(&assign_button);
                }
            }
        });
        breakpoint.connect_unapply({
            let output_group = output_group.clone();
            let dock_output = dock_output.clone();
            let assign_button = assign_button.clone();
            move |_| {
                if assign_button.parent().as_ref() == Some(dock_output.upcast_ref()) {
                    dock_output.remove(&assign_button);
                    output_group.append(&assign_button);
                }
            }
        });
        breakpoint.add_setter(&output_group, "visible", Some(&false.to_value()));
    }
    window.add_breakpoint(crowded);
    window.add_breakpoint(narrow);
    window.add_breakpoint(compact);
    window.add_breakpoint(tiny);
    profile_list.connect_row_activated({
        let popover = profile_popover.clone();
        move |_, _| popover.popdown()
    });

    let listening_controls = build_listening_controls(
        &window,
        &model,
        &text_view.buffer(),
        &filter_list,
        &graph,
        &trim,
        &status,
    );
    history_box.append(&listening_controls.undo);
    history_box.append(&listening_controls.redo);
    // A/B: the starting sound first, then the profile comparison bank.
    if let Some(comparison_box) = comparison_ui
        .stack
        .parent()
        .and_then(|section| section.parent())
        .and_downcast::<gtk::Box>()
    {
        let reference = gtk::Box::new(gtk::Orientation::Vertical, 4);
        reference.add_css_class("menu-section");
        let caption = gtk::Label::new(Some("STARTING SOUND"));
        caption.add_css_class("menu-caption");
        caption.set_xalign(0.0);
        reference.append(&caption);
        menu::help(
            &reference,
            "The sound you started from, at a matched level.",
        );
        let reference_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        reference_row.set_homogeneous(true);
        reference_row.set_margin_top(6);
        reference_row.append(&listening_controls.reference);
        reference_row.append(&listening_controls.capture);
        reference.append(&reference_row);
        // After the panel's title row.
        comparison_box.insert_child_after(&reference, comparison_box.first_child().as_ref());
    }
    macro_knobs.append(&listening_controls.bass.root);
    macro_knobs.append(&listening_controls.tilt.root);
    macro_knobs.append(&output.root);
    macro_knobs.append(&listening_controls.manual_preamp);
    // Woken by the worker as each preview or save finishes; idle otherwise.
    // The loop ends when the worker shuts down with the window.
    gtk::glib::spawn_future_local({
        let model = model.clone();
        let graph = graph.clone();
        let analysis_label = analysis_label.clone();
        let status = status.clone();
        let ready = model.live_worker.ready();
        async move {
            while ready.recv().await.is_ok() {
                for result in model.live_worker.completions() {
                    if result.id.is_empty() {
                        if let Some(listener) = model.graph_tone.borrow().as_ref() {
                            listener.tone.play.set_active(false);
                        }
                        if let Some(error) = result.error {
                            status.set_text(&error);
                        }
                        continue;
                    }
                    let current = model.current_id.borrow().as_deref() == Some(&result.id)
                        && result.revision == model.live_revision.get();
                    if let Some(saved) = &result.saved
                        && let Some(profile) = model
                            .profiles
                            .borrow_mut()
                            .iter_mut()
                            .find(|p| p.id == saved.id && p.sync_base == saved.sync_base)
                    {
                        if profile.name != saved.name {
                            model.bank_names_dirty.set(true);
                        }
                        *profile = saved.clone();
                    }
                    if current {
                        if result.saved.is_some() {
                            refresh_dirty(&model);
                        }
                        if result.saved.is_some() && model.bank_names_dirty.replace(false) {
                            resort_profiles(&model);
                        }
                        if let Some(error) = result.error {
                            status.set_text(&error);
                        } else if result.saved.is_some() {
                            status.set_text(if model.tone_hold.get().is_some() {
                                "Saved and applied · level held for the tone"
                            } else {
                                "Saved and applied · comparison level matched"
                            });
                        }
                        if let Some(analysis) = result.analysis {
                            store_service_analysis(&model, analysis, &analysis_label);
                            graph.queue_draw();
                        }
                    }
                    if result.attempted_save {
                        let continuation = model.after_save.borrow_mut().take();
                        if let Some(then) = continuation {
                            then(current && result.saved.is_some() && !model.unsaved.get());
                        }
                    }
                }
            }
        }
    });
    let preview_timer = gtk::glib::timeout_add_seconds_local(2, {
        let model = model.clone();
        move || {
            // Renews the live preview; only Save writes the profile.
            if model.current_id.borrow().is_some() {
                submit_live(&model, false);
            }
            gtk::glib::ControlFlow::Continue
        }
    });
    model.tasks.track(preview_timer);
    window.connect_close_request({
        let model = model.clone();
        let window = window.clone();
        let status = status.clone();
        let input_view = input_view.clone();
        let workspaces = workspaces.clone();
        move |_| {
            if !input_view.flush() {
                workspaces.set_visible_child_name("input");
                return gtk::glib::Propagation::Stop;
            }
            if model.tasks.is_closed() {
                return gtk::glib::Propagation::Proceed;
            }
            // Unsaved edits: ask first, then close again with the answer.
            if model.unsaved.get() && !model.close_confirmed.get() {
                let window = window.clone();
                let callback = model.clone();
                confirm_unsaved(&model, &window.clone(), move |proceed| {
                    if proceed {
                        callback.close_confirmed.set(true);
                        window.close();
                    }
                });
                return gtk::glib::Propagation::Stop;
            }
            if let Some(timer) = model.pending_checkpoint.borrow_mut().take() {
                timer.remove();
            }
            if let Some(timer) = model.pending_live.borrow_mut().take() {
                timer.remove();
            }
            model.live_worker.stop_tone();
            if !model.live_worker.flush() {
                status.set_text("Changes are still waiting to save. Try closing again when the audio service is ready.");
                model.close_confirmed.set(false);
                return gtk::glib::Propagation::Stop;
            }
            let save_error = model
                .live_worker
                .completions()
                .into_iter()
                .filter(|result| model.current_id.borrow().as_deref() == Some(&result.id))
                .find_map(|result| result.error);
            if let Some(error) = save_error {
                status.set_text(&format!("Changes could not be saved. {error}"));
                model.close_confirmed.set(false);
                return gtk::glib::Propagation::Stop;
            }
            if let Some(id) = model.current_id.borrow().as_ref() {
                let _ = model.client.end_preview(id);
            }
            model.stop_editor();
            gtk::glib::Propagation::Proceed
        }
    });
    window.connect_destroy({
        let model = model.clone();
        move |_| {
            input_view.close();
            model.stop_editor();
        }
    });

    *model.live.borrow_mut() = Some(LiveIndicators {
        profile_status,
        output_status,
        profile_list: profile_list.clone(),
        device_drop: device_drop.clone(),
        profile_tile: preset.clone(),
        menus: vec![
            profile_menu.clone(),
            listen_menu.clone(),
            ir_menu.clone(),
            curves_ui.menu.clone(),
            comparison_ui.menu.clone(),
        ],
    });
    // Seen in the capture phase, before any widget can consume the event.
    let input_watch = gtk::EventControllerLegacy::new();
    input_watch.set_propagation_phase(gtk::PropagationPhase::Capture);
    input_watch.connect_event({
        let model = model.clone();
        move |_, event| {
            if matches!(
                event.event_type(),
                gtk::gdk::EventType::ButtonPress
                    | gtk::gdk::EventType::KeyPress
                    | gtk::gdk::EventType::Scroll
                    | gtk::gdk::EventType::TouchBegin
            ) {
                model.last_input.set(Some(std::time::Instant::now()));
            }
            gtk::glib::Propagation::Proceed
        }
    });
    window.add_controller(input_watch);
    repopulate_profiles(&profile_list, &model);
    wire_actions(
        &window,
        &model,
        &profile_list,
        &filter_list,
        &text_view,
        &name_entry,
        &analysis_label,
        &graph,
        &status,
        &profile_menu,
        &profile_popover,
        &device_drop,
        &device_state,
        &add_button,
        &header_add_profile,
        &add_filter_button,
        &reset_filters_button,
        &convolution_ui,
        &import_button,
        &duplicate_button,
        &export_button,
        &delete_button,
        &assign_button,
        &device_bypass,
        &global_bypass,
        &comparison_ui,
        &trim,
    );
    wire_curves(&window, &model, &curves_ui, &graph, &status);
    wire_target_adjustment(&model, &curves_ui, &graph, &status);
    wire_bass_fit(
        &model,
        &curves_ui,
        &filter_list,
        &text_view,
        &analysis_label,
        &graph,
        &status,
    );
    wire_tone(
        &window,
        &model,
        &tone_ui,
        &device_drop,
        &filter_list,
        &text_view,
        &analysis_label,
        &graph,
        &status,
    );
    // The text editor covers the graph, so its tone line stops with it.
    main_stack.connect_visible_child_name_notify({
        let tone = tone_ui.clone();
        move |stack| {
            if stack.visible_child_name().as_deref() != Some("graph") {
                tone.play.set_active(false);
            }
        }
    });
    let poll_timer = gtk::glib::timeout_add_local(std::time::Duration::from_secs(2), {
        let model = model.clone();
        let strings = device_strings.clone();
        let drop = device_drop.clone();
        let state = device_state.clone();
        let assign = assign_button.clone();
        let bypass = device_bypass.clone();
        let engine = global_bypass.clone();
        let engine_readout = header_status.clone();
        let compact_latency = compact_latency.clone();
        let comparison_ui = comparison_ui.clone();
        let profile_list = profile_list.clone();
        let volume_ui = volume_ui.clone();
        let sync_generation = Cell::new(None::<u64>);
        let comparison_inputs = RefCell::new(None);
        move || {
            let Some(poll) = model.live_worker.take_poll() else {
                return gtk::glib::ControlFlow::Continue;
            };
            let poll = match poll {
                Ok(poll) => poll,
                Err(error) => {
                    engine_readout.set_text("Audio service unavailable");
                    engine_readout.set_tooltip_text(Some(&error));
                    compact_latency.set_visible(false);
                    engine.set_sensitive(false);
                    return gtk::glib::ControlFlow::Continue;
                }
            };
            *model.service_status.borrow_mut() = poll.status.clone();
            {
                let devices = poll.devices;
                if let Some(index) = device_focus_target(&model.devices.borrow(), &devices) {
                    *model.pending_focus.borrow_mut() = Some(devices[index].key.as_storage_key());
                }
                let (selected_key, old_identity) = {
                    let current = model.devices.borrow();
                    (
                        current
                            .get(drop.selected() as usize)
                            .map(|device| device.key.as_storage_key()),
                        current
                            .iter()
                            .map(|device| (device.key.as_storage_key(), device.description.clone()))
                            .collect::<Vec<_>>(),
                    )
                };
                let new_identity = devices
                    .iter()
                    .map(|device| (device.key.as_storage_key(), device.description.clone()))
                    .collect::<Vec<_>>();
                let list_changed = old_identity != new_identity;
                *model.devices.borrow_mut() = devices;
                if list_changed {
                    let names = new_identity
                        .iter()
                        .map(|(_, description)| description.as_str())
                        .collect::<Vec<_>>();
                    strings.splice(0, strings.n_items(), &names);
                    if let Some(key) = selected_key
                        && let Some(index) = model
                            .devices
                            .borrow()
                            .iter()
                            .position(|device| device.key.as_storage_key() == key)
                    {
                        model.restoring_device.set(true);
                        drop.set_selected(index as u32);
                        model.restoring_device.set(false);
                    }
                }
                *model.comparisons.borrow_mut() = poll.comparisons;
                apply_pending_focus(&model, &drop, &profile_list, true);
                update_device_controls(&model, &drop, &state, &assign, &bypass);
                // The candidate rows are an unsaved draft while this popover
                // is open. Rebuilding them on the health poll loses clicks
                // and can destroy the widget currently handling input.
                // Most polls change nothing, and rebuilding the rows then
                // would only burn CPU.
                let inputs = (
                    drop.selected(),
                    model.devices.borrow().clone(),
                    model.comparisons.borrow().clone(),
                    model
                        .profiles
                        .borrow()
                        .iter()
                        .map(|profile| (profile.id.clone(), profile.name.clone()))
                        .collect::<Vec<_>>(),
                );
                if !comparison_ui.menu.is_active()
                    && comparison_inputs.borrow().as_ref() != Some(&inputs)
                {
                    refresh_comparison_ui(&model, &drop, &comparison_ui);
                    *comparison_inputs.borrow_mut() = Some(inputs);
                }
            }
            let service_status = poll.status;
            // Account sync changed profiles on disk: show them, and reload the
            // open one unless it has edits of its own still to save.
            if let Some(generation) = service_status
                .get("sync_generation")
                .and_then(serde_json::Value::as_u64)
            {
                let seen = sync_generation.get();
                if seen.is_none() {
                    sync_generation.set(Some(generation));
                } else if seen != Some(generation)
                    && model.pending_checkpoint.borrow().is_none()
                    && !model.unsaved.get()
                    && !user_is_busy(&model)
                {
                    sync_generation.set(Some(generation));
                    let current = model.current_id.borrow().clone();
                    refresh_profiles(&model, &profile_list);
                    let index = current
                        .and_then(|id| model.profiles.borrow().iter().position(|p| p.id == id))
                        .unwrap_or(0);
                    if let Some(row) = profile_list.row_at_index(index as i32) {
                        profile_list.select_row(Some(&row));
                    }
                }
            }
            *volume_ui.status.borrow_mut() = service_status.clone();
            refresh_volume_ui(&model, &drop, &volume_ui);
            if let Some(engine_off) = service_status
                .get("global_bypass")
                .and_then(serde_json::Value::as_bool)
            {
                let engine_changed = model.engine_off.replace(engine_off) != engine_off;
                let markup = header_markup(&service_status, &model);
                if engine_readout.label() != markup {
                    engine_readout.set_markup(&markup);
                }
                let tooltip = engine_tooltip_for(&service_status, &model);
                if engine_readout.tooltip_text().as_deref() != Some(tooltip.as_str()) {
                    engine_readout.set_tooltip_text(Some(&tooltip));
                }
                update_compact_output_latency(&compact_latency, &service_status, &model);
                engine.set_sensitive(true);
                model.syncing_engine.set(true);
                engine.set_active(!engine_off);
                model.syncing_engine.set(false);
                if engine_changed {
                    update_live_indicators(&model);
                }
            } else {
                engine_readout
                    .set_markup("<span foreground='#ff7a1a'>AUDIO SERVICE UNAVAILABLE</span>");
                compact_latency.set_visible(false);
                engine.set_sensitive(false);
            }
            gtk::glib::ControlFlow::Continue
        }
    });
    model.tasks.track(poll_timer);
    // Open on the output desktop audio is using, with its profile in the editor.
    let preferred = preferred_device_index(&model.devices.borrow());
    if let Some(index) = preferred {
        device_drop.set_selected(index as u32);
    }
    focus_device_profile(&model, device_drop.selected(), &profile_list);
    if profile_list.selected_row().is_none()
        && let Some(row) = profile_list.row_at_index(0)
    {
        profile_list.select_row(Some(&row));
    }
    update_device_controls(
        &model,
        &device_drop,
        &device_state,
        &assign_button,
        &device_bypass,
    );
    refresh_comparison_ui(&model, &device_drop, &comparison_ui);
    install_comparison_shortcuts(
        &window,
        &model,
        &device_drop,
        &device_bypass,
        &comparison_ui,
    );
    install_editor_shortcut(&window, &text_toggle);
    window.present();
    graph.grab_focus();
}

#[allow(clippy::too_many_arguments)]
fn wire_actions(
    window: &adw::ApplicationWindow,
    model: &Rc<Model>,
    profile_list: &gtk::ListBox,
    filter_list: &gtk::FlowBox,
    text_view: &gtk::TextView,
    name_entry: &gtk::Entry,
    analysis_label: &gtk::Label,
    graph: &gtk::DrawingArea,
    status: &gtk::Label,
    profile_menu: &gtk::MenuButton,
    profile_popover: &gtk::Popover,
    device_drop: &gtk::DropDown,
    device_state: &gtk::Label,
    add: &gtk::Button,
    header_add_profile: &gtk::Button,
    add_filter: &gtk::Button,
    reset_filters: &gtk::Button,
    convolution_ui: &ConvolutionUi,
    import: &gtk::Button,
    duplicate: &gtk::Button,
    export: &gtk::Button,
    delete: &gtk::Button,
    assign: &gtk::Button,
    device_bypass: &gtk::ToggleButton,
    global_bypass: &gtk::ToggleButton,
    comparison_ui: &Rc<ComparisonUi>,
    trim: &knob::Knob,
) {
    let buffer = text_view.buffer();
    add_filter.connect_clicked({
        let model = model.clone();
        let buffer = buffer.clone();
        let list = filter_list.clone();
        let graph = graph.clone();
        let status = status.clone();
        let convolution_ui = convolution_ui.clone();
        move |_| {
            let (text, snapshot) = {
                let mut document = model.document.borrow_mut();
                let Some(document) = document.as_mut() else {
                    return;
                };
                if !can_add_filter(document, ChannelSelection::All) {
                    status.set_text("This profile already has 64 bands on one channel");
                    return;
                }
                document.graphic_eqs.clear();
                document.filters.push(Filter {
                    enabled: true,
                    kind: FilterKind::Peaking,
                    frequency: 1000.0,
                    gain_db: 0.0,
                    q: 1.0,
                    bandwidth: None,
                    channels: ChannelSelection::All,
                });
                model.selected_filter.set(Some(document.filters.len() - 1));
                (serialize_profile(document), document.clone())
            };
            set_editor_text(&model, &buffer, &text);
            rebuild_filter_list(&list, &snapshot, &model, &buffer, &graph);
            update_convolution_ui(&convolution_ui, &snapshot);
            graph.queue_draw();
        }
    });
    reset_filters.connect_clicked({
        let model = model.clone();
        let buffer = buffer.clone();
        let list = filter_list.clone();
        let graph = graph.clone();
        let convolution_ui = convolution_ui.clone();
        move |_| {
            let (text, snapshot) = {
                let mut document = model.document.borrow_mut();
                let Some(document) = document.as_mut() else {
                    return;
                };
                document.graphic_eqs.clear();
                for filter in &mut document.filters {
                    filter.gain_db = 0.0;
                }
                (serialize_profile(document), document.clone())
            };
            set_editor_text(&model, &buffer, &text);
            rebuild_filter_list(&list, &snapshot, &model, &buffer, &graph);
            update_convolution_ui(&convolution_ui, &snapshot);
            graph.queue_draw();
        }
    });
    convolution_ui.choose.connect_clicked({
        let model = model.clone();
        let buffer = buffer.clone();
        let list = filter_list.clone();
        let graph = graph.clone();
        let analysis_label = analysis_label.clone();
        let status = status.clone();
        let window = window.clone();
        let ui = convolution_ui.clone();
        move |_| {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("Impulse responses"));
            for pattern in [
                "*.wav", "*.WAV", "*.flac", "*.FLAC", "*.aif", "*.aiff", "*.ogg",
            ] {
                filter.add_pattern(pattern);
            }
            let chooser = gtk::FileDialog::builder()
                .title("Choose impulse response")
                .accept_label("Use impulse response")
                .default_filter(&filter)
                .build();
            let model = model.clone();
            let buffer = buffer.clone();
            let list = list.clone();
            let graph = graph.clone();
            let analysis_label = analysis_label.clone();
            let status = status.clone();
            let ui = ui.clone();
            chooser.open(Some(&window), gtk::gio::Cancellable::NONE, move |result| {
                let Ok(file) = result else {
                    return;
                };
                let Some(path) = file.path() else {
                    return;
                };
                let Some(id) = model.current_id.borrow().clone() else {
                    return;
                };
                let channel = match ui.channel.selected() {
                    1 => "L",
                    2 => "R",
                    _ => "ALL",
                };
                match model
                    .client
                    .set_convolution(&id, &path.display().to_string(), channel)
                {
                    Ok(profile) => {
                        if let Some(existing) = model
                            .profiles
                            .borrow_mut()
                            .iter_mut()
                            .find(|item| item.id == id)
                        {
                            *existing = profile.clone();
                        }
                        let document = parse_text(&profile.name, &profile.text);
                        ui.layout.set(profile.impulse_layout);
                        model.loading.set(true);
                        set_editor_text(&model, &buffer, &profile.text);
                        model.loading.set(false);
                        *model.document.borrow_mut() = Some(document.clone());
                        let initial = editing::Snapshot {
                            text: serialize_profile(&document),
                            trim: model.manual_trim.get(),
                        };
                        model.history.borrow_mut().reset(initial.clone());
                        *model.reference.borrow_mut() = Some(initial);
                        model.hear_reference.set(false);
                        sync_listening(&model);
                        model.selected_filter.set(None);
                        rebuild_filter_list(&list, &document, &model, &buffer, &graph);
                        update_convolution_ui(&ui, &document);
                        if let Ok(analysis) = model.client.analyze(&id) {
                            store_service_analysis(&model, analysis, &analysis_label);
                        }
                        graph.queue_draw();
                        status.set_text("Convolution active");
                    }
                    Err(error) => status.set_text(&error.to_string()),
                }
            });
        }
    });
    convolution_ui.channel.connect_selected_notify({
        let model = model.clone();
        let buffer = buffer.clone();
        let graph = graph.clone();
        let ui = convolution_ui.clone();
        move |drop| {
            if ui.syncing.get() {
                return;
            }
            let text = {
                let mut document = model.document.borrow_mut();
                let Some(document) = document.as_mut() else {
                    return;
                };
                let Some(convolution) = document.convolutions.first_mut() else {
                    return;
                };
                convolution.channels = match drop.selected() {
                    1 => ChannelSelection::Left,
                    2 => ChannelSelection::Right,
                    _ => ChannelSelection::All,
                };
                serialize_profile(document)
            };
            set_editor_text(&model, &buffer, &text);
            graph.queue_draw();
        }
    });
    convolution_ui.remove.connect_clicked({
        let model = model.clone();
        let buffer = buffer.clone();
        let list = filter_list.clone();
        let graph = graph.clone();
        let ui = convolution_ui.clone();
        move |_| {
            let (text, snapshot) = {
                let mut document = model.document.borrow_mut();
                let Some(document) = document.as_mut() else {
                    return;
                };
                document.convolutions.clear();
                (serialize_profile(document), document.clone())
            };
            set_editor_text(&model, &buffer, &text);
            rebuild_filter_list(&list, &snapshot, &model, &buffer, &graph);
            update_convolution_ui(&ui, &snapshot);
            graph.queue_draw();
        }
    });
    let reload = {
        let model = model.clone();
        let filter_list = filter_list.clone();
        let buffer = buffer.clone();
        let name_entry = name_entry.clone();
        let analysis_label = analysis_label.clone();
        let graph = graph.clone();
        let trim = trim.clone();
        let profile_menu = profile_menu.clone();
        let device_drop = device_drop.clone();
        let device_state = device_state.clone();
        let assign = assign.clone();
        let device_bypass = device_bypass.clone();
        let convolution_ui = convolution_ui.clone();
        move |index: usize| {
            load_profile(
                index,
                &model,
                &filter_list,
                &buffer,
                &name_entry,
                &analysis_label,
                &graph,
                &trim,
                &profile_menu,
                &convolution_ui,
            );
            update_device_controls(&model, &device_drop, &device_state, &assign, &device_bypass);
        }
    };
    let reload = Rc::new(reload);
    let reordering = model.clone();
    profile_list.connect_row_selected({
        let reload = reload.clone();
        let window = window.clone();
        move |list, row| {
            let model = &reordering;
            if model.reordering_profiles.get() {
                return;
            }
            let Some(row) = row else {
                return;
            };
            let index = row.index() as usize;
            // Leaving a profile with unsaved edits asks first; cancelling
            // puts the selection back without reloading the draft.
            let current = model.current_id.borrow().clone();
            let current_index = current.as_ref().and_then(|id| {
                model
                    .profiles
                    .borrow()
                    .iter()
                    .position(|profile| &profile.id == id)
            });
            if !model.unsaved.get() || current_index == Some(index) {
                reload(index);
                return;
            }
            let reload = reload.clone();
            let list = list.clone();
            let model = model.clone();
            confirm_unsaved(&model.clone(), &window, move |go| {
                if go {
                    reload(index);
                } else if let Some(row) = current_index.and_then(|i| list.row_at_index(i as i32)) {
                    model.reordering_profiles.set(true);
                    list.select_row(Some(&row));
                    model.reordering_profiles.set(false);
                }
            });
        }
    });
    // Save writes the open profile; Revert goes back to what was saved.
    if let Some(ui) = model.save_ui.borrow().as_ref() {
        ui.save.connect_clicked({
            let model = model.clone();
            move |_| save_profile(&model)
        });
        ui.revert.connect_clicked({
            let model = model.clone();
            let reload = reload.clone();
            let menu = ui.profile_menu.clone();
            move |_| {
                menu.popdown();
                let index = model.current_id.borrow().as_ref().and_then(|id| {
                    model
                        .profiles
                        .borrow()
                        .iter()
                        .position(|profile| &profile.id == id)
                });
                if let Some(index) = index {
                    reload(index);
                }
            }
        });
    }
    let save_shortcut = gtk::ShortcutController::new();
    save_shortcut.set_scope(gtk::ShortcutScope::Global);
    save_shortcut.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>s"),
        Some(gtk::CallbackAction::new({
            let model = model.clone();
            move |_, _| {
                save_profile(&model);
                gtk::glib::Propagation::Stop
            }
        })),
    ));
    window.add_controller(save_shortcut);
    profile_list.connect_row_activated({
        let profile_popover = profile_popover.clone();
        move |_, _| profile_popover.popdown()
    });

    buffer.connect_changed({
        let model = model.clone();
        let buffer = buffer.clone();
        let text_view = text_view.clone();
        let graph = graph.clone();
        let analysis_label = analysis_label.clone();
        let list = filter_list.clone();
        let name = name_entry.clone();
        let convolution_ui = convolution_ui.clone();
        move |_| {
            if model.loading.get() || model.syncing_text.get() {
                return;
            }
            let text = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), false)
                .to_string();
            let document = parse_text(name.text(), &text);
            if !document.is_activatable() {
                text_view.add_css_class("invalid-draft");
                return;
            }
            text_view.remove_css_class("invalid-draft");
            *model.document.borrow_mut() = Some(document.clone());
            let preview = preview_analysis(&model, &document);
            set_analysis_label(&analysis_label, &preview);
            *model.analysis.borrow_mut() = Some(preview);
            remember_edit(&model);
            schedule_live(&model);
            schedule_checkpoint(&model);
            rebuild_filter_list(&list, &document, &model, &buffer, &graph);
            update_convolution_ui(&convolution_ui, &document);
            graph.queue_draw();
        }
    });
    name_entry.connect_changed({
        let model = model.clone();
        let menu = profile_menu.clone();
        move |name| {
            if model.loading.get() {
                return;
            }
            model
                .live_revision
                .set(model.live_revision.get().wrapping_add(1));
            set_profile_menu_text(&menu, &name.text());
            if let Some(document) = model.document.borrow_mut().as_mut() {
                document.name = name.text().to_string();
            }
            refresh_dirty(&model);
            schedule_checkpoint(&model);
        }
    });

    for button in [add, header_add_profile] {
        button.connect_clicked({
            let model = model.clone();
            let list = profile_list.clone();
            let status = status.clone();
            move |_| match model.client.create("Untitled Profile") {
                Ok(created) => {
                    refresh_profiles(&model, &list);
                    let index = model
                        .profiles
                        .borrow()
                        .iter()
                        .position(|profile| profile.id == created.id);
                    if let Some(row) = index.and_then(|index| list.row_at_index(index as i32)) {
                        list.select_row(Some(&row));
                    }
                    status.set_text("New profile created");
                }
                Err(error) => status.set_text(&error.to_string()),
            }
        });
    }
    delete.connect_clicked({
        let model = model.clone();
        let list = profile_list.clone();
        let status = status.clone();
        move |_| {
            let current_id = model.current_id.borrow().clone();
            if let Some(id) = current_id {
                match model.client.delete(&id) {
                    Ok(()) => {
                        refresh_profiles(&model, &list);
                        if let Some(row) = list.row_at_index(0) {
                            list.select_row(Some(&row));
                        }
                        status.set_text("Profile deleted");
                    }
                    Err(error) => status.set_text(&error.to_string()),
                }
            }
        }
    });
    import.connect_clicked({
        let model = model.clone();
        let list = profile_list.clone();
        let window = window.clone();
        let status = status.clone();
        move |_| {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("Equalizer text profiles"));
            filter.add_pattern("*.txt");
            let chooser = gtk::FileDialog::builder()
                .title("Import EQ profile")
                .accept_label("Import")
                .default_filter(&filter)
                .build();
            let model = model.clone();
            let list = list.clone();
            let status = status.clone();
            chooser.open(Some(&window), gtk::gio::Cancellable::NONE, move |result| {
                if let Ok(file) = result
                    && let Some(path) = file.path()
                {
                    match model.client.import(&path.display().to_string()) {
                        Ok(imported) => {
                            refresh_profiles(&model, &list);
                            let index = model
                                .profiles
                                .borrow()
                                .iter()
                                .position(|profile| profile.id == imported.id);
                            if let Some(index) = index
                                && let Some(row) = list.row_at_index(index as i32)
                            {
                                list.select_row(Some(&row));
                            }
                            status.set_text("Profile imported");
                        }
                        Err(error) => status.set_text(&error.to_string()),
                    }
                }
            });
        }
    });
    duplicate.connect_clicked({
        let model = model.clone();
        let list = profile_list.clone();
        let status = status.clone();
        move |_| {
            let Some(id) = model.current_id.borrow().clone() else {
                return;
            };
            let Some(source) = model
                .profiles
                .borrow()
                .iter()
                .find(|profile| profile.id == id)
                .cloned()
            else {
                return;
            };
            match model.client.create(&format!("{} Copy", source.name)) {
                Ok(created) => match model.client.put(
                    &created.id,
                    &created.name,
                    &source.text,
                    source.manual_trim_db,
                ) {
                    Ok(_) => {
                        refresh_profiles(&model, &list);
                        let index = model
                            .profiles
                            .borrow()
                            .iter()
                            .position(|profile| profile.id == created.id);
                        if let Some(index) = index
                            && let Some(row) = list.row_at_index(index as i32)
                        {
                            list.select_row(Some(&row));
                        }
                        status.set_text("Profile duplicated");
                    }
                    Err(error) => {
                        let _ = model.client.delete(&created.id);
                        status.set_text(&error.to_string());
                    }
                },
                Err(error) => status.set_text(&error.to_string()),
            }
        }
    });
    export.connect_clicked({
        let model = model.clone();
        let window = window.clone();
        let status = status.clone();
        move |_| {
            let Some(id) = model.current_id.borrow().clone() else {
                return;
            };
            let Some(profile) = model
                .profiles
                .borrow()
                .iter()
                .find(|profile| profile.id == id)
                .cloned()
            else {
                return;
            };
            let dialog = gtk::FileDialog::builder()
                .title("Export EQ profile")
                .accept_label("Export")
                .initial_name(format!("{}.txt", profile.name.replace('/', "-")))
                .build();
            let model = model.clone();
            let status = status.clone();
            dialog.save(Some(&window), gtk::gio::Cancellable::NONE, move |result| {
                if let Ok(file) = result
                    && let Some(path) = file.path()
                {
                    match model
                        .client
                        .export(&profile.id, &path.display().to_string())
                    {
                        Ok(()) => status.set_text("Profile exported"),
                        Err(error) => status.set_text(&error.to_string()),
                    }
                }
            });
        }
    });
    assign.connect_clicked({
        let model = model.clone();
        let drop = device_drop.clone();
        let status = status.clone();
        let state = device_state.clone();
        let assign = assign.clone();
        let bypass = device_bypass.clone();
        let comparison_ui = comparison_ui.clone();
        move |_| {
            let index = drop.selected() as usize;
            let Some(device) = model.devices.borrow().get(index).cloned() else {
                return;
            };
            let Some(selected_profile) = model.current_id.borrow().clone() else {
                return;
            };
            let storage_key = device.key.as_storage_key();
            let engine_has_error = model.client.status().ok().is_some_and(|status| {
                status
                    .pointer("/engine/errors")
                    .and_then(|errors| errors.get(&storage_key))
                    .is_some()
            });
            let comparison_active = model
                .comparisons
                .borrow()
                .get(&storage_key)
                .is_some_and(|comparison| comparison.enabled);
            let unassigning = !engine_has_error
                && !comparison_active
                && device.assigned_profile.as_deref() == Some(&selected_profile);
            let profile = if unassigning { "" } else { &selected_profile };
            match model.client.assign(&storage_key, profile) {
                Ok(()) => {
                    let message = if unassigning {
                        format!("{} is now unassigned", device.description)
                    } else {
                        format!("Active on {}", device.description)
                    };
                    status.set_text(&message);
                    if let Ok(devices) = model.client.devices() {
                        *model.devices.borrow_mut() = devices;
                    }
                    if let Ok(comparisons) = model.client.comparisons() {
                        *model.comparisons.borrow_mut() = comparisons;
                    }
                    refresh_comparison_ui(&model, &drop, &comparison_ui);
                    update_device_controls(&model, &drop, &state, &assign, &bypass);
                }
                Err(error) => status.set_text(&error.to_string()),
            }
        }
    });
    device_drop.connect_selected_notify({
        let model = model.clone();
        let state = device_state.clone();
        let assign = assign.clone();
        let bypass = device_bypass.clone();
        let comparison_ui = comparison_ui.clone();
        let profile_list = profile_list.clone();
        move |drop| {
            if !model.restoring_device.get()
                && let Some(device) = model.devices.borrow().get(drop.selected() as usize)
            {
                *model.pending_focus.borrow_mut() = Some(device.key.as_storage_key());
            }
            // A restore comes from the poll or a focus change, which handle focus themselves.
            if !model.restoring_device.get() {
                apply_pending_focus(&model, drop, &profile_list, false);
            }
            update_device_controls(&model, drop, &state, &assign, &bypass);
            refresh_comparison_ui(&model, drop, &comparison_ui);
        }
    });
    comparison_ui.menu.connect_active_notify({
        let model = model.clone();
        let drop = device_drop.clone();
        let ui = comparison_ui.clone();
        move |menu| {
            if menu.is_active() {
                if let Ok(comparisons) = model.client.comparisons() {
                    *model.comparisons.borrow_mut() = comparisons;
                }
                refresh_comparison_ui(&model, &drop, &ui);
            }
        }
    });
    comparison_ui.edit.connect_clicked({
        let ui = comparison_ui.clone();
        move |_| {
            ui.stack.set_visible_child_name("setup");
            ui.status.set_text("Choose the profiles in this comparison");
        }
    });
    comparison_ui.save.connect_clicked({
        let model = model.clone();
        let drop = device_drop.clone();
        let ui = comparison_ui.clone();
        let state = device_state.clone();
        let assign = assign.clone();
        let bypass = device_bypass.clone();
        move |_| {
            let Some(device) = model
                .devices
                .borrow()
                .get(drop.selected() as usize)
                .cloned()
            else {
                return;
            };
            let selected = ui
                .checks
                .borrow()
                .iter()
                .filter(|(_, check)| check.is_active())
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>();
            match model
                .client
                .configure_comparison(&device.key.as_storage_key(), &selected)
            {
                Ok(comparison) => {
                    model
                        .comparisons
                        .borrow_mut()
                        .insert(device.key.as_storage_key(), comparison);
                    if let Ok(devices) = model.client.devices() {
                        *model.devices.borrow_mut() = devices;
                    }
                    refresh_comparison_ui(&model, &drop, &ui);
                    update_device_controls(&model, &drop, &state, &assign, &bypass);
                }
                Err(error) => ui.status.set_text(&error.to_string()),
            }
        }
    });
    comparison_ui.delete.connect_clicked({
        let model = model.clone();
        let drop = device_drop.clone();
        let ui = comparison_ui.clone();
        let state = device_state.clone();
        let assign = assign.clone();
        let bypass = device_bypass.clone();
        move |_| {
            let Some(device) = model
                .devices
                .borrow()
                .get(drop.selected() as usize)
                .cloned()
            else {
                return;
            };
            match model.client.delete_comparison(&device.key.as_storage_key()) {
                Ok(()) => {
                    model
                        .comparisons
                        .borrow_mut()
                        .remove(&device.key.as_storage_key());
                    refresh_comparison_ui(&model, &drop, &ui);
                    update_device_controls(&model, &drop, &state, &assign, &bypass);
                }
                Err(error) => ui.status.set_text(&error.to_string()),
            }
        }
    });
    device_bypass.connect_active_notify({
        let model = model.clone();
        let drop = device_drop.clone();
        let state = device_state.clone();
        let assign = assign.clone();
        let status = status.clone();
        move |switch| {
            if model.syncing_device.get() || model.pending_device_bypass.borrow().is_some() {
                return;
            }
            let device = {
                let devices = model.devices.borrow();
                devices.get(drop.selected() as usize).cloned()
            };
            if let Some(device) = device {
                let device_key = device.key.as_storage_key();
                let bypassed = !switch.is_active();
                *model.pending_device_bypass.borrow_mut() = Some(PendingDeviceBypass {
                    device_key: device_key.clone(),
                    bypassed,
                });
                state.set_text(if bypassed {
                    "Turning filters off…"
                } else {
                    "Turning filters on…"
                });
                switch.set_sensitive(false);

                // Let GTK paint the thumb at its requested position before
                // making the synchronous service call. The pending state also
                // prevents the health poll from repainting the old value while
                // this transition is being committed.
                gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(40), {
                    let model = model.clone();
                    let drop = drop.clone();
                    let state = state.clone();
                    let assign = assign.clone();
                    let status = status.clone();
                    let switch = switch.clone();
                    move || {
                        if model.tasks.is_closed() {
                            return;
                        }
                        match model.client.set_device_bypass(&device_key, bypassed) {
                            Ok(()) => {
                                if let Ok(devices) = model.client.devices() {
                                    *model.devices.borrow_mut() = devices;
                                }
                            }
                            Err(error) => status.set_text(&error.to_string()),
                        }
                        *model.pending_device_bypass.borrow_mut() = None;
                        update_device_controls(&model, &drop, &state, &assign, &switch);
                    }
                });
            }
        }
    });
    global_bypass.connect_active_notify({
        let model = model.clone();
        let status = status.clone();
        move |switch| {
            if model.syncing_engine.get() {
                return;
            }
            if let Err(error) = model.client.set_global_bypass(!switch.is_active()) {
                status.set_text(&error.to_string());
                model.syncing_engine.set(true);
                switch.set_active(!switch.is_active());
                model.syncing_engine.set(false);
            } else {
                model.engine_off.set(!switch.is_active());
                update_live_indicators(&model);
            }
        }
    });
    trim.connect_value_changed({
        let model = model.clone();
        let graph = graph.clone();
        let analysis_label = analysis_label.clone();
        move |spin| {
            if model.loading.get() {
                return;
            }
            model.manual_trim.set(spin.value());
            remember_edit(&model);
            if let Some(document) = model.document.borrow().as_ref() {
                let preview = preview_analysis(&model, document);
                set_analysis_label(&analysis_label, &preview);
                *model.analysis.borrow_mut() = Some(preview);
            }
            schedule_live(&model);
            schedule_checkpoint(&model);
            graph.queue_draw();
        }
    });

    let tone_drag = Rc::new(Cell::new(None::<f64>));
    let drag_state: Rc<RefCell<Option<(usize, f64, f64)>>> = Rc::new(RefCell::new(None));
    // Where and when empty graph space was last pressed: a second press there
    // soon after is a double-click, which adds a band.
    let empty_press = Rc::new(Cell::new(None::<(Instant, f64, f64)>));
    // The band last pressed and when: pressing it again soon deletes it.
    let point_press = Rc::new(Cell::new(None::<(Instant, usize)>));
    let gesture = gtk::GestureDrag::new();
    gesture.connect_drag_begin({
        let empty_press = empty_press.clone();
        let point_press = point_press.clone();
        let buffer = buffer.clone();
        let list = filter_list.clone();
        let tone_drag = tone_drag.clone();
        let model = model.clone();
        let state = drag_state.clone();
        let graph = graph.clone();
        let status = status.clone();
        let analysis_label = analysis_label.clone();
        move |_, x, y| {
            graph.grab_focus();
            model.graph_dragging.set(true);
            graph::hold_range(true);
            tone_drag.set(None);
            if let Some(listener) = model
                .graph_tone
                .borrow()
                .as_ref()
                .filter(|ui| ui.cursor.is_active())
            {
                if let Some((frequency, _)) = graph::values_at_position(
                    x,
                    graph.height() as f64 / 2.0,
                    graph.width() as f64,
                    graph.height() as f64,
                ) {
                    listener.sweep.set_active(false);
                    listener.tone.frequency.set_value(tone_position(frequency));
                    tone_drag.set(Some(tone_position(frequency)));
                }
                return;
            }
            model.history.borrow_mut().checkpoint();
            let Some(document) = model.document.borrow().as_ref().cloned() else {
                return;
            };
            let width = graph.width().max(1) as f64;
            let height = graph.height().max(1) as f64;
            let closest = document
                .filters
                .iter()
                .enumerate()
                .filter(|(_, filter)| filter.enabled)
                .min_by(|(_, a), (_, b)| {
                    let (ax, ay) =
                        graph::filter_point_position(a.frequency, a.gain_db, width, height);
                    let (bx, by) =
                        graph::filter_point_position(b.frequency, b.gain_db, width, height);
                    let da = ((ax - x).powi(2) + (ay - y).powi(2)).sqrt();
                    let db = ((bx - x).powi(2) + (by - y).powi(2)).sqrt();
                    da.total_cmp(&db)
                });
            let double_click =
                Duration::from_millis(gtk::Settings::default().map_or(400, |settings| {
                    settings.gtk_double_click_time().max(1) as u64
                }));
            let now = Instant::now();
            if let Some((index, filter)) = closest {
                let (point_x, point_y) =
                    graph::filter_point_position(filter.frequency, filter.gain_db, width, height);
                if ((point_x - x).powi(2) + (point_y - y).powi(2)).sqrt() <= graph::BAND_REACH {
                    // Double-clicking a band deletes it, as double-clicking
                    // empty space adds one.
                    let again = point_press.take().is_some_and(|(at, last)| {
                        last == index && now.duration_since(at) <= double_click
                    });
                    if again {
                        if remove_band(&model, &buffer, &graph, &list, index) {
                            model.selected_filter.set(None);
                            sync_band_ui(&model);
                            status.set_text(&format!(
                                "Deleted band {} · Ctrl+Z restores it",
                                index + 1
                            ));
                        }
                        return;
                    }
                    point_press.set(Some((now, index)));
                    graph.set_cursor_from_name(Some("grabbing"));
                    *state.borrow_mut() = Some((index, filter.frequency, filter.gain_db));
                    model.selected_filter.set(Some(index));
                    sync_band_ui(&model);
                    graph.queue_draw();
                    return;
                }
            }

            point_press.set(None);
            let is_double = empty_press.take().is_some_and(|(at, px, py)| {
                now.duration_since(at) <= double_click && (px - x).hypot(py - y) <= 8.0
            });
            if !is_double {
                // A single click on empty space deselects, as in plugin EQs.
                empty_press.set(Some((now, x, y)));
                if model.selected_filter.replace(None).is_some() {
                    sync_band_ui(&model);
                    graph.queue_draw();
                }
                return;
            }
            let Some((frequency, gain_db)) = graph::values_at_position(x, y, width, height) else {
                return;
            };
            let (index, preview) = {
                let mut document = model.document.borrow_mut();
                let Some(document) = document.as_mut() else {
                    return;
                };
                if !can_add_filter(document, ChannelSelection::All) {
                    status.set_text("This profile already has 64 bands on one channel");
                    return;
                }
                document.graphic_eqs.clear();
                document.filters.push(Filter {
                    enabled: true,
                    kind: FilterKind::Peaking,
                    frequency,
                    gain_db,
                    q: 1.0,
                    bandwidth: None,
                    channels: ChannelSelection::All,
                });
                let index = document.filters.len() - 1;
                let preview = preview_analysis(&model, document);
                (index, preview)
            };
            *state.borrow_mut() = Some((index, frequency, gain_db));
            model.selected_filter.set(Some(index));
            set_analysis_label(&analysis_label, &preview);
            *model.analysis.borrow_mut() = Some(preview);
            status.set_text(&format!(
                "Added peak filter at {}",
                format_band_frequency(frequency)
            ));
            graph.queue_draw();
        }
    });
    gesture.connect_drag_update({
        let tone_drag = tone_drag.clone();
        let model = model.clone();
        let state = drag_state.clone();
        let graph = graph.clone();
        let analysis_label = analysis_label.clone();
        move |_, dx, dy| {
            if let Some(position) = tone_drag.get() {
                if let Some(ui) = model.graph_tone.borrow().as_ref() {
                    ui.tone.frequency.set_value(
                        (position + dx / (graph.width() as f64 - 82.0).max(1.0)).clamp(0.0, 1.0),
                    );
                }
                return;
            }
            let Some((index, start_frequency, start_gain)) = *state.borrow() else {
                return;
            };
            let width = graph.width().max(1) as f64;
            let height = graph.height().max(1) as f64;
            let preview = {
                let mut document = model.document.borrow_mut();
                let Some(document) = document.as_mut() else {
                    return;
                };
                document.graphic_eqs.clear();
                let Some(filter) = document.filters.get_mut(index) else {
                    return;
                };
                filter.frequency =
                    (start_frequency * (1000.0_f64).powf(dx / width)).clamp(20.0, 20_000.0);
                filter.gain_db = graph::gain_after_drag(start_gain, dy, height);
                preview_analysis(&model, document)
            };
            set_analysis_label(&analysis_label, &preview);
            *model.analysis.borrow_mut() = Some(preview);
            sync_band_ui(&model);
            sync_listening(&model);
            schedule_live(&model);
            graph.queue_draw();
        }
    });
    gesture.connect_drag_end({
        let state = drag_state.clone();
        let model = model.clone();
        let buffer = buffer.clone();
        let list = filter_list.clone();
        let graph = graph.clone();
        let convolution_ui = convolution_ui.clone();
        move |_, _, _| {
            model.graph_dragging.set(false);
            graph::hold_range(false);
            // The pointer may be off the graph, where nothing else redraws it.
            graph.queue_draw();
            graph.set_cursor_from_name(if tone_cursor_active(&model) {
                Some("col-resize")
            } else if model.overlay.borrow().hovered.is_some() {
                Some("grab")
            } else {
                None
            });
            // The band panel held its side during the drag; place it afresh.
            if let Some(overlay) = graph.parent() {
                overlay.queue_allocate();
            }
            let snapshot = model.document.borrow().clone();
            if state.borrow_mut().take().is_some()
                && let Some(snapshot) = snapshot
            {
                rebuild_filter_list(&list, &snapshot, &model, &buffer, &graph);
                update_convolution_ui(&convolution_ui, &snapshot);
                set_editor_text(&model, &buffer, &serialize_profile(&snapshot));
            }
        }
    });
    graph.add_controller(gesture);

    // Right-click a band to delete it.
    let secondary = gtk::GestureClick::new();
    secondary.set_button(gtk::gdk::BUTTON_SECONDARY);
    secondary.connect_pressed({
        let model = model.clone();
        let buffer = buffer.clone();
        let list = filter_list.clone();
        let graph = graph.clone();
        let status = status.clone();
        move |click, _, x, y| {
            if tone_cursor_active(&model) {
                return;
            }
            let hit = model.document.borrow().as_ref().and_then(|document| {
                band_at(document, x, y, graph.width() as f64, graph.height() as f64)
            });
            let Some(index) = hit else {
                return;
            };
            click.set_state(gtk::EventSequenceState::Claimed);
            let was_selected = model.selected_filter.get() == Some(index);
            if remove_band(&model, &buffer, &graph, &list, index) {
                if was_selected {
                    model.selected_filter.set(None);
                    sync_band_ui(&model);
                }
                status.set_text(&format!("Deleted band {} · Ctrl+Z restores it", index + 1));
            }
        }
    });
    graph.add_controller(secondary);

    let keyboard = gtk::EventControllerKey::new();
    // The last nudge key, when it was pressed, and how many repeats in a row:
    // holding a key speeds it up.
    let held = Rc::new(Cell::new(None::<(gtk::gdk::Key, Instant, u32)>));
    keyboard.connect_key_pressed({
        let held = held.clone();
        let list = filter_list.clone();
        let model = model.clone();
        let buffer = buffer.clone();
        let graph = graph.clone();
        let status = status.clone();
        move |_, key, _, modifiers| {
            if modifiers
                .intersects(gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::ALT_MASK)
            {
                return gtk::glib::Propagation::Proceed;
            }
            if matches!(
                key,
                gtk::gdk::Key::Delete | gtk::gdk::Key::KP_Delete | gtk::gdk::Key::BackSpace
            ) {
                let Some(index) = model.selected_filter.get() else {
                    return gtk::glib::Propagation::Proceed;
                };
                if remove_band(&model, &buffer, &graph, &list, index) {
                    status.set_text(&format!("Deleted band {} · Ctrl+Z restores it", index + 1));
                }
                return gtk::glib::Propagation::Stop;
            }
            let direction = match key {
                gtk::gdk::Key::Up => graph::NudgeDirection::Up,
                gtk::gdk::Key::Down => graph::NudgeDirection::Down,
                gtk::gdk::Key::Left => graph::NudgeDirection::Left,
                gtk::gdk::Key::Right => graph::NudgeDirection::Right,
                _ => return gtk::glib::Propagation::Proceed,
            };
            let Some(index) = model.selected_filter.get() else {
                return gtk::glib::Propagation::Proceed;
            };
            let shifted = modifiers.contains(gtk::gdk::ModifierType::SHIFT_MASK);
            let now = Instant::now();
            let count = match held.get() {
                Some((last, at, count))
                    if last == key && now.duration_since(at) < Duration::from_millis(250) =>
                {
                    count + 1
                }
                _ => 0,
            };
            held.set(Some((key, now, count)));
            // Fine steps speed up after about a third and a full second of
            // auto-repeat; Shift steps are already coarse.
            let repeat = match (shifted, count) {
                (true, _) | (false, 0..10) => 1.0,
                (false, 10..30) => 2.0,
                (false, _) => 5.0,
            };
            update_filter(&model, &buffer, &graph, index, |filter| {
                graph::nudge_filter(filter, direction, shifted, repeat);
            });
            if let Some(filter) = model
                .document
                .borrow()
                .as_ref()
                .and_then(|document| document.filters.get(index))
            {
                status.set_text(&format!(
                    "{} · {:+.1} dB · Q {:.3}",
                    format_band_frequency(filter.frequency),
                    filter.gain_db,
                    filter.q
                ));
            }
            gtk::glib::Propagation::Stop
        }
    });
    keyboard.connect_key_released(move |_, _, _, _| held.set(None));
    graph.add_controller(keyboard);

    // Scroll over the selected band (or anywhere, with it selected and the
    // pointer near) to change its Q, as in plugin EQs.
    let pointer = Rc::new(Cell::new((0.0_f64, 0.0_f64)));
    let motion = gtk::EventControllerMotion::new();
    // Show what a press would do: the band it would pick up, or, with Tone
    // cursor on, that it moves the tone along the frequency axis.
    let hover = {
        let model = model.clone();
        let graph = graph.clone();
        move |position: Option<(f64, f64)>| {
            let tone_cursor = tone_cursor_active(&model);
            let band = position.filter(|_| !tone_cursor).and_then(|(x, y)| {
                model.document.borrow().as_ref().and_then(|document| {
                    graph::band_at(document, x, y, graph.width() as f64, graph.height() as f64)
                })
            });
            if model.overlay.borrow().hovered != band {
                model.overlay.borrow_mut().hovered = band;
                graph.queue_draw();
            }
            if !model.graph_dragging.get() {
                graph.set_cursor_from_name(if tone_cursor && position.is_some() {
                    Some("col-resize")
                } else if band.is_some() {
                    Some("grab")
                } else {
                    None
                });
            }
        }
    };
    motion.connect_motion({
        let pointer = pointer.clone();
        let hover = hover.clone();
        move |_, x, y| {
            pointer.set((x, y));
            hover(Some((x, y)));
        }
    });
    motion.connect_enter({
        let pointer = pointer.clone();
        let hover = hover.clone();
        move |_, x, y| {
            pointer.set((x, y));
            hover(Some((x, y)));
        }
    });
    motion.connect_leave(move |_| hover(None));
    graph.add_controller(motion);
    let scroll = gtk::EventControllerScroll::new(
        gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::DISCRETE,
    );
    scroll.connect_scroll({
        let model = model.clone();
        let buffer = buffer.clone();
        let graph = graph.clone();
        move |_, _, dy| {
            if tone_cursor_active(&model) {
                return gtk::glib::Propagation::Proceed;
            }
            let Some(index) = model.selected_filter.get() else {
                return gtk::glib::Propagation::Proceed;
            };
            let near = model
                .document
                .borrow()
                .as_ref()
                .and_then(|document| document.filters.get(index))
                .is_some_and(|filter| {
                    let (x, y) = graph::filter_point_position(
                        filter.frequency,
                        filter.gain_db,
                        graph.width() as f64,
                        graph.height() as f64,
                    );
                    let (px, py) = pointer.get();
                    ((px - x).powi(2) + (py - y).powi(2)).sqrt() <= 60.0
                });
            if !near {
                return gtk::glib::Propagation::Proceed;
            }
            update_filter(&model, &buffer, &graph, index, |filter| {
                filter.set_q((filter.q * 1.12_f64.powf(-dy)).clamp(0.05, 50.0));
            });
            gtk::glib::Propagation::Stop
        }
    });
    graph.add_controller(scroll);
    let escape = gtk::EventControllerKey::new();
    escape.connect_key_pressed({
        let model = model.clone();
        let graph = graph.clone();
        move |_, key, _, _| {
            if key != gtk::gdk::Key::Escape || model.selected_filter.get().is_none() {
                return gtk::glib::Propagation::Proceed;
            }
            model.selected_filter.set(None);
            sync_band_ui(&model);
            graph.queue_draw();
            gtk::glib::Propagation::Stop
        }
    });
    graph.add_controller(escape);
}

fn set_profile_menu_text(menu: &gtk::MenuButton, text: &str) {
    if let Some(label) = menu
        .child()
        .and_then(|child| child.downcast::<gtk::Label>().ok())
    {
        label.set_text(text);
    } else {
        menu.set_label(text);
    }
}

#[allow(clippy::too_many_arguments)]
fn load_profile(
    index: usize,
    model: &Rc<Model>,
    filter_list: &gtk::FlowBox,
    buffer: &gtk::TextBuffer,
    name: &gtk::Entry,
    analysis_label: &gtk::Label,
    graph: &gtk::DrawingArea,
    trim: &knob::Knob,
    profile_menu: &gtk::MenuButton,
    convolution_ui: &ConvolutionUi,
) {
    let Some(profile) = model.profiles.borrow().get(index).cloned() else {
        return;
    };
    // Switching was confirmed (saved or discarded) by the caller.
    if let Some(timer) = model.pending_checkpoint.borrow_mut().take() {
        timer.remove();
    }
    if let Some(timer) = model.pending_live.borrow_mut().take() {
        timer.remove();
    }
    // A tone left playing holds the next profile's own match, not this one's.
    model.tone_hold.set(None);
    if let Some(id) = model.current_id.borrow().as_ref() {
        model.live_worker.end(id);
    }
    model.loading.set(true);
    *model.sync_base.borrow_mut() = profile.sync_base.clone();
    *model.current_id.borrow_mut() = Some(profile.id.clone());
    model.selected_filter.set(None);
    set_profile_menu_text(profile_menu, &profile.name);
    name.set_text(&profile.name);
    set_editor_text(model, buffer, &profile.text);
    model.manual_trim.set(profile.manual_trim_db);
    trim.set_value(profile.manual_trim_db);
    let document = parse_text(&profile.name, &profile.text);
    let initial = editing::Snapshot {
        text: serialize_profile(&document),
        trim: profile.manual_trim_db,
    };
    model.history.borrow_mut().reset(initial);
    model.unsaved.set(false);
    *model.reference.borrow_mut() = model.history.borrow().baseline().cloned();
    model.hear_reference.set(false);
    *model.document.borrow_mut() = Some(document.clone());
    update_save_ui(model);
    sync_listening(model);
    rebuild_filter_list(filter_list, &document, model, buffer, graph);
    convolution_ui.layout.set(profile.impulse_layout);
    update_convolution_ui(convolution_ui, &document);
    show_profile_page(convolution_ui, &document);
    let curves = model.client.curves(&profile.id).unwrap_or_default();
    update_curve_context(model, curves);
    if let Ok(analysis) = model.client.analyze(&profile.id) {
        store_service_analysis(model, analysis, analysis_label);
        graph.queue_draw();
    }
    model.loading.set(false);
}

fn show_curve_details(
    window: &adw::ApplicationWindow,
    model: &Rc<Model>,
    kind: massiveeq_core::CurveKind,
    status: &gtk::Label,
) {
    use massiveeq_core::{
        CurveCompensation as Compensation, CurveMetadata, CurveTransducer as Transducer,
    };
    let Some(id) = model.current_id.borrow().clone() else {
        return;
    };
    let curves = model.curves.borrow().clone();
    let (exists, metadata) = match kind {
        massiveeq_core::CurveKind::Measurement => {
            (curves.measurement.is_some(), curves.measurement_metadata)
        }
        massiveeq_core::CurveKind::Target => (curves.target.is_some(), curves.target_metadata),
    };
    if !exists {
        status.set_text("Load this curve before adding its measurement details");
        return;
    }
    let metadata = metadata.unwrap_or_default();
    let dialog = adw::Window::builder()
        .transient_for(window)
        .modal(true)
        .title("Curve details")
        .default_width(430)
        .default_height(620)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);
    let heading = gtk::Label::new(Some(match kind {
        massiveeq_core::CurveKind::Measurement => "Measurement context",
        massiveeq_core::CurveKind::Target => "Target context",
    }));
    heading.set_xalign(0.0);
    heading.add_css_class("panel-title");
    content.append(&heading);
    let entry = |label: &str, value: &str, placeholder: &str| {
        let field = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let title = gtk::Label::new(Some(label));
        title.set_xalign(0.0);
        title.add_css_class("level-code");
        field.append(&title);
        let input = gtk::Entry::new();
        input.set_text(value);
        input.set_placeholder_text(Some(placeholder));
        input.update_property(&[gtk::accessible::Property::Label(label)]);
        field.append(&input);
        content.append(&field);
        input
    };
    let source = entry(
        "Source",
        &metadata.source,
        "Author, publication, or source URL",
    );
    source.set_max_length(2048);
    // Known fixtures by name, so mismatches are found however they were
    // typed; anything else goes in the text field.
    let fixture_title = gtk::Label::new(Some("Measurement fixture"));
    fixture_title.set_xalign(0.0);
    fixture_title.add_css_class("level-code");
    content.append(&fixture_title);
    let mut fixture_options = vec!["Unknown fixture"];
    fixture_options.extend(massiveeq_core::FIXTURES.iter().map(|(_, label)| *label));
    fixture_options.push("Other fixture…");
    let other_fixture = fixture_options.len() as u32 - 1;
    let fixture_choice = gtk::DropDown::from_strings(&fixture_options);
    fixture_choice.update_property(&[gtk::accessible::Property::Label("Measurement fixture")]);
    let known = massiveeq_core::fixture_key(&metadata.fixture).and_then(|key| {
        massiveeq_core::FIXTURES
            .iter()
            .position(|(candidate, _)| *candidate == key)
    });
    fixture_choice.set_selected(match known {
        Some(index) => index as u32 + 1,
        None if metadata.fixture.trim().is_empty() => 0,
        None => other_fixture,
    });
    content.append(&fixture_choice);
    let fixture = gtk::Entry::new();
    fixture.set_max_length(256);
    fixture.set_placeholder_text(Some("Fixture name, as the source gives it"));
    fixture.update_property(&[gtk::accessible::Property::Label("Other fixture name")]);
    if known.is_none() {
        fixture.set_text(&metadata.fixture);
    }
    fixture.set_visible(fixture_choice.selected() == other_fixture);
    content.append(&fixture);
    fixture_choice.connect_selected_notify({
        let fixture = fixture.clone();
        move |choice| fixture.set_visible(choice.selected() == other_fixture)
    });
    let fixture_name = move || match fixture_choice.selected() {
        0 => String::new(),
        index if index == other_fixture => fixture.text().trim().to_owned(),
        index => massiveeq_core::FIXTURES[index as usize - 1].1.to_owned(),
    };
    let compensation = gtk::DropDown::from_strings(&[
        "Unknown compensation",
        "Raw response",
        "Diffuse-field compensated",
        "Other compensation",
    ]);
    compensation.set_selected(match metadata.compensation {
        Compensation::Unknown => 0,
        Compensation::Raw => 1,
        Compensation::DiffuseField => 2,
        Compensation::Other => 3,
    });
    compensation.update_property(&[gtk::accessible::Property::Label("Curve compensation")]);
    content.append(&compensation);
    let baseline = entry(
        "Compensation baseline",
        &metadata.baseline,
        "Name of the fixture-specific baseline",
    );
    baseline.set_max_length(256);
    let transducer = gtk::DropDown::from_strings(&[
        "Unknown headphone type",
        "Over-ear headphones",
        "In-ear headphones",
        "Speakers",
    ]);
    transducer.set_selected(match metadata.transducer {
        Transducer::Unknown => 0,
        Transducer::OverEar => 1,
        Transducer::InEar => 2,
        Transducer::Speaker => 3,
    });
    transducer.update_property(&[gtk::accessible::Property::Label("Curve headphone type")]);
    content.append(&transducer);
    let note = gtk::Label::new(Some(
        "These details describe the supplied data. Matching declarations do not verify a measurement. Target ranges are references, not pass/fail tests; the EQ curve is a prediction.",
    ));
    note.set_wrap(true);
    note.set_xalign(0.0);
    note.add_css_class("level-code");
    content.append(&note);
    let link = gtk::LinkButton::with_label(
        "https://headphones.com/blogs/features/what-headphone-sound-profiles-do-people-like",
        "Research on listener preferences (Headphones.com)",
    );
    content.append(&link);
    let error = gtk::Label::new(None);
    error.set_wrap(true);
    error.set_xalign(0.0);
    content.append(&error);
    let save = gtk::Button::with_label("Save curve details");
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let cancel = gtk::Button::with_label("Cancel");
    cancel.connect_clicked({
        let dialog = dialog.downgrade();
        move |_| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.close();
            }
        }
    });
    save.set_hexpand(true);
    actions.append(&cancel);
    actions.append(&save);
    content.append(&actions);
    save.connect_clicked({
        let model = model.clone();
        let dialog = dialog.downgrade();
        let error = error.clone();
        move |_| {
            let metadata = CurveMetadata {
                source: source.text().into(),
                fixture: fixture_name(),
                baseline: baseline.text().into(),
                compensation: match compensation.selected() {
                    1 => Compensation::Raw,
                    2 => Compensation::DiffuseField,
                    3 => Compensation::Other,
                    _ => Compensation::Unknown,
                },
                transducer: match transducer.selected() {
                    1 => Transducer::OverEar,
                    2 => Transducer::InEar,
                    3 => Transducer::Speaker,
                    _ => Transducer::Unknown,
                },
            };
            match model.client.set_curve_metadata(&id, kind, &metadata) {
                Ok(curves) => {
                    update_curve_context(&model, curves);
                    if let Some(dialog) = dialog.upgrade() {
                        dialog.close();
                    }
                }
                Err(e) => error.set_text(&e.to_string()),
            }
        }
    });
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&content)
        .build();
    dialog.set_content(Some(&scroll));
    dialog.present();
}

fn update_curve_context(model: &Model, curves: massiveeq_core::Curves) {
    let full = curves.context_note();
    if let Some(label) = model.curve_context.borrow().as_ref() {
        // Most curves carry no context at all; only a real conflict is worth a line.
        label.set_visible(full.contains("contexts differ"));
        let fixtures = curves
            .measurement_metadata
            .as_ref()
            .zip(curves.target_metadata.as_ref())
            .map(|(measurement, target)| (measurement.fixture.trim(), target.fixture.trim()))
            .filter(|(measurement, target)| !measurement.is_empty() && !target.is_empty());
        let fixture_note =
            fixtures
                .filter(|_| full.contains("do not transfer"))
                .map(|(measurement, target)| {
                    let what = if curves
                        .target
                        .as_deref()
                        .is_some_and(massiveeq_core::is_range)
                    {
                        "bounds are"
                    } else {
                        "target is"
                    };
                    format!(
                        "Measured on {measurement}, but the {what} made for {target}; \
                     they do not transfer to another fixture's ears."
                    )
                });
        label.set_text(&match fixture_note {
            Some(note) => note,
            None if full.contains("contexts differ") => {
                "Measurement and target contexts differ. See curve details.".to_owned()
            }
            None if full.contains("matching user-entered") => {
                "Curves share declared context. EQ response is predicted.".to_owned()
            }
            None => "Curve context is incomplete. See curve details before comparing targets."
                .to_owned(),
        });
        label.set_tooltip_text(Some(&full));
    }
    let field = curves.measurement.as_ref().and_then(|measurement| {
        let takes = std::iter::once(measurement.as_slice())
            .chain(curves.placements.iter().map(Vec::as_slice))
            .collect::<Vec<_>>();
        massiveeq_core::measurement_field(&takes)
    });
    if let Some(ui) = model.curves_ui.borrow().as_ref() {
        let count = curves.placements.len();
        ui.add_placement
            .set_visible(curves.measurement.is_some() && curves.measurement_set.is_none());
        ui.add_placement
            .set_sensitive(count < massiveeq_core::MAX_PLACEMENTS);
        ui.clear_placements.set_visible(count > 0);
        ui.fit_bass
            .set_sensitive(curves.measurement.is_some() && curves.target.is_some());
        ui.clear_placements.set_label(&format!(
            "CLEAR {count} PLACEMENT{}",
            if count == 1 { "" } else { "S" }
        ));
        // A fit result describes the curves it was made from.
        ui.fit_result.set_visible(false);
        let has_measurement = curves.measurement.is_some();
        // Only what applies shows: details and clear once something is loaded.
        ui.measurement_details.set_visible(has_measurement);
        ui.clear_measurement.set_visible(has_measurement);
        let named = |metadata: Option<&massiveeq_core::CurveMetadata>, fallback: &str| {
            metadata
                .map(|metadata| metadata.source.trim().to_owned())
                .filter(|source| !source.is_empty())
                .unwrap_or_else(|| fallback.to_owned())
        };
        ui.measurement_status.set_text(&if has_measurement {
            let mut parts = vec![named(curves.measurement_metadata.as_ref(), "Loaded")];
            if curves.measurement_channels.is_some() {
                parts.push("left and right".to_owned());
            }
            if count > 0 {
                parts.push(format!("{} placements", count + 1));
            }
            parts.join(" · ")
        } else {
            "None loaded".to_owned()
        });
        let has_target = curves.target.is_some();
        if has_measurement || has_target {
            ui.menu.add_css_class("on");
        } else {
            ui.menu.remove_css_class("on");
        }
        ui.show_curves.set_sensitive(has_measurement || has_target);
        ui.target_details.set_visible(has_target);
        ui.clear_target.set_visible(has_target);
        let adjustment = curves.target_adjustment;
        model.applying_adjustment.set(true);
        for (scale, value, gain) in [
            (&ui.target_bass, &ui.target_bass_value, adjustment.bass_db),
            (
                &ui.target_treble,
                &ui.target_treble_value,
                adjustment.treble_db,
            ),
        ] {
            scale.set_sensitive(has_target);
            scale.set_value(gain);
            value.set_text(&format!("{} dB", signed_db(gain, 1)));
        }
        model.applying_adjustment.set(false);
        ui.target_status.set_text(&match &curves.target {
            Some(target) => format!(
                "{} · {}",
                named(curves.target_metadata.as_ref(), "Loaded"),
                if massiveeq_core::is_range(target) {
                    "range"
                } else {
                    "line"
                }
            ),
            None => "None loaded".to_owned(),
        });
    }
    let mut overlay = model.overlay.borrow_mut();
    // With placements, the curve to correct is the typical one: their median.
    overlay.measurement = match &field {
        Some(field) => Some(field.median.clone()),
        None => curves.measurement.clone(),
    };
    overlay.target = curves
        .target
        .as_deref()
        .map(|target| massiveeq_core::preference::adjusted(target, curves.target_adjustment));
    overlay.measurement_channels = curves.measurement_channels.clone();
    overlay.field = field;
    *model.curves.borrow_mut() = curves;
}

/// The graph header's menu for measurement and target curves.
struct CurvesUi {
    menu: gtk::MenuButton,
    load_measurement: gtk::Button,
    /// Another measurement of the same headphone after putting it on again.
    add_placement: gtk::Button,
    clear_placements: gtk::Button,
    load_target: gtk::Button,
    clear_measurement: gtk::Button,
    clear_target: gtk::Button,
    measurement_details: gtk::Button,
    target_details: gtk::Button,
    /// Fit bands below 1 kHz from the measurement to the target.
    fit_bass: gtk::Button,
    /// Show or hide the curves, as for tuning by ear.
    show_curves: gtk::Switch,
    /// Bass and treble shelves on the target, and their readouts.
    target_bass: gtk::Scale,
    target_treble: gtk::Scale,
    target_bass_value: gtk::Label,
    target_treble_value: gtk::Label,
    /// What is loaded, under each section's caption.
    measurement_status: gtk::Label,
    target_status: gtk::Label,
    /// The last fit's result; the status line is soon replaced by saving.
    fit_result: gtk::Label,
}

fn build_curves_menu() -> Rc<CurvesUi> {
    let menu = gtk::MenuButton::new();
    menu.set_label("TARGET");
    menu.update_property(&[gtk::accessible::Property::Label("Target and measurement")]);
    menu.add_css_class("comparison-menu");
    menu.set_tooltip_text(Some(
        "Show a headphone measurement and a target behind the EQ",
    ));
    let show_curves = gtk::Switch::new();
    show_curves.set_active(true);
    show_curves.set_tooltip_text(Some(
        "Show the measurement and target. Turn off to tune by ear without them.",
    ));
    show_curves.update_property(&[gtk::accessible::Property::Label("Show curves")]);
    let show = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let show_label = gtk::Label::new(Some("SHOW"));
    show_label.add_css_class("menu-caption");
    show.append(&show_label);
    show.append(&show_curves);
    let content = menu::panel("Target & measurement", Some(show.upcast_ref()));
    let format_note = "Text or CSV with frequency and dB per line, as AutoEQ, \
                       Squiglink, and REW export. Three columns (Hz, low, high) \
                       make a target range. Curves align at 630 Hz ± 1 octave.";

    let measurement = menu::section(&content, "MEASUREMENT");
    let measurement_status = menu::status(&measurement);
    let [
        load_measurement,
        add_placement,
        measurement_details,
        clear_measurement,
    ] = <[gtk::Button; 4]>::try_from(menu::actions(
        &measurement,
        &["Load…", "Add placement…", "Details", "Clear"],
    ))
    .expect("four actions");
    load_measurement.set_tooltip_text(Some(format_note));
    for (button, name) in [
        (&load_measurement, "Load measurements"),
        (&add_placement, "Add placement"),
        (&measurement_details, "Measurement details"),
        (&clear_measurement, "Clear measurement"),
    ] {
        // A labelled button is named after its text; give the full name.
        button.reset_relation(gtk::AccessibleRelation::LabelledBy);
        button.update_property(&[gtk::accessible::Property::Label(name)]);
    }
    for button in [&add_placement, &measurement_details, &clear_measurement] {
        button.set_visible(false);
    }
    add_placement.set_tooltip_text(Some(
        "Add another measurement of this headphone after putting it on again. \
         The graph shows how much its response moves between placements.",
    ));
    let clear_placements = gtk::Button::with_label("CLEAR PLACEMENTS");
    clear_placements.reset_relation(gtk::AccessibleRelation::LabelledBy);
    clear_placements.update_property(&[gtk::accessible::Property::Label("Clear placements")]);
    clear_placements.add_css_class("menu-action");
    clear_placements.set_halign(gtk::Align::Start);
    clear_placements.set_visible(false);
    measurement.append(&clear_placements);

    let target = menu::section(&content, "TARGET");
    let target_status = menu::status(&target);
    let [load_target, target_details, clear_target] =
        <[gtk::Button; 3]>::try_from(menu::actions(&target, &["Load…", "Details", "Clear"]))
            .expect("three actions");
    load_target.set_tooltip_text(Some(format_note));
    target_details.set_visible(false);
    clear_target.set_visible(false);
    for (button, name) in [
        (&load_target, "Load target"),
        (&target_details, "Target details"),
        (&clear_target, "Clear target"),
    ] {
        // A labelled button is named after its text; give the full name.
        button.reset_relation(gtk::AccessibleRelation::LabelledBy);
        button.update_property(&[gtk::accessible::Property::Label(name)]);
    }
    // Bass and treble on the target, to taste, with the spread of listeners'
    // own settings marked.
    let adjust = |caption: &str, spread: (f64, f64), name: &str| {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let label = gtk::Label::new(Some(caption));
        label.add_css_class("menu-caption");
        label.set_width_chars(7);
        label.set_xalign(0.0);
        let limit = massiveeq_core::preference::ADJUSTMENT_LIMIT_DB;
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, -limit, limit, 0.5);
        scale.set_hexpand(true);
        scale.set_draw_value(false);
        scale.set_increments(0.5, 1.0);
        scale.set_round_digits(1);
        scale.set_width_request(170);
        scale.add_mark(0.0, gtk::PositionType::Bottom, None);
        scale.add_mark(spread.0, gtk::PositionType::Bottom, None);
        scale.add_mark(spread.1, gtk::PositionType::Bottom, None);
        scale.update_property(&[gtk::accessible::Property::Label(name)]);
        let value = gtk::Label::new(Some("+0.0 dB"));
        value.add_css_class("menu-status");
        value.add_css_class("numeric");
        value.set_width_chars(7);
        value.set_xalign(1.0);
        row.append(&label);
        row.append(&scale);
        row.append(&value);
        target.append(&row);
        (scale, value)
    };
    let (target_bass, target_bass_value) = adjust(
        "BASS",
        massiveeq_core::preference::BASS_SPREAD_DB,
        "Target bass",
    );
    let (target_treble, target_treble_value) = adjust(
        "TREBLE",
        massiveeq_core::preference::TREBLE_SPREAD_DB,
        "Target treble",
    );
    target_bass.set_tooltip_text(Some(
        "A shelf below about 105 Hz on the target. The outer marks are where the \
         middle 90% of 249 listeners set the bass in Harman's 2015 study, relative \
         to the average listener, whom a Harman-style target already matches.",
    ));
    target_treble.set_tooltip_text(Some(
        "A shelf above about 2.5 kHz on the target. The outer marks are where the \
         middle 90% of 249 listeners set the treble in Harman's 2015 study, relative \
         to the average listener, whom a Harman-style target already matches.",
    ));
    let adjust_note = gtk::Label::new(Some(
        "Marks: where 90% of listeners set each, around an average target.",
    ));
    adjust_note.add_css_class("menu-help");
    adjust_note.set_xalign(0.0);
    adjust_note.set_wrap(true);
    adjust_note.set_max_width_chars(40);
    target.append(&adjust_note);

    let tools = menu::section(&content, "CORRECT");
    let fit_bass = menu::command(
        &tools,
        "Fit bass to target",
        "Bands below 1 kHz from the measurement. Tune the treble by ear.",
    );
    fit_bass.set_sensitive(false);
    let fit_result = menu::status(&tools);
    fit_result.set_margin_top(6);
    fit_result.set_visible(false);
    fit_bass.set_tooltip_text(Some(
        "Add a few bands that bring the measurement to the target (or the middle of \
         the range) below 1 kHz. Bass is consistent from head to head, so a \
         measurement is a good guide there; tune the treble by ear with TONE GEN.",
    ));

    let popover = gtk::Popover::new();
    popover.add_css_class("menu-popover");
    popover.set_child(Some(&content));
    menu.set_popover(Some(&popover));
    Rc::new(CurvesUi {
        menu,
        load_measurement,
        add_placement,
        clear_placements,
        load_target,
        clear_measurement,
        clear_target,
        measurement_details,
        target_details,
        fit_bass,
        show_curves,
        target_bass,
        target_treble,
        target_bass_value,
        target_treble_value,
        measurement_status,
        target_status,
        fit_result,
    })
}

/// The target BASS and TREBLE sliders: the graph follows at once, and the
/// setting is saved with the profile when a drag settles.
fn wire_target_adjustment(
    model: &Rc<Model>,
    ui: &Rc<CurvesUi>,
    graph: &gtk::DrawingArea,
    status: &gtk::Label,
) {
    let changed = Rc::new({
        let model = model.clone();
        let ui = ui.clone();
        let graph = graph.clone();
        let status = status.clone();
        move || {
            if model.applying_adjustment.get() {
                return;
            }
            let adjustment = massiveeq_core::TargetAdjustment {
                bass_db: ui.target_bass.value(),
                treble_db: ui.target_treble.value(),
            };
            ui.target_bass_value
                .set_text(&format!("{} dB", signed_db(adjustment.bass_db, 1)));
            ui.target_treble_value
                .set_text(&format!("{} dB", signed_db(adjustment.treble_db, 1)));
            model.curves.borrow_mut().target_adjustment = adjustment;
            model.overlay.borrow_mut().target = model
                .curves
                .borrow()
                .target
                .as_deref()
                .map(|target| massiveeq_core::preference::adjusted(target, adjustment));
            graph.queue_draw();
            let generation = model.adjustment_generation.get().wrapping_add(1);
            model.adjustment_generation.set(generation);
            let Some(id) = model.current_id.borrow().clone() else {
                return;
            };
            let model = model.clone();
            let status = status.clone();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
                if model.adjustment_generation.get() != generation {
                    return;
                }
                if let Err(error) = model.client.set_target_adjustment(&id, adjustment) {
                    status.set_text(&error.to_string());
                }
            });
        }
    });
    for scale in [&ui.target_bass, &ui.target_treble] {
        let changed = changed.clone();
        scale.connect_value_changed(move |_| changed());
    }
}

/// FIT BASS TO TARGET and Show curves in the curves menu.
fn wire_bass_fit(
    model: &Rc<Model>,
    ui: &Rc<CurvesUi>,
    filter_list: &gtk::FlowBox,
    text_view: &gtk::TextView,
    analysis_label: &gtk::Label,
    graph: &gtk::DrawingArea,
    status: &gtk::Label,
) {
    ui.show_curves.connect_active_notify({
        let model = model.clone();
        let graph = graph.clone();
        move |switch| {
            model.overlay.borrow_mut().hidden = !switch.is_active();
            graph.queue_draw();
        }
    });
    ui.fit_bass.connect_clicked({
        let fit_result = ui.fit_result.clone();
        let model = model.clone();
        let menu = ui.menu.clone();
        let filter_list = filter_list.clone();
        let buffer = text_view.buffer();
        let analysis_label = analysis_label.clone();
        let graph = graph.clone();
        let status = status.clone();
        move |_| {
            menu.popdown();
            let (measurement, target) = {
                let overlay = model.overlay.borrow();
                match (overlay.measurement.clone(), overlay.target.clone()) {
                    (Some(measurement), Some(target)) => (measurement, target),
                    _ => return,
                }
            };
            let changed = {
                let mut document = model.document.borrow_mut();
                let Some(document) = document.as_mut() else {
                    return;
                };
                let current = preview_analysis(&model, document);
                let existing = |f: f64| {
                    (graph::eq_at(&current.left.response, f)
                        + graph::eq_at(&current.right.response, f))
                        / 2.0
                };
                const CUTOFF_HZ: f64 = 1_000.0;
                let fit =
                    massiveeq_core::fit::fit_below(&measurement, &target, &existing, CUTOFF_HZ, 4);
                let room = MAX_FILTERS_PER_CHANNEL.saturating_sub(
                    document
                        .filters
                        .iter()
                        .filter(|f| f.channels != ChannelSelection::Right)
                        .count()
                        .max(
                            document
                                .filters
                                .iter()
                                .filter(|f| f.channels != ChannelSelection::Left)
                                .count(),
                        ),
                );
                if fit.filters.is_empty() || room < fit.filters.len() {
                    Err(fit)
                } else {
                    // The fit was computed on top of everything in the profile,
                    // GraphicEQ included, so keep it.
                    document.filters.extend(fit.filters.iter().cloned());
                    Ok((
                        fit,
                        serialize_profile(document),
                        document.clone(),
                        preview_analysis(&model, document),
                    ))
                }
            };
            match changed {
                Ok((fit, text, snapshot, preview)) => {
                    model.selected_filter.set(None);
                    set_editor_text(&model, &buffer, &text);
                    rebuild_filter_list(&filter_list, &snapshot, &model, &buffer, &graph);
                    set_analysis_label(&analysis_label, &preview);
                    *model.analysis.borrow_mut() = Some(preview);
                    graph.queue_draw();
                    let summary = format!(
                        "Added {} band{} below 1 kHz: {:.1} dB from the target, was {:.1} dB. \
                         Now tune the treble by ear with TONE GEN.",
                        fit.filters.len(),
                        if fit.filters.len() == 1 { "" } else { "s" },
                        fit.rms_after_db,
                        fit.rms_before_db,
                    );
                    status.set_text(&summary);
                    fit_result.set_text(&summary);
                    fit_result.set_visible(true);
                }
                Err(fit) if fit.filters.is_empty() => {
                    let summary = format!(
                        "The bass is already within {:.1} dB of the target; nothing to add",
                        fit.rms_before_db
                    );
                    status.set_text(&summary);
                    fit_result.set_text(&summary);
                    fit_result.set_visible(true);
                }
                Err(_) => status.set_text("This profile has no room for more bands"),
            }
        }
    });
}

fn wire_curves(
    window: &adw::ApplicationWindow,
    model: &Rc<Model>,
    ui: &Rc<CurvesUi>,
    graph: &gtk::DrawingArea,
    status: &gtk::Label,
) {
    ui.load_measurement.connect_clicked({
        let window = window.clone();
        let model = model.clone();
        let menu = ui.menu.clone();
        let graph = graph.clone();
        let status = status.clone();
        move |_| {
            menu.popdown();
            let Some(id) = model.current_id.borrow().clone() else {
                return;
            };
            let curves = model.curves.borrow().clone();
            let applied = Rc::new({
                let model = model.clone();
                let graph = graph.clone();
                let status = status.clone();
                let id = id.clone();
                move |curves| {
                    if model.current_id.borrow().as_deref() == Some(id.as_str()) {
                        update_curve_context(&model, curves);
                        graph.queue_draw();
                    }
                    status.set_text("Measurements saved; original takes retained");
                }
            });
            measurements::show(&window, model.client.clone(), id, &curves, applied);
        }
    });
    for (button, kind) in [
        (
            &ui.measurement_details,
            massiveeq_core::CurveKind::Measurement,
        ),
        (&ui.target_details, massiveeq_core::CurveKind::Target),
    ] {
        button.connect_clicked({
            let window = window.clone();
            let model = model.clone();
            let menu = ui.menu.clone();
            let status = status.clone();
            move |_| {
                menu.popdown();
                show_curve_details(&window, &model, kind, &status);
            }
        });
    }
    // Save (or with an empty path, clear) a curve and show the result.
    let apply = Rc::new({
        let model = model.clone();
        let graph = graph.clone();
        let status = status.clone();
        move |kind: &str, path: &str| {
            let Some(id) = model.current_id.borrow().clone() else {
                return;
            };
            match model.client.set_curve(&id, kind, path) {
                Ok(curves) => {
                    update_curve_context(&model, curves);
                    status.set_text(match (kind, path.is_empty()) {
                        ("placement", true) => "Placements cleared",
                        ("placement", false) => "Placement added",
                        (_, true) => "Curve cleared",
                        (_, false) => "Curve loaded",
                    });
                }
                Err(error) => status.set_text(&error.to_string()),
            }
            graph.queue_draw();
        }
    });
    for (button, kind, title) in [
        (&ui.load_target, "target", "Choose target curve or bounds"),
        (
            &ui.add_placement,
            "placement",
            "Choose another measurement of this headphone",
        ),
    ] {
        button.connect_clicked({
            let window = window.clone();
            let apply = apply.clone();
            let menu = ui.menu.clone();
            move |_| {
                menu.popdown();
                let filter = gtk::FileFilter::new();
                filter.set_name(Some("Frequency response"));
                for pattern in ["*.txt", "*.csv", "*.TXT", "*.CSV"] {
                    filter.add_pattern(pattern);
                }
                let chooser = gtk::FileDialog::builder()
                    .title(title)
                    .accept_label("Show curve")
                    .default_filter(&filter)
                    .build();
                let apply = apply.clone();
                chooser.open(Some(&window), gtk::gio::Cancellable::NONE, move |result| {
                    if let Some(path) = result.ok().and_then(|file| file.path()) {
                        apply(kind, &path.display().to_string());
                    }
                });
            }
        });
    }
    for (button, kind) in [
        (&ui.clear_measurement, "measurement"),
        (&ui.clear_target, "target"),
        (&ui.clear_placements, "placement"),
    ] {
        let apply = apply.clone();
        let menu = ui.menu.clone();
        button.connect_clicked(move |_| {
            menu.popdown();
            apply(kind, "");
        });
    }
}

/// A row of linked toggle buttons choosing one option.
struct Segmented {
    root: gtk::Box,
    buttons: Vec<gtk::ToggleButton>,
}

impl Segmented {
    fn new(options: &[&str], selected: usize) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.add_css_class("linked");
        root.add_css_class("segmented");
        let buttons = options
            .iter()
            .map(|option| gtk::ToggleButton::with_label(option))
            .collect::<Vec<_>>();
        for button in &buttons {
            if let Some(first) = buttons.first().filter(|first| *first != button) {
                button.set_group(Some(first));
            }
            root.append(button);
        }
        buttons[selected].set_active(true);
        Self { root, buttons }
    }

    fn selected(&self) -> u32 {
        self.buttons
            .iter()
            .position(gtk::ToggleButton::is_active)
            .unwrap_or_default() as u32
    }

    fn set_sensitive(&self, sensitive: bool) {
        self.root.set_sensitive(sensitive);
    }

    fn connect_changed(&self, callback: impl Fn() + 'static) {
        let callback = Rc::new(callback);
        for button in &self.buttons {
            let callback = callback.clone();
            // Each change toggles two buttons; act once, on the one turning on.
            button.connect_toggled(move |button| {
                if button.is_active() {
                    callback();
                }
            });
        }
    }
}

/// Controls of the tone finder page.
struct ToneUi {
    play: gtk::ToggleButton,
    signal: Segmented,
    band: Segmented,
    ears: Segmented,
    frequency: gtk::Scale,
    frequency_label: gtk::Label,
    level: gtk::Scale,
    level_label: gtk::Label,
    fix_caption: gtk::Label,
    fixes: Vec<(gtk::Button, f64)>,
    /// The frequency where a boost last reached its limit; the caption says
    /// so until the tone moves.
    capped_at: Cell<Option<f64>>,
    /// The running sweep's start in Hz and rate in octaves per second. The
    /// service plays it; the slider here only follows along.
    sweep: Cell<Option<(f64, f64, u32)>>,
    sweep_id: Cell<u32>,
}

/// Loudest tone levels in dBFS, as the service caps them: noise peaks run
/// about 10 dB above a sine of the same level, so noise stops lower.
const TONE_MAX_LEVEL_DB: f64 = -12.0;
const NOISE_MAX_LEVEL_DB: f64 = -22.0;

/// Slider position (0–1) to frequency, logarithmic over 20 Hz–20 kHz.
fn tone_frequency(position: f64) -> f64 {
    20.0 * 1000.0_f64.powf(position.clamp(0.0, 1.0))
}

fn tone_position(frequency: f64) -> f64 {
    (frequency / 20.0).log(1000.0).clamp(0.0, 1.0)
}

fn build_tone_page() -> (gtk::Box, Rc<ToneUi>) {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
    page.set_valign(gtk::Align::Start);
    let card = gtk::Box::new(gtk::Orientation::Vertical, 14);
    card.add_css_class("convolution-card");

    // Transport and readouts: a round play control and two large values.
    let top = adw::WrapBox::new();
    top.set_child_spacing(10);
    top.set_line_spacing(10);
    let play = gtk::ToggleButton::new();
    play.set_icon_name("media-playback-start-symbolic");
    play.add_css_class("tone-play");
    play.set_valign(gtk::Align::Center);
    play.set_tooltip_text(Some("Play a test tone through this output's EQ"));
    play.update_property(&[gtk::accessible::Property::Label("Play tone")]);
    top.append(&play);
    let readout = |value: &str, caption: &str| {
        let tile = gtk::Box::new(gtk::Orientation::Vertical, 2);
        tile.add_css_class("tone-readout");
        let value = gtk::Label::new(Some(value));
        value.set_xalign(0.0);
        value.add_css_class("tone-value");
        let caption = gtk::Label::new(Some(caption));
        caption.set_xalign(0.0);
        caption.add_css_class("section-label");
        tile.append(&value);
        tile.append(&caption);
        (tile, value)
    };
    let (frequency_tile, frequency_label) = readout("1.00 kHz", "FREQUENCY");
    let (level_tile, level_label) = readout("−36 dBFS", "LEVEL");
    top.append(&frequency_tile);
    top.append(&level_tile);
    card.append(&top);

    let signal = Segmented::new(&["SINE", "PINK NOISE"], 0);
    let band = Segmented::new(&["FULL", "OCTAVE", "⅓ OCTAVE"], 2);
    band.set_sensitive(false);
    let ears = Segmented::new(&["LEFT", "BOTH", "RIGHT"], 1);
    let choices = adw::WrapBox::new();
    choices.set_child_spacing(10);
    choices.set_line_spacing(8);
    for segmented in [&signal, &band, &ears] {
        choices.append(&segmented.root);
    }
    card.append(&choices);

    let slider = |range: (f64, f64, f64), value: f64| {
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, range.0, range.1, range.2);
        scale.set_value(value);
        scale.set_hexpand(true);
        scale.set_draw_value(false);
        scale
    };
    let frequency = slider((0.0, 1.0, 0.001), tone_position(1_000.0));
    frequency.set_increments(1.0 / 120.0, 1.0 / 30.0);
    frequency.update_property(&[gtk::accessible::Property::Label("Graph tone frequency")]);
    let level = slider((-60.0, TONE_MAX_LEVEL_DB, 1.0), -36.0);
    level.update_property(&[gtk::accessible::Property::Label("Tone level")]);
    level.set_tooltip_text(Some(
        "Level before the EQ. Pink noise matches a sine's loudness at the same setting \
         and stops at −22 dBFS, where its peaks reach the sine's −12 dBFS limit.",
    ));
    // Each slider gets a caption, as the readouts above them do.
    for (caption, scale) in [("FREQUENCY", &frequency), ("LEVEL", &level)] {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let label = gtk::Label::new(Some(caption));
        label.add_css_class("section-label");
        label.set_width_chars(10);
        label.set_xalign(0.0);
        row.append(&label);
        row.append(scale);
        card.append(&row);
    }

    // One-click corrections at the tone's frequency.
    let fix_caption = gtk::Label::new(Some("ADJUST 1.00 kHz"));
    fix_caption.set_xalign(0.0);
    fix_caption.add_css_class("section-label");
    card.append(&fix_caption);
    let fix_row = adw::WrapBox::new();
    fix_row.set_child_spacing(8);
    fix_row.set_line_spacing(8);
    let mut fixes = Vec::new();
    for (text, delta) in [
        ("−3 dB", -3.0),
        ("−1 dB", -1.0),
        ("+1 dB", 1.0),
        ("+3 dB", 3.0),
    ] {
        let button = gtk::Button::with_label(text);
        button.add_css_class("tone-fix");
        button.set_tooltip_text(Some(
            "Add a peak filter here for the selected ears, or adjust the one already here",
        ));
        fix_row.append(&button);
        fixes.push((button, delta));
    }
    card.append(&fix_row);
    page.append(&card);
    let ui = Rc::new(ToneUi {
        play,
        signal,
        band,
        ears,
        frequency,
        frequency_label,
        level,
        level_label,
        fix_caption,
        fixes,
        capped_at: Cell::new(None),
        sweep: Cell::new(None),
        sweep_id: Cell::new(0),
    });
    (page, ui)
}

fn tone_settings(ui: &ToneUi) -> serde_json::Value {
    serde_json::json!({
        "signal": if ui.signal.selected() == 1 { "pink" } else { "sine" },
        "band": match ui.band.selected() { 0 => "full", 1 => "octave", _ => "third" },
        "ears": match ui.ears.selected() { 0 => "left", 2 => "right", _ => "both" },
        "frequency": tone_frequency(ui.frequency.value()),
        "level_db": ui.level.value(),
        "sweep": ui.sweep.get().map(|(start, rate, id)| serde_json::json!({
            "start": start,
            "octaves_per_second": rate,
            "id": id,
        })),
    })
}

/// The correction caption: the width the next press uses, or that a boost
/// reached its limit at this frequency.
fn update_fix_caption(ui: &ToneUi, frequency: f64) {
    let width = tone_fix_octaves(ui, frequency);
    let capped = ui
        .capped_at
        .get()
        .is_some_and(|at| (at / frequency).log2().abs() < 1.0 / 48.0);
    if !capped {
        ui.capped_at.set(None);
    }
    ui.fix_caption.set_text(&match width {
        Some(_) if capped => format!(
            "ADJUST {}  ·  BOOST LIMIT +{:.0} dB REACHED",
            format_band_frequency(frequency),
            editing::tone_fix::BOOST_CAP_DB
        ),
        Some(octaves) => format!(
            "ADJUST {}  ·  Q {:.1}",
            format_band_frequency(frequency),
            editing::tone_fix::q_for_octaves(octaves)
        ),
        None => "CHOOSE A SINE OR A NOISE BAND TO ADJUST".to_owned(),
    });
}

/// Send the tone's settings (which also keeps it alive), or stop it.
fn push_tone(model: &Model, ui: &ToneUi, device_drop: &gtk::DropDown, status: &gtk::Label) {
    if model.tasks.is_closed() {
        return;
    }
    let frequency = tone_frequency(ui.frequency.value());
    ui.frequency_label
        .set_text(&format_band_frequency(frequency));
    update_fix_caption(ui, frequency);
    let width = tone_fix_octaves(ui, frequency);
    for (button, _) in &ui.fixes {
        button.set_sensitive(width.is_some());
    }
    ui.level_label
        .set_text(&format!("{:.0} dBFS", ui.level.value()).replace('-', "−"));
    ui.band.set_sensitive(ui.signal.selected() == 1);
    if !ui.play.is_active() {
        model.overlay.borrow_mut().tone = None;
        return;
    }
    model.overlay.borrow_mut().tone = Some(frequency);
    let key = model
        .devices
        .borrow()
        .get(device_drop.selected() as usize)
        .filter(|device| device.connected)
        .map(|device| device.key.as_storage_key());
    let Some(key) = key else {
        status.set_text("Connect an output to play a tone");
        ui.play.set_active(false);
        return;
    };
    model.live_worker.tone(key, tone_settings(ui));
}

/// Q of the fix filter: as wide as what the listener was hearing.
/// How wide a correction from the tone panel is, in octaves, or `None` for
/// full-range noise, which cannot locate a problem at the cursor. A sine or
/// a third-octave band follows `editing::tone_fix::q_at`; an octave band of
/// noise gets an octave.
fn tone_fix_octaves(ui: &ToneUi, frequency: f64) -> Option<f64> {
    use editing::tone_fix::{octaves_for_q, q_at};
    match (ui.signal.selected(), ui.band.selected()) {
        (1, 0) => None,
        (1, 1) => Some(1.0),
        _ => Some(octaves_for_q(q_at(frequency))),
    }
}

/// Add `delta_db` at `frequency` for `channels`; see `editing::tone_fix`.
fn apply_tone_fix(
    document: &mut ProfileDocument,
    frequency: f64,
    octaves: f64,
    channels: ChannelSelection,
    delta_db: f64,
) -> Option<editing::tone_fix::Outcome> {
    editing::tone_fix::apply(
        document,
        frequency,
        octaves,
        channels,
        delta_db,
        |document| can_add_filter(document, channels),
    )
}

#[allow(clippy::too_many_arguments)]
fn wire_tone(
    window: &adw::ApplicationWindow,
    model: &Rc<Model>,
    ui: &Rc<ToneUi>,
    device_drop: &gtk::DropDown,
    filter_list: &gtk::FlowBox,
    text_view: &gtk::TextView,
    analysis_label: &gtk::Label,
    graph: &gtk::DrawingArea,
    status: &gtk::Label,
) {
    let push = Rc::new({
        let model = model.clone();
        let ui = ui.clone();
        let device_drop = device_drop.clone();
        let status = status.clone();
        let graph = graph.clone();
        move || {
            push_tone(&model, &ui, &device_drop, &status);
            graph.queue_draw();
        }
    });
    ui.play.connect_toggled({
        let model = model.clone();
        let push = push.clone();
        let analysis_label = analysis_label.clone();
        move |play| {
            play.set_icon_name(if play.is_active() {
                "media-playback-stop-symbolic"
            } else {
                "media-playback-start-symbolic"
            });
            if !play.is_active() {
                model.live_worker.stop_tone();
            }
            push();
            // Hold the gain from now until the tone stops, then resume matching.
            model.tone_hold.set(None);
            tone_hold(&model);
            let preview = model
                .document
                .borrow()
                .as_ref()
                .map(|document| preview_analysis(&model, document));
            if let Some(preview) = preview {
                set_analysis_label(&analysis_label, &preview);
                *model.analysis.borrow_mut() = Some(preview);
            }
            schedule_live(&model);
        }
    });
    ui.signal.connect_changed({
        let ui = ui.clone();
        let push = push.clone();
        move || {
            // Lowering the limit pulls a louder setting down with it.
            let upper = if ui.signal.selected() == 1 {
                NOISE_MAX_LEVEL_DB
            } else {
                TONE_MAX_LEVEL_DB
            };
            ui.level.adjustment().set_upper(upper);
            if ui.level.value() > upper {
                ui.level.set_value(upper);
            }
            push();
        }
    });
    for segmented in [&ui.band, &ui.ears] {
        let push = push.clone();
        segmented.connect_changed(move || push());
    }
    for scale in [&ui.frequency, &ui.level] {
        let push = push.clone();
        scale.connect_value_changed(move |_| push());
    }
    {
        let push = push.clone();
        device_drop.connect_selected_notify(move |_| push());
    }
    // Renew the tone while it plays; the service stops it five seconds after
    // the last renewal, so a crashed editor cannot leave a tone running.
    let tone_timer = gtk::glib::timeout_add_seconds_local(2, {
        let ui = ui.clone();
        let push = push.clone();
        move || {
            if ui.play.is_active() {
                push();
            }
            gtk::glib::ControlFlow::Continue
        }
    });
    model.tasks.track(tone_timer);
    // The graph's listener remains available while editing bands. Text/IR
    // navigation is wired at the stacks, and closing still stops playback.
    window.connect_close_request({
        let model = model.clone();
        move |_| {
            model.live_worker.stop_tone();
            gtk::glib::Propagation::Proceed
        }
    });

    let buffer = text_view.buffer();
    for (button, delta) in &ui.fixes {
        let delta = *delta;
        button.connect_clicked({
            let model = model.clone();
            let ui = ui.clone();
            let buffer = buffer.clone();
            let filter_list = filter_list.clone();
            let analysis_label = analysis_label.clone();
            let graph = graph.clone();
            let status = status.clone();
            move |_| {
                let frequency = tone_frequency(ui.frequency.value());
                let channels = match ui.ears.selected() {
                    0 => ChannelSelection::Left,
                    2 => ChannelSelection::Right,
                    _ => ChannelSelection::All,
                };
                let changed = {
                    let mut document = model.document.borrow_mut();
                    let Some(document) = document.as_mut() else {
                        return;
                    };
                    let Some(octaves) = tone_fix_octaves(&ui, frequency) else {
                        return;
                    };
                    apply_tone_fix(document, frequency, octaves, channels, delta).map(|outcome| {
                        (
                            outcome,
                            serialize_profile(document),
                            document.clone(),
                            preview_analysis(&model, document),
                        )
                    })
                };
                let Some((outcome, text, snapshot, preview)) = changed else {
                    status.set_text("This profile already has 64 bands on one channel");
                    return;
                };
                // Unchanged at the boost limit: say so and stop.
                let Some(index) = outcome.index else {
                    ui.capped_at.set(Some(frequency));
                    update_fix_caption(&ui, frequency);
                    status.set_text(&format!(
                        "Boosts from the tone panel stop at +{:.0} dB here; drag the band for more",
                        editing::tone_fix::BOOST_CAP_DB
                    ));
                    return;
                };
                model.selected_filter.set(Some(index));
                set_editor_text(&model, &buffer, &text);
                rebuild_filter_list(&filter_list, &snapshot, &model, &buffer, &graph);
                set_analysis_label(&analysis_label, &preview);
                *model.analysis.borrow_mut() = Some(preview);
                graph.queue_draw();
                // The status line is soon replaced by the save message; the
                // panel's caption keeps the notice until the tone moves.
                if outcome.capped {
                    ui.capped_at.set(Some(frequency));
                    update_fix_caption(&ui, frequency);
                }
                status.set_text(&if outcome.capped {
                    format!(
                        "Boost held to +{:.0} dB at {}: tone-panel boosts stop there. Drag the band for more.",
                        editing::tone_fix::BOOST_CAP_DB,
                        format_band_frequency(frequency)
                    )
                } else {
                    format!(
                        "{} {:.0} dB at {}",
                        if delta < 0.0 { "Cut" } else { "Boosted" },
                        delta.abs(),
                        format_band_frequency(frequency)
                    )
                });
            }
        });
    }
}

fn update_convolution_ui(ui: &ConvolutionUi, profile: &ProfileDocument) {
    ui.syncing.set(true);
    if let Some(convolution) = profile.convolutions.first() {
        let file_name = convolution
            .path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("Impulse response");
        ui.file_name.set_text(file_name);
        let layout = ui.layout.get();
        ui.file_path.set_text(&match layout {
            Some(layout) if layout.is_matrix() => {
                format!("{} · {}", convolution.path.display(), layout.label())
            }
            _ => convolution.path.display().to_string(),
        });
        ui.channel.set_selected(match convolution.channels {
            ChannelSelection::All => 0,
            ChannelSelection::Left => 1,
            ChannelSelection::Right => 2,
        });
        // A multichannel IR already says which input reaches which ear.
        let matrix = layout.is_some_and(ImpulseLayout::is_matrix);
        ui.channel.set_sensitive(!matrix);
        ui.channel
            .set_tooltip_text(matrix.then_some("This impulse response feeds both ears"));
        ui.remove.set_sensitive(true);
    } else {
        ui.file_name.set_text("None loaded");
        ui.file_path.set_text(
            "WAV, FLAC, AIFF, or OGG · up to 10 seconds · mono or stereo (true-stereo and 7.1 BRIRs also work)",
        );
        ui.channel.set_selected(0);
        ui.channel.set_sensitive(true);
        ui.channel.set_tooltip_text(None);
        ui.remove.set_sensitive(false);
    }
    ui.syncing.set(false);
}

/// Open a freshly loaded profile on the page that holds its processing: the
/// impulse response when that is all it has, otherwise the filters.
fn show_profile_page(ui: &ConvolutionUi, profile: &ProfileDocument) {
    let _ = profile;
    (ui.sync_tabs)();
}

struct GraphToneUi {
    tone: Rc<ToneUi>,
    /// Plays the tone at the graph's tone line; lives in the footer.
    play: gtk::ToggleButton,
    cursor: gtk::ToggleButton,
    sweep: gtk::ToggleButton,
}

/// Seconds a sweep takes across the whole range, from the speed menu.
fn speed_seconds(speed: &gtk::DropDown) -> f64 {
    match speed.selected() {
        0 => 15.0,
        2 => 60.0,
        _ => 30.0,
    }
}

/// Hand a sweep from slider position `start` to the service, which plays it.
/// Each sweep gets a new id, so starting the same one again restarts it.
fn start_sweep(tone: &ToneUi, start: f64, full_seconds: f64) {
    let id = tone.sweep_id.get().wrapping_add(1);
    tone.sweep_id.set(id);
    tone.sweep
        .set(Some((tone_frequency(start), sweep_rate(full_seconds), id)));
}

/// Octaves per second for a sweep across 20 Hz–20 kHz in `full_seconds`.
fn sweep_rate(full_seconds: f64) -> f64 {
    1000.0_f64.log2() / full_seconds.max(1.0)
}

fn sweep_position(start: f64, elapsed_seconds: f64, full_seconds: f64) -> f64 {
    (start + elapsed_seconds.max(0.0) / full_seconds.max(1.0)).clamp(0.0, 1.0)
}

fn build_graph_tone(tone: &Rc<ToneUi>) -> (adw::WrapBox, GraphToneUi) {
    let row = adw::WrapBox::builder()
        .child_spacing(8)
        .line_spacing(8)
        .build();
    row.add_css_class("graph-listen");
    let play = gtk::ToggleButton::new();
    {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        content.append(&gtk::Image::from_icon_name("audio-volume-high-symbolic"));
        content.append(&gtk::Label::new(Some("TONE GEN")));
        play.set_child(Some(&content));
    }
    play.set_tooltip_text(Some(
        "Play a test tone at the graph's tone line. The output level holds while it plays, \
         so a band change sounds like exactly that change. Pause music first.",
    ));
    play.update_property(&[gtk::accessible::Property::Label("Tone generator")]);
    let sweep = gtk::ToggleButton::with_label("Sweep");
    sweep.set_tooltip_text(Some(
        "Move a sine tone upward through the graph. Turn Sweep off to hold the current frequency.",
    ));
    let cursor = gtk::ToggleButton::with_label("Tone cursor");
    cursor.set_tooltip_text(Some(
        "Drag anywhere on the graph to move the tone frequency. Turn off to edit EQ points.",
    ));
    let speed = gtk::DropDown::from_strings(&["15 s", "30 s", "60 s"]);
    speed.set_selected(1);
    speed.update_property(&[gtk::accessible::Property::Label("Full sweep duration")]);
    let frequency = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.001);
    frequency.set_draw_value(false);
    frequency.set_size_request(120, -1);
    frequency.set_value(tone.frequency.value());
    frequency.update_property(&[gtk::accessible::Property::Label(
        "Graph tone frequency slider",
    )]);
    let readout = gtk::Label::new(Some("1.00 kHz"));
    readout.add_css_class("level-code");
    let ears = gtk::DropDown::from_strings(&["Both ears", "Left ear", "Right ear"]);
    ears.update_property(&[gtk::accessible::Property::Label("Graph tone ears")]);
    // The tone page below carries frequency, ears, and the corrections.
    for widget in [
        sweep.upcast_ref::<gtk::Widget>(),
        speed.upcast_ref(),
        cursor.upcast_ref(),
    ] {
        row.append(widget);
    }
    play.connect_toggled({
        let tone = tone.clone();
        move |button| tone.play.set_active(button.is_active())
    });
    // A playing tone follows the pointer on the graph unless it sweeps; turn
    // Tone cursor off to edit bands while it plays. Stopping hands the graph
    // back to the bands.
    tone.play.connect_toggled({
        let play = play.clone();
        let sweep = sweep.clone();
        let cursor = cursor.clone();
        move |button| {
            play.set_active(button.is_active());
            if button.is_active() {
                if !sweep.is_active() {
                    cursor.set_active(true);
                }
            } else {
                sweep.set_active(false);
                cursor.set_active(false);
            }
        }
    });
    frequency.connect_value_changed({
        let tone = tone.clone();
        move |scale| tone.frequency.set_value(scale.value())
    });
    tone.frequency.connect_value_changed({
        let frequency = frequency.clone();
        let readout = readout.clone();
        move |scale| {
            frequency.set_value(scale.value());
            readout.set_text(&format_band_frequency(tone_frequency(scale.value())));
        }
    });
    ears.connect_selected_notify({
        let tone = tone.clone();
        move |drop| {
            tone.ears.buttons[match drop.selected() {
                1 => 0,
                2 => 2,
                _ => 1,
            }]
            .set_active(true);
        }
    });
    for (index, button) in tone.ears.buttons.iter().enumerate() {
        let ears = ears.clone();
        button.connect_toggled(move |b| {
            if b.is_active() {
                ears.set_selected(match index {
                    0 => 1,
                    2 => 2,
                    _ => 0,
                });
            }
        });
    }
    let clock = Rc::new(RefCell::new(None::<(std::time::Instant, f64)>));
    // The sweep advances on the frame clock, only while it runs.
    let ticking = Rc::new(RefCell::new(None::<gtk::TickCallbackId>));
    sweep.connect_toggled({
        let tone = tone.clone();
        let clock = clock.clone();
        let speed = speed.clone();
        let ticking = ticking.clone();
        let cursor = cursor.clone();
        move |button| {
            if button.is_active() {
                // A sweep moves the tone itself; the graph goes back to bands.
                cursor.set_active(false);
                tone.signal.buttons[0].set_active(true);
                if tone.frequency.value() >= 0.999 {
                    tone.frequency.set_value(0.0);
                }
                let start = tone.frequency.value();
                *clock.borrow_mut() = Some((std::time::Instant::now(), start));
                start_sweep(&tone, start, speed_seconds(&speed));
                tone.play.set_active(true);
                if ticking.borrow().is_none() {
                    let tick = button.add_tick_callback({
                        let tone = tone.clone();
                        let clock = clock.clone();
                        let speed = speed.clone();
                        move |sweep, _| {
                            let Some((start, position)) = *clock.borrow() else {
                                return gtk::glib::ControlFlow::Break;
                            };
                            let seconds = speed_seconds(&speed);
                            let next =
                                sweep_position(position, start.elapsed().as_secs_f64(), seconds);
                            tone.frequency.set_value(next);
                            if next >= 1.0 {
                                sweep.set_active(false);
                                tone.play.set_active(false);
                            }
                            gtk::glib::ControlFlow::Continue
                        }
                    });
                    *ticking.borrow_mut() = Some(tick);
                }
            } else {
                *clock.borrow_mut() = None;
                tone.sweep.set(None);
                if let Some(tick) = ticking.borrow_mut().take() {
                    tick.remove();
                }
            }
        }
    });
    speed.connect_selected_notify({
        let clock = clock.clone();
        let tone = tone.clone();
        move |drop| {
            let running = clock.borrow().is_some();
            if running {
                let start = tone.frequency.value();
                *clock.borrow_mut() = Some((std::time::Instant::now(), start));
                start_sweep(&tone, start, speed_seconds(drop));
            }
        }
    });
    (
        row,
        GraphToneUi {
            tone: tone.clone(),
            play,
            cursor,
            sweep,
        },
    )
}

struct ListeningUi {
    undo: gtk::Button,
    redo: gtk::Button,
    reference: gtk::ToggleButton,
    bass: knob::Knob,
    tilt: knob::Knob,
    manual_preamp: gtk::ToggleButton,
    syncing: Cell<bool>,
}

/// The listening controls, for placing in the header, A/B menu, and footer.
struct ListeningWidgets {
    undo: gtk::Button,
    redo: gtk::Button,
    reference: gtk::ToggleButton,
    capture: gtk::Button,
    bass: knob::LabeledKnob,
    tilt: knob::LabeledKnob,
    manual_preamp: gtk::ToggleButton,
}

fn submit_live(model: &Rc<Model>, save: bool) {
    if model.tasks.is_closed() {
        return;
    }
    let Some(id) = model.current_id.borrow().clone() else {
        return;
    };
    let Some(document) = model.document.borrow().clone() else {
        return;
    };
    if !document.is_activatable() {
        return;
    }
    let text = serialize_profile(&document);
    let reference = model
        .reference
        .borrow()
        .clone()
        .filter(|snapshot| {
            parse_text(&document.name, &snapshot.text).convolutions == document.convolutions
        })
        .map(|snapshot| live_client::Reference {
            text: snapshot.text,
            trim: snapshot.trim,
        });
    let hear_reference = reference.is_some() && model.hear_reference.get();
    let hold_gain_db = tone_hold(model);
    let key = serde_json::to_string(&(
        &id,
        &document.name,
        &text,
        model.manual_trim.get(),
        &reference,
        hear_reference,
        hold_gain_db,
    ))
    .unwrap_or_default();
    let revision = if model.last_submitted.borrow().as_ref() != Some(&key) {
        *model.last_submitted.borrow_mut() = Some(key);
        let next = model.live_revision.get().wrapping_add(1);
        model.live_revision.set(next);
        next
    } else {
        model.live_revision.get()
    };
    model.live_worker.submit(live_client::Draft {
        sync_base: model.sync_base.borrow().clone(),
        revision,
        id,
        name: document.name,
        text,
        trim: model.manual_trim.get(),
        reference,
        hear_reference,
        hold_gain_db,
        save,
    });
}

/// The gain to hold while the tone generator plays: taken from the open
/// profile's analysis the first time it is asked for after the tone starts.
fn tone_hold(model: &Model) -> Option<f64> {
    let playing = model
        .graph_tone
        .borrow()
        .as_ref()
        .is_some_and(|ui| ui.tone.play.is_active());
    if !playing {
        model.tone_hold.set(None);
    } else if model.tone_hold.get().is_none() {
        model.tone_hold.set(
            model
                .analysis
                .borrow()
                .as_ref()
                .map(|analysis| analysis.effective_gain_db),
        );
    }
    LEVEL_HELD.with(|held| held.set(model.tone_hold.get().is_some()));
    model.tone_hold.get()
}

/// How far below full scale the loudest tone plays (the service's limit is
/// -12 dBFS), so how far a held gain may exceed music's clipping safety.
const TONE_HEADROOM_DB: f64 = 11.0;

/// Shows the service's held gain in an analysis, as `hold_output_gain` does.
fn apply_tone_hold(model: &Model, analysis: &mut ProfileAnalysis) {
    let Some(held) = model.tone_hold.get() else {
        return;
    };
    let peak = analysis.left.peak_db.max(analysis.right.peak_db);
    let ceiling = -1.0 - peak + TONE_HEADROOM_DB;
    analysis.effective_gain_db = held.min(ceiling);
    analysis.safety_attenuation_db =
        analysis.effective_gain_db - analysis.match_gain_db - analysis.manual_trim_db;
    analysis.headroom_limited = held > ceiling + 0.005;
}

fn schedule_live(model: &Rc<Model>) {
    if model.tasks.is_closed() {
        return;
    }
    model
        .live_revision
        .set(model.live_revision.get().wrapping_add(1));
    if model.pending_live.borrow().is_some() {
        return;
    }
    let model = model.clone();
    let callback = model.clone();
    *model.pending_live.borrow_mut() = Some(gtk::glib::timeout_add_local_once(
        std::time::Duration::from_millis(35),
        move || {
            callback.pending_live.borrow_mut().take();
            submit_live(&callback, false);
        },
    ));
}

fn schedule_checkpoint(model: &Rc<Model>) {
    if model.tasks.is_closed() {
        return;
    }
    if let Some(timer) = model.pending_checkpoint.borrow_mut().take() {
        timer.remove();
    }
    let model = model.clone();
    let callback = model.clone();
    *model.pending_checkpoint.borrow_mut() = Some(gtk::glib::timeout_add_local_once(
        std::time::Duration::from_millis(300),
        move || {
            callback.pending_checkpoint.borrow_mut().take();
            callback.history.borrow_mut().checkpoint();
        },
    ));
}

/// Whether the open profile differs from its saved version.
fn is_dirty(model: &Model) -> bool {
    let Some(id) = model.current_id.borrow().clone() else {
        return false;
    };
    let document = model.document.borrow();
    let Some(document) = document.as_ref() else {
        return false;
    };
    let profiles = model.profiles.borrow();
    let Some(saved) = profiles.iter().find(|profile| profile.id == id) else {
        return false;
    };
    let mut canonical = model.saved_canonical.borrow_mut();
    if canonical.0 != saved.text || canonical.1.is_empty() {
        *canonical = (
            saved.text.clone(),
            serialize_profile(&parse_text(&saved.name, &saved.text)),
        );
    }
    document.name != saved.name
        || (model.manual_trim.get() - saved.manual_trim_db).abs() > 1e-9
        || serialize_profile(document) != canonical.1
}

fn refresh_dirty(model: &Model) {
    model.unsaved.set(is_dirty(model));
    update_save_ui(model);
}

/// Shows Save and Revert, and a dot after the profile's name, while it has
/// unsaved edits.
fn update_save_ui(model: &Model) {
    let ui = model.save_ui.borrow();
    let Some(ui) = ui.as_ref() else {
        return;
    };
    let unsaved = model.unsaved.get();
    ui.save.set_visible(unsaved);
    ui.revert.set_visible(unsaved);
    if let Some(document) = model.document.borrow().as_ref() {
        let text = if unsaved {
            format!("{} •", document.name)
        } else {
            document.name.clone()
        };
        set_profile_menu_text(&ui.profile_menu, &text);
    }
}

/// Writes the open profile.
fn save_profile(model: &Rc<Model>) {
    if !model.unsaved.get() {
        return;
    }
    if let Some(timer) = model.pending_checkpoint.borrow_mut().take() {
        timer.remove();
    }
    model.history.borrow_mut().checkpoint();
    submit_live(model, true);
    refresh_dirty(model);
}

/// With unsaved edits, asks to save or discard them first. `then` hears
/// whether to go ahead; with nothing unsaved it goes ahead at once.
fn confirm_unsaved(
    model: &Rc<Model>,
    parent: &impl IsA<gtk::Widget>,
    then: impl FnOnce(bool) + 'static,
) {
    if !model.unsaved.get() {
        then(true);
        return;
    }
    let name = model
        .document
        .borrow()
        .as_ref()
        .map(|document| document.name.clone())
        .unwrap_or_default();
    let dialog = adw::AlertDialog::new(
        Some(&format!("Save changes to “{name}”?")),
        Some("You're hearing your edits, but they haven't been saved."),
    );
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("discard", "Discard");
    dialog.add_response("save", "Save");
    dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    let model = model.clone();
    let then = std::cell::RefCell::new(Some(then));
    dialog.connect_response(None, move |_, response| {
        let Some(then) = then.borrow_mut().take() else {
            return;
        };
        match response {
            "save" => {
                *model.after_save.borrow_mut() = Some(Box::new(then));
                save_profile(&model);
            }
            "discard" => {
                model.unsaved.set(false);
                update_save_ui(&model);
                then(true);
            }
            _ => then(false),
        }
    });
    dialog.present(Some(parent));
}

fn set_editor_text(model: &Rc<Model>, buffer: &gtk::TextBuffer, text: &str) {
    model.syncing_text.set(true);
    buffer.set_text(text);
    model.syncing_text.set(false);
    if model.loading.get() {
        return;
    }
    let name = model
        .document
        .borrow()
        .as_ref()
        .map(|d| d.name.clone())
        .unwrap_or_default();
    let document = parse_text(name, text);
    if !document.is_activatable() {
        return;
    }
    *model.document.borrow_mut() = Some(document.clone());
    let preview = preview_analysis(model, &document);
    if let Some(label) = model.analysis_label.borrow().as_ref() {
        set_analysis_label(label, &preview);
    }
    *model.analysis.borrow_mut() = Some(preview);
    remember_edit(model);
    schedule_live(model);
    schedule_checkpoint(model);
}

fn remember_edit(model: &Rc<Model>) {
    if !model.restoring_history.get()
        && let Some(document) = model.document.borrow().as_ref()
    {
        model.history.borrow_mut().record(editing::Snapshot {
            text: serialize_profile(document),
            trim: model.manual_trim.get(),
        });
    }
    refresh_dirty(model);
    sync_listening(model);
}

fn sync_listening(model: &Model) {
    let ui = model.listening.borrow();
    let Some(ui) = ui.as_ref() else {
        return;
    };
    ui.syncing.set(true);
    ui.undo.set_sensitive(model.history.borrow().can_undo());
    ui.redo.set_sensitive(model.history.borrow().can_redo());
    let compatible = model.document.borrow().as_ref().is_some_and(|document| {
        model.reference.borrow().as_ref().is_some_and(|snapshot| {
            parse_text(&document.name, &snapshot.text).convolutions == document.convolutions
        })
    });
    ui.reference.set_sensitive(compatible);
    if !compatible {
        model.hear_reference.set(false);
    }
    ui.reference.set_active(model.hear_reference.get());
    if let Some(document) = model.document.borrow().as_ref() {
        ui.bass.set_value(editing::bass_db(document));
        ui.tilt.set_value(editing::tilt_db_per_octave(document));
        ui.manual_preamp.set_active(document.manual_preamp);
        ui.manual_preamp.set_label(if document.manual_preamp {
            "MANUAL"
        } else {
            "AUTO GAIN"
        });
    }
    ui.syncing.set(false);
}

fn build_listening_controls(
    window: &adw::ApplicationWindow,
    model: &Rc<Model>,
    buffer: &gtk::TextBuffer,
    list: &gtk::FlowBox,
    graph: &gtk::DrawingArea,
    trim: &knob::Knob,
    status: &gtk::Label,
) -> ListeningWidgets {
    let undo = gtk::Button::from_icon_name("edit-undo-symbolic");
    let redo = gtk::Button::from_icon_name("edit-redo-symbolic");
    for (button, name) in [(&undo, "Undo"), (&redo, "Redo")] {
        button.add_css_class("bar-icon");
        button.set_tooltip_text(Some(name));
        button.update_property(&[gtk::accessible::Property::Label(name)]);
    }
    let reference = gtk::ToggleButton::with_label("HEAR START");
    reference.set_tooltip_text(Some(
        "Compare your captured starting sound and current EQ at the same estimated perceived level",
    ));
    let capture = gtk::Button::with_label("CAPTURE START");
    for (button, name) in [
        (reference.upcast_ref::<gtk::Button>(), "Hear starting sound"),
        (&capture, "Capture start"),
    ] {
        button.add_css_class("menu-secondary");
        button.reset_relation(gtk::AccessibleRelation::LabelledBy);
        button.update_property(&[gtk::accessible::Property::Label(name)]);
    }
    capture.set_tooltip_text(Some(
        "Use the current EQ as the new starting sound for comparison",
    ));
    let bass = knob::LabeledKnob::new(
        knob::Knob::new(-12.0, 12.0, 0.0, knob::Taper::Linear, true),
        "Bass",
        |value| signed_db(value, 1),
    );
    bass.knob.set_tooltip_text(Some(
        "Broad low shelf at 105 Hz. This adjustment remains editable as a normal EQ band.",
    ));
    let tilt = knob::LabeledKnob::new(
        knob::Knob::new(
            -MAX_TILT_DB_PER_OCTAVE,
            MAX_TILT_DB_PER_OCTAVE,
            0.0,
            knob::Taper::Linear,
            true,
        ),
        "Tilt",
        |value| signed_db(value, 2),
    );
    tilt.knob.set_tooltip_text(Some(
        "Slope in dB per octave across the whole range, pivoting at 1 kHz. \
         Positive is brighter; negative is warmer. −0.5 is about +3 dB at 20 Hz and −2 dB at 20 kHz.",
    ));
    let manual_preamp = gtk::ToggleButton::with_label("AUTO GAIN");
    manual_preamp.add_css_class("preamp-mode");
    manual_preamp.set_valign(gtk::Align::Center);
    manual_preamp.set_focus_on_click(false);
    manual_preamp.set_tooltip_text(Some(
        "Auto matches loudness and leaves room for boosts. Manual uses your preamp and the \
         Output knob as set; a limiter still stops peaks above −1 dBFS.",
    ));
    manual_preamp.reset_relation(gtk::AccessibleRelation::LabelledBy);
    manual_preamp.update_property(&[gtk::accessible::Property::Label("Manual preamp")]);
    *model.listening.borrow_mut() = Some(ListeningUi {
        undo: undo.clone(),
        redo: redo.clone(),
        reference: reference.clone(),
        bass: bass.knob.clone(),
        tilt: tilt.knob.clone(),
        manual_preamp: manual_preamp.clone(),
        syncing: Cell::new(false),
    });
    manual_preamp.connect_toggled({
        let model = model.clone();
        let buffer = buffer.clone();
        let graph = graph.clone();
        let trim = trim.clone();
        move |button| {
            if model.loading.get()
                || model
                    .listening
                    .borrow()
                    .as_ref()
                    .is_some_and(|ui| ui.syncing.get())
            {
                return;
            }
            let manual = button.is_active();
            // Manual starts at the level now playing, so nothing jumps;
            // automatic starts from its own match again.
            let level = if manual {
                model
                    .analysis
                    .borrow()
                    .as_ref()
                    .map_or(0.0, |analysis| analysis.effective_gain_db)
            } else {
                0.0
            };
            let level = ((level * 10.0).floor() / 10.0).clamp(-24.0, 24.0);
            let text = {
                let mut document = model.document.borrow_mut();
                let Some(document) = document.as_mut() else {
                    return;
                };
                document.manual_preamp = manual;
                serialize_profile(document)
            };
            model.manual_trim.set(level);
            let loading = model.loading.replace(true);
            trim.set_value(level);
            model.loading.set(loading);
            set_editor_text(&model, &buffer, &text);
            graph.queue_draw();
        }
    });
    for (button, backwards) in [(&undo, true), (&redo, false)] {
        button.connect_clicked({
            let model = model.clone();
            let buffer = buffer.clone();
            let list = list.clone();
            let graph = graph.clone();
            let trim = trim.clone();
            move |_| {
                let snapshot = {
                    let mut history = model.history.borrow_mut();
                    if backwards {
                        history.undo()
                    } else {
                        history.redo()
                    }
                };
                let Some(snapshot) = snapshot else {
                    return;
                };
                model.restoring_history.set(true);
                model.hear_reference.set(false);
                model.manual_trim.set(snapshot.trim);
                model.loading.set(true);
                trim.set_value(snapshot.trim);
                model.loading.set(false);
                let name = model
                    .document
                    .borrow()
                    .as_ref()
                    .map(|d| d.name.clone())
                    .unwrap_or_default();
                *model.document.borrow_mut() = Some(parse_text(&name, &snapshot.text));
                set_editor_text(&model, &buffer, &snapshot.text);
                model.restoring_history.set(false);
                if let Some(document) = model.document.borrow().as_ref().cloned() {
                    rebuild_filter_list(&list, &document, &model, &buffer, &graph);
                }
                sync_listening(&model);
                graph.queue_draw();
            }
        });
    }
    reference.connect_toggled({
        let model = model.clone();
        move |button| {
            if model
                .listening
                .borrow()
                .as_ref()
                .is_some_and(|ui| ui.syncing.get())
            {
                return;
            }
            model.hear_reference.set(button.is_active());
            submit_live(&model, false);
        }
    });
    capture.connect_clicked({
        let model = model.clone();
        let status = status.clone();
        move |_| {
            if let Some(document) = model.document.borrow().as_ref() {
                *model.reference.borrow_mut() = Some(editing::Snapshot {
                    text: serialize_profile(document),
                    trim: model.manual_trim.get(),
                });
            }
            model.hear_reference.set(false);
            sync_listening(&model);
            submit_live(&model, false);
            status.set_text("Starting sound captured; comparisons are level matched");
        }
    });
    for (spin, is_bass) in [(&bass.knob, true), (&tilt.knob, false)] {
        spin.connect_value_changed({
            let model = model.clone();
            let buffer = buffer.clone();
            let graph = graph.clone();
            let list = list.clone();
            let status = status.clone();
            move |spin| {
                if model.loading.get()
                    || model
                        .listening
                        .borrow()
                        .as_ref()
                        .is_some_and(|ui| ui.syncing.get())
                {
                    return;
                }
                let result = {
                    let mut document = model.document.borrow_mut();
                    let Some(document) = document.as_mut() else {
                        return;
                    };
                    (if is_bass {
                        editing::set_bass(document, spin.value())
                    } else {
                        editing::set_tilt(document, spin.value())
                    })
                    .map(|()| document.clone())
                };
                match result {
                    Ok(document) => {
                        model.hear_reference.set(false);
                        set_editor_text(&model, &buffer, &serialize_profile(&document));
                        rebuild_filter_list(&list, &document, &model, &buffer, &graph);
                        graph.queue_draw();
                    }
                    Err(error) => {
                        status.set_text(&error);
                        sync_listening(&model);
                    }
                }
            }
        });
    }
    let shortcuts = gtk::ShortcutController::new();
    shortcuts.set_scope(gtk::ShortcutScope::Managed);
    for (trigger, button) in [
        ("<Control>z", undo.clone()),
        ("<Control><Shift>z", redo.clone()),
    ] {
        shortcuts.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string(trigger),
            Some(gtk::CallbackAction::new(move |widget, _| {
                if !button.is_mapped() {
                    return gtk::glib::Propagation::Proceed;
                }
                // Text entries keep their native text-editing undo behavior.
                if widget.root().and_then(|r| r.focus()).is_some_and(|f| {
                    f.is::<gtk::TextView>() || f.is::<gtk::Text>() || f.is::<gtk::Entry>()
                }) {
                    return gtk::glib::Propagation::Proceed;
                }
                button.emit_clicked();
                gtk::glib::Propagation::Stop
            })),
        ));
    }
    window.add_controller(shortcuts);
    ListeningWidgets {
        undo,
        redo,
        reference,
        capture,
        bass,
        tilt,
        manual_preamp,
    }
}

/// A band's chip in the footer: its symbol and frequency; selects the band.
struct BandTile {
    select: gtk::ToggleButton,
    glyph: gtk::DrawingArea,
    /// The band number, coloured by ear as its node on the graph is.
    number: gtk::Label,
    label: gtk::Label,
}

/// The selected band's panel, floating beside its node on the graph.
struct BandUi {
    root: gtk::Box,
    overlay: gtk::Overlay,
    kind: Segmented,
    channels: Segmented,
    frequency: knob::Knob,
    gain: knob::Knob,
    q: knob::Knob,
    value_editors: [gtk::Stack; 3],
    editing_target: RefCell<(Option<String>, Option<usize>)>,
    enabled: gtk::ToggleButton,
    tiles: Vec<BandTile>,
    /// Add band, kept as the last item among the chips so it wraps with them.
    add: gtk::Button,
    syncing: Rc<Cell<bool>>,
}

/// The band types the editor offers, as Squiglink does. Imported profiles may
/// still hold other types; they play and show their symbol until changed.
const BAND_KINDS: [FilterKind; 3] = [
    FilterKind::LowShelf,
    FilterKind::Peaking,
    FilterKind::HighShelf,
];
/// Chip height and the gap between chip rows, matching the CSS.
const BAND_CHIP_HEIGHT: i32 = 30;
const BAND_CHIP_SPACING: i32 = 8;
const BAND_KIND_LABELS: [&str; 3] = ["LS", "PK", "HS"];
const BAND_KIND_NAMES: [&str; 3] = ["Low shelf", "Peak", "High shelf"];

fn kind_name(kind: FilterKind) -> &'static str {
    match kind {
        FilterKind::Peaking => "Peak",
        FilterKind::LowShelf => "Low shelf",
        FilterKind::HighShelf => "High shelf",
        FilterKind::LowPass => "Low pass",
        FilterKind::HighPass => "High pass",
        FilterKind::BandPass => "Band pass",
        FilterKind::Notch => "Notch",
        FilterKind::AllPass => "All pass",
    }
}

/// Where the band panel sits relative to its node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelSide {
    Below,
    Above,
    Right,
    Left,
}

/// Gap between the node and the panel, in px.
const PANEL_GAP: f64 = 32.0;
/// Keep the panel this far inside the graph, in px.
const PANEL_MARGIN: f64 = 8.0;

/// Top-left corner of the panel on `side` of `node`, kept inside the graph.
fn panel_origin(
    side: PanelSide,
    node: (f64, f64),
    size: (f64, f64),
    area: (f64, f64),
) -> (f64, f64) {
    let (x, y) = node;
    let (panel_width, panel_height) = size;
    let (left, top) = match side {
        PanelSide::Below => (x - panel_width / 2.0, y + PANEL_GAP),
        PanelSide::Above => (x - panel_width / 2.0, y - PANEL_GAP - panel_height),
        PanelSide::Right => (x + PANEL_GAP, y - panel_height / 2.0),
        PanelSide::Left => (x - PANEL_GAP - panel_width, y - panel_height / 2.0),
    };
    (
        left.clamp(
            PANEL_MARGIN,
            (area.0 - panel_width - PANEL_MARGIN).max(PANEL_MARGIN),
        ),
        top.clamp(
            PANEL_MARGIN,
            (area.1 - panel_height - PANEL_MARGIN).max(PANEL_MARGIN),
        ),
    )
}

/// Whether the panel on `side` would sit over the node itself.
fn panel_covers_node(
    side: PanelSide,
    node: (f64, f64),
    size: (f64, f64),
    area: (f64, f64),
) -> bool {
    let (left, top) = panel_origin(side, node, size, area);
    let pad = 12.0;
    node.0 >= left - pad
        && node.0 <= left + size.0 + pad
        && node.1 >= top - pad
        && node.1 <= top + size.1 + pad
}

/// A predictable spot next to the node: below it in the upper half of the
/// graph, above it in the lower half, beside it only when neither fits.
/// `previous` holds while it still clears the node, so the panel doesn't hop.
fn steady_panel_side(
    node: (f64, f64),
    size: (f64, f64),
    area: (f64, f64),
    previous: Option<PanelSide>,
) -> PanelSide {
    if let Some(previous) = previous
        && !panel_covers_node(previous, node, size, area)
    {
        return previous;
    }
    let (first, second) = if node.1 < area.1 / 2.0 {
        (PanelSide::Below, PanelSide::Above)
    } else {
        (PanelSide::Above, PanelSide::Below)
    };
    [first, second, PanelSide::Right, PanelSide::Left]
        .into_iter()
        .find(|side| !panel_covers_node(*side, node, size, area))
        .unwrap_or(first)
}

/// Build the selected band's floating panel and place it on `overlay`, which
/// holds the graph. It follows the band's node as it moves.
fn build_band_editor(
    model: &Rc<Model>,
    buffer: &gtk::TextBuffer,
    graph: &gtk::DrawingArea,
    list: &gtk::FlowBox,
    overlay: &gtk::Overlay,
    add: &gtk::Button,
) {
    // One strip: filter type, the three knobs, then ear, power and delete.
    // On a narrow graph the knobs take one row and the buttons another.
    let strip = adw::WrapBox::builder()
        .child_spacing(14)
        .line_spacing(8)
        .build();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&strip);
    root.add_css_class("band-panel");
    root.add_css_class("band-strip");
    root.set_halign(gtk::Align::Start);
    root.set_valign(gtk::Align::Start);
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    top.set_valign(gtk::Align::Center);
    let kind = Segmented::new(&BAND_KIND_LABELS, 1);
    kind.root.add_css_class("kind-picker");
    for ((button, name), filter_kind) in kind.buttons.iter().zip(BAND_KIND_NAMES).zip(BAND_KINDS) {
        button.set_child(Some(&glyph::widget(filter_kind, 26, 16)));
        button.set_tooltip_text(Some(name));
        // The text label `with_label` pointed at is gone; name the glyph button directly.
        button.reset_relation(gtk::AccessibleRelation::LabelledBy);
        button.update_property(&[gtk::accessible::Property::Label(name)]);
    }
    kind.root.set_valign(gtk::Align::Center);
    strip.append(&kind.root);
    let channels = Segmented::new(&["L", "L+R", "R"], 1);
    channels.root.add_css_class("ear-picker");
    for (button, name) in channels
        .buttons
        .iter()
        .zip(["Left ear", "Both ears", "Right ear"])
    {
        button.set_tooltip_text(Some(name));
        button.reset_relation(gtk::AccessibleRelation::LabelledBy);
        button.update_property(&[gtk::accessible::Property::Label(name)]);
    }
    top.append(&channels.root);
    let enabled = gtk::ToggleButton::new();
    enabled.set_icon_name("system-shutdown-symbolic");
    enabled.add_css_class("band-power");
    enabled.set_tooltip_text(Some("Band on or off"));
    enabled.update_property(&[gtk::accessible::Property::Label("Selected band enabled")]);
    top.append(&enabled);
    let remove = gtk::Button::from_icon_name("window-close-symbolic");
    remove.add_css_class("band-remove");
    remove.set_tooltip_text(Some("Delete band"));
    remove.update_property(&[gtk::accessible::Property::Label("Delete selected band")]);
    let pin = crate::band_panel::pin_button();
    top.append(&pin);
    top.append(&remove);

    let knobs = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    knobs.set_valign(gtk::Align::Center);
    let frequency = knob::LabeledKnob::inline(
        knob::Knob::new(20.0, 20_000.0, 1_000.0, knob::Taper::Log, false),
        "Freq",
        format_band_frequency,
    );
    let gain = knob::LabeledKnob::inline(
        knob::Knob::new(-24.0, 24.0, 0.0, knob::Taper::Linear, true),
        "Gain",
        |value| format!("{} dB", signed_db(value, 1)),
    );
    let q = knob::LabeledKnob::inline(
        knob::Knob::new(0.1, 20.0, 1.0, knob::Taper::Log, false),
        "Q",
        |value| format!("{value:.2}"),
    );
    for (control, label) in [(&frequency, "Frequency"), (&gain, "Gain"), (&q, "Q")] {
        control
            .knob
            .update_property(&[gtk::accessible::Property::Label(&format!(
                "Selected band {label}"
            ))]);
        knobs.append(&control.root);
    }
    strip.append(&knobs);
    strip.append(&top);
    crate::band_panel::balance_rows(overlay, &root, &strip, &kind.root, &knobs);
    root.set_visible(false);
    overlay.add_overlay(&root);
    // Clicks on the panel leave keyboard focus on the graph, so the arrow
    // keys keep editing the selected band.
    for button in kind.buttons.iter().chain(&channels.buttons) {
        button.set_focus_on_click(false);
    }
    enabled.set_focus_on_click(false);
    remove.set_focus_on_click(false);

    crate::band_panel::attach(
        overlay,
        graph,
        &root,
        &[&frequency.knob, &gain.knob, &q.knob],
        (&pin, "output_panel_pin"),
        {
            let model = Rc::downgrade(model);
            move || {
                let model = model.upgrade()?;
                let index = model.selected_filter.get()?;
                let document = model.document.borrow();
                let filter = document.as_ref()?.filters.get(index)?;
                Some(crate::band_panel::Anchor {
                    index,
                    frequency: filter.frequency,
                    gain_db: filter.gain_db,
                })
            }
        },
    );
    let syncing = Rc::new(Cell::new(false));
    for (button, filter_kind) in kind.buttons.iter().zip(BAND_KINDS) {
        button.connect_toggled({
            let model = model.clone();
            let buffer = buffer.clone();
            let graph = graph.clone();
            let syncing = syncing.clone();
            move |button| {
                if !syncing.get()
                    && button.is_active()
                    && let Some(index) = model.selected_filter.get()
                {
                    update_filter(&model, &buffer, &graph, index, |filter| {
                        filter.kind = filter_kind
                    });
                }
            }
        });
    }
    for (button, selection) in channels.buttons.iter().zip([
        ChannelSelection::Left,
        ChannelSelection::All,
        ChannelSelection::Right,
    ]) {
        button.connect_toggled({
            let model = model.clone();
            let buffer = buffer.clone();
            let graph = graph.clone();
            let syncing = syncing.clone();
            move |button| {
                if !syncing.get()
                    && button.is_active()
                    && let Some(index) = model.selected_filter.get()
                {
                    update_filter(&model, &buffer, &graph, index, |filter| {
                        filter.channels = selection
                    });
                }
            }
        });
    }
    for (control, parameter) in [(&frequency, 0), (&gain, 1), (&q, 2)] {
        control.knob.connect_value_changed({
            let model = model.clone();
            let buffer = buffer.clone();
            let graph = graph.clone();
            let syncing = syncing.clone();
            move |knob| {
                if !syncing.get()
                    && let Some(index) = model.selected_filter.get()
                {
                    update_filter(&model, &buffer, &graph, index, |filter| match parameter {
                        0 => filter.frequency = knob.value(),
                        1 => filter.gain_db = knob.value(),
                        _ => filter.set_q(knob.value()),
                    });
                }
            }
        });
    }
    enabled.connect_active_notify({
        let model = model.clone();
        let buffer = buffer.clone();
        let graph = graph.clone();
        let syncing = syncing.clone();
        move |button| {
            if !syncing.get()
                && let Some(index) = model.selected_filter.get()
            {
                update_filter(&model, &buffer, &graph, index, |filter| {
                    filter.enabled = button.is_active()
                });
            }
        }
    });
    remove.connect_clicked({
        let model = model.clone();
        let buffer = buffer.clone();
        let graph = graph.clone();
        let list = list.clone();
        move |_| {
            if let Some(index) = model.selected_filter.get() {
                remove_band(&model, &buffer, &graph, &list, index);
            }
        }
    });
    *model.bands.borrow_mut() = Some(BandUi {
        root,
        overlay: overlay.clone(),
        kind,
        channels,
        value_editors: [frequency.value_editor, gain.value_editor, q.value_editor],
        editing_target: RefCell::new((None, None)),
        frequency: frequency.knob,
        gain: gain.knob,
        q: q.knob,
        enabled,
        tiles: Vec::new(),
        add: add.clone(),
        syncing,
    });
}

/// The enabled band whose node is under (x, y) on the graph, if any.
fn band_at(document: &ProfileDocument, x: f64, y: f64, width: f64, height: f64) -> Option<usize> {
    let width = width.max(1.0);
    let height = height.max(1.0);
    document
        .filters
        .iter()
        .enumerate()
        .filter(|(_, filter)| filter.enabled)
        .map(|(index, filter)| {
            let (px, py) =
                graph::filter_point_position(filter.frequency, filter.gain_db, width, height);
            (index, (px - x).hypot(py - y))
        })
        .filter(|(_, distance)| *distance <= 16.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

/// Delete one band as its own undo step. The next band (or the last) stays
/// selected only if this one was, so deleting from the graph or a chip
/// does not open another band's panel. Returns whether a band was removed.
/// While Tone cursor is on, the graph moves the tone; band gestures wait.
fn tone_cursor_active(model: &Model) -> bool {
    model
        .graph_tone
        .borrow()
        .as_ref()
        .is_some_and(|ui| ui.cursor.is_active())
}

fn remove_band(
    model: &Rc<Model>,
    buffer: &gtk::TextBuffer,
    graph: &gtk::DrawingArea,
    list: &gtk::FlowBox,
    index: usize,
) -> bool {
    model.history.borrow_mut().checkpoint();
    // The ring would otherwise land on the band that takes this index.
    model.overlay.borrow_mut().hovered = None;
    let snapshot = {
        let mut document = model.document.borrow_mut();
        let Some(document) = document.as_mut() else {
            return false;
        };
        if index >= document.filters.len() {
            return false;
        }
        document.filters.remove(index);
        let selected = model.selected_filter.get();
        model.selected_filter.set(match selected {
            _ if document.filters.is_empty() => None,
            Some(current) if current == index => Some(index.min(document.filters.len() - 1)),
            Some(current) if current > index => Some(current - 1),
            other => other,
        });
        document.clone()
    };
    set_editor_text(model, buffer, &serialize_profile(&snapshot));
    *model.analysis.borrow_mut() = Some(preview_analysis(model, &snapshot));
    rebuild_filter_list(list, &snapshot, model, buffer, graph);
    graph.queue_draw();
    true
}

/// Refresh values in place, keeping keyboard focus and an in-progress knob drag.
fn sync_band_ui(model: &Model) {
    let document = model.document.borrow();
    let Some(profile) = document.as_ref() else {
        return;
    };
    let ui = model.bands.borrow();
    let Some(ui) = ui.as_ref() else {
        return;
    };
    ui.syncing.set(true);
    let selected = model.selected_filter.get();
    let target = (model.current_id.borrow().clone(), selected);
    if *ui.editing_target.borrow() != target {
        for editor in &ui.value_editors {
            editor.set_visible_child_name("value");
        }
        *ui.editing_target.borrow_mut() = target;
    }
    for (index, (tile, filter)) in ui.tiles.iter().zip(&profile.filters).enumerate() {
        tile.select.set_active(selected == Some(index));
        if filter.enabled {
            tile.select.remove_css_class("disabled-band");
        } else {
            tile.select.add_css_class("disabled-band");
        }
        glyph::set_kind(&tile.glyph, filter.kind);
        tile.number.set_text(&(index + 1).to_string());
        for (class, channels) in [
            ("left", ChannelSelection::Left),
            ("right", ChannelSelection::Right),
        ] {
            if filter.channels == channels {
                tile.number.add_css_class(class);
            } else {
                tile.number.remove_css_class(class);
            }
        }
        tile.label
            .set_text(&compact_band_frequency(filter.frequency));
        tile.select.set_tooltip_text(Some(&format!(
            "Band {} · {} · {} · {} dB · Q {:.2}{}\nRight-click to delete",
            index + 1,
            kind_name(filter.kind),
            format_band_frequency(filter.frequency),
            signed_db(filter.gain_db, 1),
            filter.q,
            if filter.enabled { "" } else { " · off" }
        )));
    }
    let filter = selected.and_then(|index| profile.filters.get(index));
    ui.root.set_visible(filter.is_some());
    if let Some(filter) = filter {
        // A type outside the three (from an imported profile) lights none.
        match BAND_KINDS.iter().position(|kind| *kind == filter.kind) {
            Some(kind) => ui.kind.buttons[kind].set_active(true),
            None => {
                for button in &ui.kind.buttons {
                    button.set_active(false);
                }
            }
        }
        ui.kind.root.set_tooltip_text(
            (!BAND_KINDS.contains(&filter.kind))
                .then(|| format!("{} · choose a type to change it", kind_name(filter.kind)))
                .as_deref(),
        );
        ui.channels.buttons[match filter.channels {
            ChannelSelection::Left => 0,
            ChannelSelection::All => 1,
            ChannelSelection::Right => 2,
        }]
        .set_active(true);
        ui.frequency.set_value(filter.frequency);
        ui.gain.set_value(filter.gain_db);
        ui.q.set_value(filter.q);
        ui.enabled.set_active(filter.enabled);
        // Gain and Q mean nothing for every type; dim what does not apply.
        let has_gain = matches!(
            filter.kind,
            FilterKind::Peaking | FilterKind::LowShelf | FilterKind::HighShelf
        );
        ui.gain.set_sensitive(has_gain);
        if filter.enabled {
            ui.root.remove_css_class("disabled-band");
        } else {
            ui.root.add_css_class("disabled-band");
        }
    }
    ui.overlay.queue_allocate();
    ui.syncing.set(false);
}

fn compact_band_frequency(frequency: f64) -> String {
    if frequency >= 1000.0 {
        format!("{:.1}k", frequency / 1000.0)
    } else {
        format!("{frequency:.0}")
    }
}

fn rebuild_filter_list(
    list: &gtk::FlowBox,
    profile: &ProfileDocument,
    model: &Rc<Model>,
    buffer: &gtk::TextBuffer,
    graph: &gtk::DrawingArea,
) {
    if profile.filters.is_empty() {
        model.selected_filter.set(None);
    } else if model
        .selected_filter
        .get()
        .is_some_and(|i| i >= profile.filters.len())
    {
        model.selected_filter.set(Some(profile.filters.len() - 1));
    }
    let add = model.bands.borrow().as_ref().map(|ui| ui.add.clone());
    // Autosaves and graph edits need value updates, not new chips.
    let count = profile.filters.len() as i32;
    let reuse = model
        .bands
        .borrow()
        .as_ref()
        .is_some_and(|ui| ui.tiles.len() == profile.filters.len())
        && !profile.filters.is_empty()
        && profile.graphic_eqs.is_empty()
        && list.child_at_index(count).and_then(|child| child.child())
            == add.as_ref().map(|add| add.clone().upcast())
        && list.child_at_index(count + 1).is_none();
    if reuse {
        sync_band_ui(model);
        return;
    }
    // + stays the last chip; take it out of its holder before clearing the
    // row, or a holder still alive (it had focus, say) keeps it parented and
    // the insert below fails, leaving the row without +.
    if let Some(holder) = add
        .as_ref()
        .and_then(|add| add.parent())
        .and_downcast::<gtk::FlowBoxChild>()
    {
        holder.set_child(None::<&gtk::Widget>);
    }
    list.remove_all();
    let syncing = model
        .bands
        .borrow()
        .as_ref()
        .map(|ui| ui.syncing.clone())
        .unwrap_or_default();
    let mut tiles = Vec::new();
    for (index, filter) in profile.filters.iter().enumerate() {
        let select = gtk::ToggleButton::new();
        select.add_css_class("band-chip");
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let symbol = glyph::widget(filter.kind, 20, 12);
        let number = gtk::Label::new(None);
        number.add_css_class("band-number");
        let label = gtk::Label::new(None);
        // Fixed slots, so numbers and frequencies align from chip to chip.
        number.set_width_chars(2);
        number.set_xalign(1.0);
        label.set_width_chars(5);
        label.set_xalign(1.0);
        content.append(&symbol);
        content.append(&number);
        content.append(&label);
        select.set_child(Some(&content));
        select.update_property(&[gtk::accessible::Property::Label(&format!(
            "Select band {}",
            index + 1
        ))]);
        select.connect_toggled({
            let model = model.clone();
            let graph = graph.clone();
            let syncing = syncing.clone();
            move |button| {
                if syncing.get() {
                    return;
                }
                // A second click on the selected chip closes its panel.
                let selected = model.selected_filter.get() == Some(index);
                if button.is_active() || selected {
                    model
                        .selected_filter
                        .set((button.is_active()).then_some(index));
                    sync_band_ui(&model);
                    graph.queue_draw();
                    // Arrow keys edit the band just selected.
                    graph.grab_focus();
                }
            }
        });
        // Right-click a chip to delete its band. Deferred, since deleting
        // rebuilds the chips, this one included.
        let secondary = gtk::GestureClick::new();
        secondary.set_button(gtk::gdk::BUTTON_SECONDARY);
        secondary.connect_pressed({
            let model = model.clone();
            let buffer = buffer.clone();
            let graph = graph.clone();
            let list = list.clone();
            move |click, _, _, _| {
                click.set_state(gtk::EventSequenceState::Claimed);
                let (model, buffer, graph, list) =
                    (model.clone(), buffer.clone(), graph.clone(), list.clone());
                gtk::glib::idle_add_local_once(move || {
                    let was_selected = model.selected_filter.get() == Some(index);
                    if remove_band(&model, &buffer, &graph, &list, index) && was_selected {
                        model.selected_filter.set(None);
                        sync_band_ui(&model);
                    }
                });
            }
        });
        select.add_controller(secondary);
        list.insert(&select, -1);
        tiles.push(BandTile {
            select,
            glyph: symbol,
            number,
            label,
        });
    }
    if let Some(ui) = model.bands.borrow_mut().as_mut() {
        ui.tiles = tiles;
    }
    for graphic in &profile.graphic_eqs {
        let chip = gtk::Label::new(Some(&format!(
            "GraphicEQ · {} points",
            graphic.points.len()
        )));
        chip.add_css_class("band-chip");
        list.insert(&chip, -1);
    }
    if profile.filters.is_empty() && profile.graphic_eqs.is_empty() {
        let empty = gtk::Label::new(Some("Double-click the graph to add a band"));
        empty.add_css_class("level-code");
        list.insert(&empty, -1);
    }
    if let Some(add) = add {
        list.insert(&add, -1);
    }
    sync_band_ui(model);
}

fn update_filter(
    model: &Rc<Model>,
    buffer: &gtk::TextBuffer,
    graph: &gtk::DrawingArea,
    index: usize,
    update: impl FnOnce(&mut Filter),
) {
    let (text, preview) = {
        let mut document = model.document.borrow_mut();
        let Some(document) = document.as_mut() else {
            return;
        };
        document.graphic_eqs.clear();
        let Some(filter) = document.filters.get_mut(index) else {
            return;
        };
        update(filter);
        (
            serialize_profile(document),
            preview_analysis(model, document),
        )
    };
    *model.analysis.borrow_mut() = Some(preview);
    sync_band_ui(model);
    graph.queue_draw();
    set_editor_text(model, buffer, &text);
}

fn can_add_filter(document: &ProfileDocument, channels: ChannelSelection) -> bool {
    let left_bands = document
        .filters
        .iter()
        .filter(|filter| {
            matches!(
                filter.channels,
                ChannelSelection::All | ChannelSelection::Left
            )
        })
        .count();
    let right_bands = document
        .filters
        .iter()
        .filter(|filter| {
            matches!(
                filter.channels,
                ChannelSelection::All | ChannelSelection::Right
            )
        })
        .count();
    (!matches!(channels, ChannelSelection::All | ChannelSelection::Left)
        || left_bands < MAX_FILTERS_PER_CHANNEL)
        && (!matches!(channels, ChannelSelection::All | ChannelSelection::Right)
            || right_bands < MAX_FILTERS_PER_CHANNEL)
}

/// The output picker's face: a dot, lit while the open profile plays on the
/// output, then the output's name. One button, so hover and focus cover both.
fn output_picker_factory(max_chars: i32) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let dot = gtk::Label::new(Some("●"));
        dot.add_css_class("route-dot");
        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_width_chars(8);
        label.set_max_width_chars(max_chars);
        label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        row.append(&dot);
        row.append(&label);
        item.set_child(Some(&row));
    });
    factory.connect_bind(|_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(label) = item
            .child()
            .and_then(|row| row.last_child())
            .and_downcast::<gtk::Label>()
        else {
            return;
        };
        let Some(value) = item.item().and_downcast::<gtk::StringObject>() else {
            return;
        };
        label.set_text(&value.string());
        label.set_tooltip_text(Some(&value.string()));
    });
    factory
}

/// List rows that show whole names up to `max_chars`, then shorten the middle.
fn ellipsized_string_factory(max_chars: i32) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_width_chars(8);
        label.set_max_width_chars(max_chars);
        label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        item.set_child(Some(&label));
    });
    factory.connect_bind(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(label) = item.child().and_downcast::<gtk::Label>() else {
            return;
        };
        let Some(value) = item.item().and_downcast::<gtk::StringObject>() else {
            return;
        };
        let text = value.string();
        // Ask for the whole name, so the list grows to fit it; only names
        // longer than `max_chars` are shortened, in the middle.
        let length = i32::try_from(text.chars().count()).unwrap_or(max_chars);
        label.set_width_chars(length.clamp(8, max_chars));
        label.set_text(&text);
        label.set_tooltip_text(Some(&text));
    });
    factory
}

fn format_band_frequency(frequency: f64) -> String {
    if frequency >= 1000.0 {
        format!("{:.2} kHz", frequency / 1000.0)
    } else {
        format!("{frequency:.0} Hz")
    }
}

fn comparison_candidate_name(model: &Model, profile_id: &str) -> String {
    if profile_id == COMPARISON_BYPASS_ID {
        return "OFF · LEVEL MATCHED".into();
    }
    model
        .profiles
        .borrow()
        .iter()
        .find(|profile| profile.id == profile_id)
        .map(|profile| profile.name.clone())
        .unwrap_or_else(|| "Missing profile".into())
}

fn refresh_comparison_ui(model: &Rc<Model>, drop: &gtk::DropDown, ui: &Rc<ComparisonUi>) {
    while let Some(child) = ui.candidates.first_child() {
        ui.candidates.remove(&child);
    }
    while let Some(child) = ui.listening.first_child() {
        ui.listening.remove(&child);
    }
    ui.checks.borrow_mut().clear();
    let Some(device) = model
        .devices
        .borrow()
        .get(drop.selected() as usize)
        .cloned()
    else {
        ui.menu.set_sensitive(false);
        ui.menu.set_label("A/B");
        ui.stack.set_visible_child_name("setup");
        ui.status.set_text("No output selected");
        return;
    };
    ui.menu.set_sensitive(matches!(device.channels, 1 | 2));
    let key = device.key.as_storage_key();
    let comparison = model.comparisons.borrow().get(&key).cloned();

    let mut candidates = Vec::with_capacity(model.profiles.borrow().len() + 1);
    candidates.push((
        COMPARISON_BYPASS_ID.to_owned(),
        "OFF · level matched".to_owned(),
    ));
    candidates.extend(
        model
            .profiles
            .borrow()
            .iter()
            .map(|profile| (profile.id.clone(), profile.name.clone())),
    );
    for (profile_id, name) in candidates {
        let check = gtk::ToggleButton::new();
        check.set_hexpand(true);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let label = gtk::Label::new(Some(&name));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let selected_mark = gtk::Label::new(None);
        selected_mark.add_css_class("comparison-mark");
        row.append(&label);
        row.append(&selected_mark);
        check.set_child(Some(&row));
        check.update_property(&[
            gtk::accessible::Property::Label(&format!("Include {name} in comparison")),
            gtk::accessible::Property::Description(
                "Select or remove this profile from the comparison bank draft.",
            ),
        ]);
        let selected = comparison
            .as_ref()
            .is_some_and(|comparison| comparison.profile_ids.contains(&profile_id));
        check.set_active(selected);
        selected_mark.set_text(if selected { "SELECTED" } else { "ADD" });
        check.add_css_class("comparison-candidate");
        ui.candidates.append(&check);
        ui.checks.borrow_mut().push((profile_id, check.clone()));
        check.connect_toggled({
            // These rows are rebuilt when the popover is reopened. Capturing
            // a strong Rc would form checks -> button -> closure -> checks and
            // leak every discarded candidate row.
            let checks = Rc::downgrade(&ui.checks);
            let status = ui.status.clone();
            let save = ui.save.clone();
            let selected_mark = selected_mark.clone();
            move |button| {
                let Some(checks) = checks.upgrade() else {
                    return;
                };
                let selected = checks
                    .borrow()
                    .iter()
                    .filter(|(_, candidate)| candidate.is_active())
                    .count();
                if selected > MAX_COMPARISON_PROFILES && button.is_active() {
                    button.set_active(false);
                    status.set_text(&format!(
                        "Choose no more than {MAX_COMPARISON_PROFILES} candidates"
                    ));
                    return;
                }
                selected_mark.set_text(if button.is_active() {
                    "SELECTED"
                } else {
                    "ADD"
                });
                save.set_sensitive((2..=MAX_COMPARISON_PROFILES).contains(&selected));
                status.set_text(&if selected < 2 {
                    format!("{selected} selected · choose at least two")
                } else {
                    format!("{selected} selected · ready to save")
                });
            }
        });
    }

    let selected_ids = comparison
        .as_ref()
        .map(|comparison| comparison.profile_ids.clone())
        .unwrap_or_default();
    ui.save
        .set_sensitive((2..=MAX_COMPARISON_PROFILES).contains(&selected_ids.len()));
    if let Some(comparison) = &comparison {
        ui.save.set_label("UPDATE COMPARISON");
        ui.delete.set_sensitive(true);
        ui.stack.set_visible_child_name("listen");

        for (index, profile_id) in comparison.profile_ids.iter().enumerate() {
            let name = comparison_candidate_name(model, profile_id);
            let button = gtk::Button::new();
            button.set_hexpand(true);
            button.add_css_class("comparison-listen");
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let label = gtk::Label::new(Some(&name));
            label.set_xalign(0.0);
            label.set_hexpand(true);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let state_text = if comparison.enabled && profile_id == &comparison.active_profile_id {
                "PLAYING".to_owned()
            } else {
                format!("ALT+{}", index + 1)
            };
            let state = gtk::Label::new(Some(&state_text));
            state.add_css_class("comparison-mark");
            row.append(&label);
            row.append(&state);
            button.set_child(Some(&row));
            if comparison.enabled && profile_id == &comparison.active_profile_id {
                button.add_css_class("active");
            }
            button.update_property(&[
                gtk::accessible::Property::Label(&format!("Listen to {name}")),
                gtk::accessible::Property::Description(
                    if comparison.enabled && profile_id == &comparison.active_profile_id {
                        "This is the profile currently playing."
                    } else {
                        "Switch immediately to this level-matched profile."
                    },
                ),
            ]);
            button.connect_clicked({
                let model = model.clone();
                let drop = drop.clone();
                let ui = Rc::downgrade(ui);
                let key = key.clone();
                let profile_id = profile_id.clone();
                move |_| match model.client.select_comparison_profile(&key, &profile_id) {
                    Ok(()) => {
                        if let Ok(comparisons) = model.client.comparisons() {
                            *model.comparisons.borrow_mut() = comparisons;
                        }
                        if let Ok(devices) = model.client.devices() {
                            *model.devices.borrow_mut() = devices;
                        }
                        let model = model.clone();
                        let drop = drop.clone();
                        if let Some(ui) = ui.upgrade() {
                            gtk::glib::idle_add_local_once(move || {
                                refresh_comparison_ui(&model, &drop, &ui);
                                update_device_controls(
                                    &model,
                                    &drop,
                                    &ui.device_state,
                                    &ui.assign,
                                    &ui.bypass,
                                );
                            });
                        }
                    }
                    Err(error) => {
                        if let Some(ui) = ui.upgrade() {
                            ui.status.set_text(&error.to_string());
                        }
                    }
                }
            });
            ui.listening.append(&button);
        }

        let active_name = comparison_candidate_name(model, &comparison.active_profile_id);
        if comparison.enabled {
            let active_position = comparison
                .profile_ids
                .iter()
                .position(|id| id == &comparison.active_profile_id)
                .unwrap_or_default()
                + 1;
            ui.menu.set_label(&format!(
                "A/B · {active_position}/{}",
                comparison.profile_ids.len()
            ));
            ui.menu.set_tooltip_text(Some(&format!(
                "BS.1770 K-weighted comparison · {active_name}"
            )));
            ui.status
                .set_text(&format!("LEVEL MATCHED · {active_name}"));
        } else {
            ui.menu.set_label("A/B · PAUSED");
            ui.menu
                .set_tooltip_text(Some("This output's comparison bank is paused"));
            ui.status.set_text("PAUSED · choose a profile to resume");
        }
    } else {
        ui.save.set_label("START COMPARISON");
        ui.delete.set_sensitive(false);
        ui.stack.set_visible_child_name("setup");
        ui.menu.set_label("A/B");
        ui.menu.set_tooltip_text(Some(
            "Compare profiles at a shared BS.1770 K-weighted pink-noise level",
        ));
        ui.status.set_text("Choose at least two candidates");
    }
}

fn install_comparison_shortcuts(
    window: &adw::ApplicationWindow,
    model: &Rc<Model>,
    device_drop: &gtk::DropDown,
    device_bypass: &gtk::ToggleButton,
    comparison_ui: &Rc<ComparisonUi>,
) {
    let controller = gtk::EventControllerKey::new();
    controller.connect_key_pressed({
        let model = model.clone();
        let drop = device_drop.clone();
        let bypass = device_bypass.clone();
        let ui = comparison_ui.clone();
        move |_, key, keycode, modifiers| {
            if !bypass.is_mapped() {
                return gtk::glib::Propagation::Proceed;
            }
            let character = key.to_unicode().map(|value| value.to_ascii_lowercase());
            if modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK)
                && character == Some('b')
                && bypass.is_sensitive()
            {
                bypass.set_active(!bypass.is_active());
                return gtk::glib::Propagation::Stop;
            }
            if !modifiers.contains(gtk::gdk::ModifierType::ALT_MASK) {
                return gtk::glib::Propagation::Proceed;
            }
            let Some(index) = comparison_slot(key, keycode) else {
                return gtk::glib::Propagation::Proceed;
            };
            let Some(device) = model
                .devices
                .borrow()
                .get(drop.selected() as usize)
                .cloned()
            else {
                return gtk::glib::Propagation::Proceed;
            };
            let key = device.key.as_storage_key();
            let Some(comparison) = model.comparisons.borrow().get(&key).cloned() else {
                return gtk::glib::Propagation::Proceed;
            };
            if !comparison.enabled {
                return gtk::glib::Propagation::Proceed;
            }
            let Some(profile_id) = comparison.profile_ids.get(index).cloned() else {
                return gtk::glib::Propagation::Proceed;
            };
            match model.client.select_comparison_profile(&key, &profile_id) {
                Ok(()) => {
                    if let Some(comparison) = model.comparisons.borrow_mut().get_mut(&key) {
                        comparison.active_profile_id = profile_id;
                    }
                    refresh_comparison_ui(&model, &drop, &ui);
                }
                Err(error) => ui.status.set_text(&error.to_string()),
            }
            gtk::glib::Propagation::Stop
        }
    });
    // Run before focused widgets, which would otherwise see the keys first.
    controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    window.add_controller(controller);
}

/// Bank slot for Alt+1…9 from the digit row or keypad. Layouts such as AZERTY
/// put symbols on the unshifted digit row, so the physical key also counts.
fn comparison_slot(key: gtk::gdk::Key, keycode: u32) -> Option<usize> {
    // XKB keycodes of the 1…9 keys on the digit row (evdev 2…10, plus 8).
    const DIGIT_ROW: std::ops::RangeInclusive<u32> = 10..=18;
    key.to_unicode()
        .and_then(|value| value.to_digit(10))
        .filter(|value| (1..=9).contains(value))
        .map(|value| value as usize - 1)
        .or_else(|| {
            DIGIT_ROW
                .contains(&keycode)
                .then(|| (keycode - DIGIT_ROW.start()) as usize)
        })
}

fn build_volume_controls(model: &Rc<Model>, device_drop: &gtk::DropDown) -> Rc<VolumeUi> {
    let content = menu::panel("Volume", None);
    // Each option is a section: its name and switch, what it does, and a
    // status line under that.
    let option = |caption: &str, name: &str, help: &str| {
        let section = menu::section(&content, caption);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        let label = gtk::Label::new(Some(name));
        label.add_css_class("menu-option");
        label.set_xalign(0.0);
        label.set_hexpand(true);
        let switch = gtk::Switch::new();
        switch.set_valign(gtk::Align::Center);
        switch.update_property(&[gtk::accessible::Property::Label(name)]);
        row.append(&label);
        row.append(&switch);
        section.append(&row);
        menu::help(&section, help);
        let status = menu::status(&section);
        status.add_css_class("menu-note");
        status.set_visible(false);
        status.connect_label_notify(|label| label.set_visible(!label.label().is_empty()));
        (switch, status)
    };
    let (in_dsp, level) = option(
        "KEYS",
        "Volume in MassiveEQ",
        "The volume keys set MassiveEQ's volume in even steps: each 1% is 0.5 dB, \
         so a 5% key press is 2.5 dB. The device keeps its own volume as the ceiling; \
         set it once in your sound settings.",
    );
    let (block_jumps, blocked) = option(
        "JUMPS",
        "Block volume jumps",
        "Undo any raise of more than 10% at once, as when an app or Bluetooth \
         headphones push the volume to 100%. Volume keys still work.",
    );
    let popover = gtk::Popover::new();
    popover.add_css_class("menu-popover");
    popover.set_child(Some(&content));
    let label = gtk::Label::new(Some("VOLUME"));
    let menu = gtk::MenuButton::new();
    menu.set_child(Some(&label));
    menu.add_css_class("footer-toggle");
    menu.set_valign(gtk::Align::Center);
    menu.set_popover(Some(&popover));
    menu.set_tooltip_text(Some("Volume in MassiveEQ and blocking volume jumps"));
    menu.update_property(&[gtk::accessible::Property::Label("Volume options")]);
    let ui = Rc::new(VolumeUi {
        menu,
        label,
        in_dsp,
        block_jumps,
        level,
        blocked,
        status: RefCell::new(serde_json::Value::Null),
        syncing: Cell::new(false),
    });
    for switch in [&ui.in_dsp, &ui.block_jumps] {
        switch.connect_active_notify({
            let model = model.clone();
            let drop = device_drop.clone();
            let ui = ui.clone();
            move |_| {
                if ui.syncing.get() {
                    return;
                }
                let Some(device) = model
                    .devices
                    .borrow()
                    .get(drop.selected() as usize)
                    .cloned()
                else {
                    return;
                };
                let key = device.key.as_storage_key();
                let result = model.client.set_volume_options(
                    &key,
                    ui.in_dsp.is_active(),
                    ui.block_jumps.is_active(),
                );
                if let Err(error) = result {
                    ui.blocked.set_text(&error.to_string());
                }
                if let Ok(status) = model.client.status() {
                    *ui.status.borrow_mut() = status;
                }
                refresh_volume_ui(&model, &drop, &ui);
            }
        });
    }
    device_drop.connect_selected_notify({
        let model = model.clone();
        let ui = ui.clone();
        move |drop| refresh_volume_ui(&model, drop, &ui)
    });
    ui
}

fn refresh_volume_ui(model: &Rc<Model>, drop: &gtk::DropDown, ui: &VolumeUi) {
    let device = model
        .devices
        .borrow()
        .get(drop.selected() as usize)
        .cloned();
    let status = ui.status.borrow();
    let volume = device.as_ref().and_then(|device| {
        status.pointer(&format!(
            "/volume/{}",
            json_pointer_key(&device.key.as_storage_key())
        ))
    });
    ui.menu.set_sensitive(volume.is_some());
    let flag = |name: &str| {
        volume
            .and_then(|volume| volume.get(name))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    };
    let (in_dsp, block_jumps) = (flag("in_dsp"), flag("block_jumps"));
    ui.syncing.set(true);
    ui.in_dsp.set_active(in_dsp);
    ui.block_jumps.set_active(block_jumps);
    ui.syncing.set(false);
    let assigned = device
        .as_ref()
        .is_some_and(|device| device.assigned_profile.is_some());
    let db = volume
        .and_then(|volume| volume.get("db"))
        .map(|db| db.as_f64());
    let (label, level) = match (in_dsp, db) {
        (false, _) => ("VOLUME".to_owned(), String::new()),
        (true, _) if !assigned => (
            "VOLUME".to_owned(),
            "Takes effect while a profile is applied to this output.".to_owned(),
        ),
        (true, Some(Some(db))) => (format!("VOL {db:+.1} dB"), format!("Now {db:+.1} dB")),
        (true, _) => ("VOL MUTED".to_owned(), "Now muted (0%)".to_owned()),
    };
    ui.label.set_text(&label);
    if in_dsp {
        ui.menu.add_css_class("volume-on");
    } else {
        ui.menu.remove_css_class("volume-on");
    }
    ui.level.set_text(&level);
    ui.level.set_visible(!level.is_empty());
    let blocked = volume
        .and_then(|volume| volume.get("last_blocked"))
        .filter(|jump| !jump.is_null())
        .map(blocked_jump_text)
        .unwrap_or_default();
    ui.blocked.set_text(&blocked);
    ui.blocked.set_visible(!blocked.is_empty());
}

/// A JSON pointer token for an object key (`~` and `/` are escaped).
fn json_pointer_key(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn blocked_jump_text(jump: &serde_json::Value) -> String {
    let percent = |name: &str| {
        jump.get(name)
            .and_then(serde_json::Value::as_f64)
            .map_or(0.0, |level| (level * 100.0).round())
    };
    let at = jump
        .get("at")
        .and_then(serde_json::Value::as_i64)
        .and_then(|at| gtk::glib::DateTime::from_unix_local(at).ok())
        .and_then(|time| time.format("%H:%M").ok())
        .map(|time| format!(" at {time}"))
        .unwrap_or_default();
    format!(
        "Blocked a jump from {:.0}% to {:.0}%{at}.",
        percent("from"),
        percent("to")
    )
}

fn install_editor_shortcut(window: &adw::ApplicationWindow, text_toggle: &gtk::ToggleButton) {
    let controller = gtk::EventControllerKey::new();
    controller.connect_key_pressed({
        let text_toggle = text_toggle.clone();
        move |_, key, _, modifiers| {
            if !text_toggle.is_mapped() {
                return gtk::glib::Propagation::Proceed;
            }
            let character = key.to_unicode().map(|value| value.to_ascii_lowercase());
            if !modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK) || character != Some('e') {
                return gtk::glib::Propagation::Proceed;
            }
            text_toggle.set_active(!text_toggle.is_active());
            gtk::glib::Propagation::Stop
        }
    });
    window.add_controller(controller);
}

fn update_device_controls(
    model: &Rc<Model>,
    drop: &gtk::DropDown,
    state: &gtk::Label,
    assign: &gtk::Button,
    bypass: &gtk::ToggleButton,
) {
    let Some(device) = model
        .devices
        .borrow()
        .get(drop.selected() as usize)
        .cloned()
    else {
        state.set_text("No output connected");
        assign.set_sensitive(false);
        drop.remove_css_class("routed");
        bypass.set_sensitive(false);
        update_live_indicators(model);
        return;
    };

    let device_key = device.key.as_storage_key();
    let pending_bypass = model.pending_device_bypass.borrow();
    let pending_bypassed = pending_bypass
        .as_ref()
        .filter(|pending| pending.device_key == device_key);
    let displayed_bypassed =
        displayed_device_bypass(&device_key, device.bypassed, pending_bypass.as_ref());
    model.syncing_device.set(true);
    let filters_active = !displayed_bypassed;
    if bypass.is_active() != filters_active {
        bypass.set_active(filters_active);
    }
    model.syncing_device.set(false);
    drop.set_tooltip_text(Some(&device.description));

    let assigned_name = device.assigned_profile.as_ref().and_then(|id| {
        model
            .profiles
            .borrow()
            .iter()
            .find(|profile| &profile.id == id)
            .map(|profile| profile.name.clone())
    });
    let selected_matches = device.assigned_profile.as_ref() == model.current_id.borrow().as_ref();
    let engine_error = {
        let status = model.service_status.borrow();
        status
            .pointer("/engine/errors")
            .and_then(|errors| errors.get(device.key.as_storage_key()))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let comparison = model
        .comparisons
        .borrow()
        .get(&device.key.as_storage_key())
        .filter(|comparison| comparison.enabled)
        .cloned();
    let has_ab_source = comparison.is_some() || assigned_name.is_some();

    let action: &str;
    if let Some(error) = engine_error {
        state.set_text(&format!("Last valid audio retained · {error}"));
        action = "Retry profile";
        assign.set_sensitive(model.current_id.borrow().is_some());
    } else if device.channels > 2 {
        state.set_text("Unsupported surround output · bypassed");
        action = "Unavailable";
        assign.set_sensitive(false);
    } else if let Some(comparison) = comparison {
        let active_name = comparison_candidate_name(model, &comparison.active_profile_id);
        state.set_text(&if displayed_bypassed {
            format!("Filters off · level matched to {active_name}")
        } else if comparison.active_profile_id == COMPARISON_BYPASS_ID {
            format!("Comparing · {active_name}")
        } else {
            format!("Comparing · {active_name} · level matched")
        });
        action = "Set selected as normal profile";
        assign.set_sensitive(model.current_id.borrow().is_some());
    } else if displayed_bypassed {
        state.set_text(&match assigned_name {
            Some(name) => format!("Filters off · level matched to {name}"),
            None => "Not applied · filters unavailable".to_owned(),
        });
        action = if selected_matches {
            "Unassign from output"
        } else {
            "Apply selected profile"
        };
        assign.set_sensitive(model.current_id.borrow().is_some());
    } else if let Some(name) = assigned_name {
        let surround = device.assigned_profile.as_ref().is_some_and(|id| {
            model.profiles.borrow().iter().any(|profile| {
                &profile.id == id && profile.impulse_layout == Some(ImpulseLayout::Surround71)
            })
        });
        state.set_text(&if surround {
            format!("Active · {name} · 7.1 surround")
        } else {
            format!("Active · {name}")
        });
        action = if selected_matches {
            "Unassign from output"
        } else {
            "Replace with selected"
        };
        assign.set_sensitive(model.current_id.borrow().is_some());
    } else {
        state.set_text("Not applied · output is unchanged");
        action = "Apply selected profile";
        assign.set_sensitive(model.current_id.borrow().is_some());
    }

    bypass.set_sensitive(
        pending_bypassed.is_none() && has_ab_source && matches!(device.channels, 1 | 2),
    );
    // Light the picker's dot only while this profile is audible on the
    // output: not with the engine off, its filters off, or A/B on the other.
    let routed = device.connected
        && !model.engine_off.get()
        && model.current_id.borrow().as_deref().is_some_and(|id| {
            let comparisons = model.comparisons.borrow();
            device.effective_profile_id(&comparisons) == Some(id)
                && device.is_filtering(&comparisons, displayed_bypassed)
        });
    if routed != drop.has_css_class("routed") {
        if routed {
            drop.add_css_class("routed");
        } else {
            drop.remove_css_class("routed");
        }
    }
    if let Some(group) = assign.parent() {
        let text = state.text();
        if group.tooltip_text().as_deref() != Some(text.as_str()) {
            group.set_tooltip_text(Some(&text));
        }
    }
    // The accent is for actions that put a profile on the output. The bar
    // shows a short verb; the full action is its name and tooltip.
    let (short, primary) = match action {
        "Apply selected profile" => ("Apply", true),
        "Replace with selected" => ("Replace", true),
        "Retry profile" => ("Retry", true),
        "Unassign from output" => ("Unassign", false),
        "Set selected as normal profile" => ("Make default", false),
        other => (other, false),
    };
    if primary {
        assign.add_css_class("primary");
    } else {
        assign.remove_css_class("primary");
    }
    assign.set_tooltip_text(Some(action));
    assign.update_property(&[gtk::accessible::Property::Label(action)]);
    // Set only on change: a label that changes text relayouts the window.
    if assign.label().as_deref() != Some(short) {
        assign.set_label(short);
    }
    std::mem::drop(pending_bypass);
    update_live_indicators(model);
}

/// Output to show at startup: the system default, else the first connected
/// output with a profile, else the first connected output.
fn preferred_device_index(devices: &[DeviceInfo]) -> Option<usize> {
    devices
        .iter()
        .position(|device| device.connected && device.is_default)
        .or_else(|| {
            devices
                .iter()
                .position(|device| device.connected && device.assigned_profile.is_some())
        })
        .or_else(|| devices.iter().position(|device| device.connected))
}

/// Output the editor should jump to after a device poll: a newly connected
/// output (the default one if several arrive), or a new system default.
/// Outputs are compared as hardware, so a Bluetooth headset switching between
/// its call and music routes does not count as a new arrival.
fn device_focus_target(old: &[DeviceInfo], new: &[DeviceInfo]) -> Option<usize> {
    let was_connected = |device: &DeviceInfo| {
        old.iter()
            .any(|previous| previous.connected && previous.same_hardware(device))
    };
    let arrived = new
        .iter()
        .enumerate()
        .filter(|(_, device)| device.connected && !was_connected(device))
        .collect::<Vec<_>>();
    if let Some((index, _)) = arrived
        .iter()
        .find(|(_, device)| device.is_default)
        .or(arrived.first())
    {
        return Some(*index);
    }
    let old_default = old
        .iter()
        .find(|device| device.connected && device.is_default);
    new.iter().position(|device| {
        device.connected
            && device.is_default
            && !old_default.is_some_and(|previous| previous.same_hardware(device))
    })
}

/// How long the editor waits after the last click, key press, or scroll before
/// a newly connected output may take it over.
const FOCUS_IDLE: std::time::Duration = std::time::Duration::from_secs(3);

/// The user is in the middle of something the editor should not pull away from.
fn user_is_busy(model: &Model) -> bool {
    if model.graph_dragging.get() {
        return true;
    }
    model
        .last_input
        .get()
        .is_some_and(|input| input.elapsed() < FOCUS_IDLE)
        || model
            .live
            .borrow()
            .as_ref()
            .is_some_and(|live| live.menus.iter().any(gtk::MenuButton::is_active))
}

/// Select the pending output and open the profile it plays. Always waits for
/// a pending save so an edit is not written to the wrong profile; focus that
/// comes from a device change also waits until the user is idle.
fn apply_pending_focus(
    model: &Rc<Model>,
    drop: &gtk::DropDown,
    profile_list: &gtk::ListBox,
    wait_for_idle: bool,
) {
    if model.pending_checkpoint.borrow().is_some()
        || (wait_for_idle && (user_is_busy(model) || model.unsaved.get()))
    {
        return;
    }
    let Some(key) = model.pending_focus.borrow_mut().take() else {
        return;
    };
    let index = model
        .devices
        .borrow()
        .iter()
        .position(|device| device.key.as_storage_key() == key);
    let Some(index) = index else {
        return;
    };
    if drop.selected() != index as u32 {
        model.restoring_device.set(true);
        drop.set_selected(index as u32);
        model.restoring_device.set(false);
    }
    focus_device_profile(model, index as u32, profile_list);
}

fn focus_device_profile(model: &Rc<Model>, device_index: u32, profile_list: &gtk::ListBox) {
    let target = model
        .devices
        .borrow()
        .get(device_index as usize)
        .and_then(|device| {
            device
                .effective_profile_id(&model.comparisons.borrow())
                .map(str::to_owned)
        });
    let Some(target) = target else {
        return;
    };
    if model.current_id.borrow().as_deref() == Some(target.as_str()) {
        return;
    }
    let position = model
        .profiles
        .borrow()
        .iter()
        .position(|profile| profile.id == target);
    if let Some(row) = position.and_then(|position| profile_list.row_at_index(position as i32)) {
        profile_list.select_row(Some(&row));
    }
}

/// Mark where the edited profile is playing, the profiles in use in the bank,
/// and whether the selected output is the system default.
fn update_live_indicators(model: &Rc<Model>) {
    let Some(live) = model.live.borrow().clone() else {
        return;
    };
    let devices = model.devices.borrow();
    let comparisons = model.comparisons.borrow();
    let pending_bypass = model.pending_device_bypass.borrow();
    let engine_off = model.engine_off.get();
    // Connected outputs set to this profile, split by whether it is audible.
    let users_of = |profile_id: &str| {
        let mut playing = Vec::new();
        let mut paused = Vec::new();
        for device in devices.iter().filter(|device| {
            device.connected && device.effective_profile_id(&comparisons) == Some(profile_id)
        }) {
            let bypassed = displayed_device_bypass(
                &device.key.as_storage_key(),
                device.bypassed,
                pending_bypass.as_ref(),
            );
            if !engine_off && device.is_filtering(&comparisons, bypassed) {
                playing.push(device.description.as_str());
            } else {
                paused.push(device.description.as_str());
            }
        }
        (playing, paused)
    };
    let disconnected_owners_of = |profile_id: &str| {
        devices
            .iter()
            .filter(|device| {
                !device.connected && device.assigned_profile.as_deref() == Some(profile_id)
            })
            .map(|device| device.description.as_str())
            .collect::<Vec<_>>()
    };
    let paused_reason = if engine_off {
        "engine off"
    } else {
        "filters off"
    };

    let current = model.current_id.borrow().clone();
    let (playing_on, paused_on) = current.as_deref().map(users_of).unwrap_or_default();
    let status = &live.profile_status;
    let (text, playing) = match (playing_on.as_slice(), paused_on.as_slice()) {
        ([], []) => ("Not playing".to_owned(), false),
        ([], paused) => (format!("{} · {paused_reason}", paused.join(", ")), false),
        ([only], _) => (format!("Playing on {only}"), true),
        (outputs, _) => (format!("Playing on {} outputs", outputs.len()), true),
    };
    status.set_text(&text);
    status.set_tooltip_text(Some(&match (playing_on.as_slice(), paused_on.as_slice()) {
        ([], []) => "This profile is not set on any connected output".to_owned(),
        ([], paused) => format!(
            "Set on {}, but not being applied: {paused_reason}",
            paused.join(", ")
        ),
        (outputs, _) => format!("Playing on {}", outputs.join(", ")),
    }));
    if playing {
        live.profile_tile.add_css_class("live");
    } else {
        live.profile_tile.remove_css_class("live");
    }
    status.set_visible(current.is_some());

    let selected = devices.get(live.device_drop.selected() as usize);
    live.output_status.set_text(match selected {
        Some(device) if !device.connected => "Not connected",
        Some(device) if device.is_default => "System output",
        Some(_) => "Available",
        None => "No outputs",
    });

    let profiles = model.profiles.borrow();
    for (index, profile) in profiles.iter().enumerate() {
        let (outputs, paused) = users_of(&profile.id);
        if let Some(row) = live
            .profile_list
            .row_at_index(index as i32)
            .and_downcast::<adw::ActionRow>()
        {
            if outputs.is_empty() {
                row.remove_css_class("playing");
            } else {
                row.add_css_class("playing");
            }
            let resting = disconnected_owners_of(&profile.id);
            row.set_subtitle(&if !outputs.is_empty() {
                format!("Playing on {}", outputs.join(", "))
            } else if !paused.is_empty() {
                format!("{} · {paused_reason}", paused.join(", "))
            } else if !resting.is_empty() {
                format!("{} · not connected", resting.join(", "))
            } else if profile.activatable {
                "Ready".to_owned()
            } else {
                "Needs attention".to_owned()
            });
        }
    }
}

fn displayed_device_bypass(
    device_key: &str,
    service_bypassed: bool,
    pending: Option<&PendingDeviceBypass>,
) -> bool {
    pending
        .filter(|pending| pending.device_key == device_key)
        .map(|pending| pending.bypassed)
        .unwrap_or(service_bypassed)
}

/// Whether playing audio reaches the graph at its own rate.
#[derive(Debug, PartialEq)]
enum SourceRate {
    Native,
    Resampled {
        source: u32,
        graph: u32,
        /// PipeWire would be allowed to switch to the source's rate.
        allowed: bool,
        /// Only one rate is allowed, so PipeWire can never switch.
        fixed: bool,
    },
}

fn source_rate(status: &serde_json::Value) -> Option<SourceRate> {
    let graph = status.pointer("/graph/rate")?.as_u64()? as u32;
    let streams = status.pointer("/graph/streams")?.as_array()?;
    let allowed = status
        .pointer("/graph/allowed_rates")
        .and_then(serde_json::Value::as_array)
        .map(|rates| {
            rates
                .iter()
                .filter_map(serde_json::Value::as_u64)
                .map(|rate| rate as u32)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let rates = streams
        .iter()
        .filter_map(|stream| stream.get("rate")?.as_u64())
        .map(|rate| rate as u32)
        .collect::<Vec<_>>();
    if rates.is_empty() {
        return None;
    }
    match rates.iter().find(|rate| **rate != graph) {
        None => Some(SourceRate::Native),
        Some(&source) => Some(SourceRate::Resampled {
            source,
            graph,
            allowed: allowed.contains(&source),
            fixed: allowed.len() <= 1,
        }),
    }
}

#[derive(Debug, Clone, PartialEq)]
struct OutputLatency {
    added_ms: f64,
    dsp_frames: u64,
    dsp_ms: f64,
    buffer_frames: u64,
    buffer_ms: f64,
    sample_rate: f64,
    cycle_frames: Option<u64>,
    process_average_us: Option<f64>,
}

pub(crate) fn format_rough_latency_ms(ms: f64, plus_unknown: bool) -> String {
    let suffix = if plus_unknown { "+" } else { "" };
    if !ms.is_finite() || ms < 0.05 {
        format!("~0 ms{suffix}")
    } else if ms < 1.0 {
        format!("<1 ms{suffix}")
    } else if ms < 10.0 {
        format!("~{ms:.1} ms{suffix}")
    } else {
        format!("~{ms:.0} ms{suffix}")
    }
}

fn default_device_key(model: &Model) -> Option<String> {
    model
        .devices
        .borrow()
        .iter()
        .find(|device| device.connected && device.is_default)
        .map(|device| device.key.as_storage_key())
}

fn active_output_engine<'a>(
    status: &'a serde_json::Value,
    default_key: Option<&str>,
) -> Option<&'a serde_json::Value> {
    let active = status.pointer("/engine/active")?.as_array()?;
    match default_key {
        Some(key) => active
            .iter()
            .find(|entry| entry.get("device").and_then(serde_json::Value::as_str) == Some(key)),
        None => active.first(),
    }
}

fn output_dsp_latency(
    status: &serde_json::Value,
    default_key: Option<&str>,
) -> Option<OutputLatency> {
    let active = active_output_engine(status, default_key)?;
    let number = |key: &str| active.get(key).and_then(serde_json::Value::as_f64);
    let sample_rate = number("sample_rate").filter(|rate| rate.is_finite() && *rate > 0.0)?;
    let dsp_frames = active
        .get("dsp_latency_frames")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let dsp_ms = number("dsp_latency_ms")
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or(dsp_frames as f64 * 1000.0 / sample_rate);
    let buffer_frames = active
        .get("buffer_latency_frames")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let buffer_ms = number("buffer_latency_ms")
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or(buffer_frames as f64 * 1000.0 / sample_rate);
    let added_ms = number("added_latency_ms")
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or(dsp_ms + buffer_ms);
    let cycle_frames = active
        .get("block_frames")
        .and_then(serde_json::Value::as_u64)
        .filter(|frames| *frames > 0)
        .or_else(|| {
            status
                .pointer("/graph/quantum")
                .and_then(serde_json::Value::as_u64)
                .filter(|frames| *frames > 0)
        });
    let process_average_us =
        number("process_average_us").filter(|value| value.is_finite() && *value > 0.0);
    Some(OutputLatency {
        added_ms,
        dsp_frames,
        dsp_ms,
        buffer_frames,
        buffer_ms,
        sample_rate,
        cycle_frames,
        process_average_us,
    })
}

fn output_latency_tooltip(latency: &OutputLatency) -> String {
    let rough = format_rough_latency_ms(latency.added_ms, false);
    let mut details = Vec::new();
    if latency.dsp_frames == 0 {
        details.push("zero-latency EQ/limiter".to_owned());
    } else {
        details.push(format!(
            "{:.1} ms ({} frames) convolution delay",
            latency.dsp_ms, latency.dsp_frames
        ));
    }
    if latency.buffer_frames > 0 {
        details.push(format!(
            "+{:.1} ms ({} frames) filter buffer",
            latency.buffer_ms, latency.buffer_frames
        ));
    }
    if let Some(cycle_frames) = latency.cycle_frames {
        let cycle_ms = cycle_frames as f64 * 1000.0 / latency.sample_rate;
        details.push(format!(
            "PipeWire cycle {:.1} ms ({} frames at {:.1} kHz)",
            cycle_ms,
            cycle_frames,
            latency.sample_rate / 1000.0
        ));
    }
    if let Some(us) = latency.process_average_us {
        details.push(format!("DSP CPU {:.2} ms avg", us / 1000.0));
    }
    format!(
        "Output DSP adds roughly {rough} ({}).\n\n",
        details.join("; ")
    )
}

/// What plays on the system output, for the status tooltip.
fn system_route(model: &Model) -> String {
    let devices = model.devices.borrow();
    let comparisons = model.comparisons.borrow();
    devices
        .iter()
        .find(|device| device.connected && device.is_default)
        .map(|device| {
            let profile = (!model.engine_off.get())
                .then(|| device.playing_profile_id(&comparisons))
                .flatten()
                .and_then(|id| {
                    model
                        .profiles
                        .borrow()
                        .iter()
                        .find(|profile| profile.id == id)
                        .map(|profile| profile.name.clone())
                });
            match profile {
                Some(profile) => format!("{profile} on {}", device.description),
                None => format!("Direct on {}", device.description),
            }
        })
        .unwrap_or_else(|| "No output".to_owned())
}

fn engine_tooltip_for(status: &serde_json::Value, model: &Model) -> String {
    let default_key = default_device_key(model);
    let latency = (!model.engine_off.get())
        .then(|| output_dsp_latency(status, default_key.as_deref()))
        .flatten();
    format!(
        "{}\n{}",
        system_route(model),
        engine_tooltip_with_latency(status, latency.as_ref())
    )
}

#[cfg(test)]
fn engine_tooltip(status: &serde_json::Value) -> String {
    let engine_off = status
        .get("global_bypass")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let latency = (!engine_off)
        .then(|| output_dsp_latency(status, None))
        .flatten();
    engine_tooltip_with_latency(status, latency.as_ref())
}

fn engine_tooltip_with_latency(
    status: &serde_json::Value,
    latency: Option<&OutputLatency>,
) -> String {
    let khz = |rate: u32| format!("{} kHz", rate as f64 / 1000.0);
    let latency_note = latency.map(output_latency_tooltip).unwrap_or_default();
    let rate = match source_rate(status) {
        Some(SourceRate::Native) => {
            "Playing audio reaches MassiveEQ at its own sample rate, with no resampling.\n\n"
                .to_owned()
        }
        Some(SourceRate::Resampled {
            source,
            graph,
            fixed: true,
            ..
        }) => format!(
            "PipeWire is converting {} audio to {} because that is the only rate it may run \
             at. To play each source at its own rate, create \
             ~/.config/pipewire/pipewire.conf.d/rates.conf containing\n\n\
             context.properties = {{ default.clock.allowed-rates = [ 44100 48000 88200 96000 \
             176400 192000 ] }}\n\nthen restart PipeWire. MassiveEQ follows the new rate \
             automatically.\n\n",
            khz(source),
            khz(graph)
        ),
        Some(SourceRate::Resampled {
            source,
            graph,
            allowed: true,
            ..
        }) => format!(
            "PipeWire is converting {} audio to {}. It runs at one rate at a time, so \
             another playing stream or the output's supported rates are holding it at {}.\n\n",
            khz(source),
            khz(graph),
            khz(graph)
        ),
        Some(SourceRate::Resampled { source, graph, .. }) => format!(
            "PipeWire is converting {} audio to {}: {} is not in PipeWire's \
             default.clock.allowed-rates.\n\n",
            khz(source),
            khz(graph),
            khz(source)
        ),
        None => String::new(),
    };
    format!(
        "{latency_note}{rate}Double-click the graph to add a band, drag points to edit, or use arrows on the selected point"
    )
}

/// Whether the desktop has a custom GTK theme for libadwaita apps. Themes
/// reach MassiveEQ only through `~/.config/gtk-4.0/gtk.css` or `GTK_THEME`.
fn custom_gtk_theme() -> bool {
    std::env::var_os("GTK_THEME").is_some_and(|theme| !theme.is_empty())
        || gtk::glib::user_config_dir()
            .join("gtk-4.0/gtk.css")
            .is_file()
}

/// With a custom theme, leave the window buttons to it: macOS-style themes
/// draw them as backgrounds, which the plain button style would erase.
/// Only the rules that reach window buttons change, and they stay as low in
/// specificity as possible so classed buttons keep their own styles.
fn leave_window_buttons_to_theme(css: &str) -> String {
    css.lines()
        .filter_map(|line| {
            let indent = &line[..line.len() - line.trim_start().len()];
            match line.trim() {
                "windowcontrols button," | ".paper windowcontrols button," => None,
                "button {" | "button:hover {" | "button:active {" => {
                    Some(format!("{indent}:not(windowcontrols) > {}", line.trim()))
                }
                ".paper button," | ".paper button:hover {" => Some(format!(
                    "{indent}.paper :not(windowcontrols) > {}",
                    line.trim().trim_start_matches(".paper ")
                )),
                _ => Some(line.to_owned()),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn install_css() {
    let provider = gtk::CssProvider::new();
    let css = String::from(
        r#"
        /* MassiveEQ display. Black ground, hairline rules, Inter throughout,
           four signal colours (see theme.rs) and the accent for state. */
        @define-color ink #f2f2ee;
        @define-color dim #8a8a90;
        @define-color faint #55555b;
        @define-color rule #232327;
        @define-color edge #34343a;
        @define-color ground #000000;
        @define-color surface #0b0b0d;
        @define-color signal_blue #6f82ff;
        @define-color signal_green #35e08f;
        @define-color signal_red #ff4f5e;

        * {
            font-family: "Inter", "Adwaita Sans", sans-serif;
        }

        /* Tabular figures where numbers change in place. */
        .knob-value,
        .tone-value,
        .readouts {
            font-feature-settings: "tnum";
        }

        /* Plain buttons are outlined; classed buttons style themselves. */
        button {
            background: none;
            border: 1px solid @edge;
            box-shadow: none;
        }

        button:hover {
            background-color: alpha(@ink, 0.06);
        }

        /* Every control eases between states rather than snapping. */
        button,
        dropdown > button,
        menubutton > button,
        switch,
        switch > slider,
        checkbutton check {
            transition: background-color 140ms ease-out, border-color 140ms ease-out,
                color 140ms ease-out, box-shadow 180ms ease-out;
        }

        button:active {
            background-color: alpha(@ink, 0.12);
        }

        button.flat,
        windowcontrols button,
        menubutton.flat > button {
            border-color: transparent;
        }

        window,
        .instrument-root {
            background-color: @ground;
            color: @ink;
            font-size: 13px;
        }

        /* Small tracked capitals: the captions of the display. Labels that
           can ellipsize get no tracking: GTK measures them without it and
           cuts their last characters. */
        .panel-title,
        .section-label,
        .knob-caption,
        .comparison-mark {
            font-size: 10px;
            font-weight: 500;
            letter-spacing: 1px;
        }

        .header-status,
        .readouts,
        .console-status,
        .level-code,
        .device-state {
            font-size: 11px;
            font-weight: 500;
        }

        /* Header */
        .instrument-header {
            background-color: @ground;
            border-bottom: 1px solid @rule;
            box-shadow: none;
            min-height: 60px;
            padding-top: 6px;
            padding-bottom: 6px;
        }

        .profile-row {
            background-color: @ground;
            border-bottom: 1px solid @rule;
            padding: 8px 22px;
        }

        .workspace-switcher {
            border: 1px solid @edge;
            border-radius: 4px;
            padding: 0;
        }

        .workspace-switcher button {
            background: none;
            border: none;
            border-radius: 3px;
            box-shadow: none;
            color: @dim;
            font-size: 11px;
            font-weight: 500;
            letter-spacing: 0.4px;
            min-height: 28px;
            min-width: 0;
            padding: 0 12px;
        }

        .workspace-switcher button:checked {
            background-color: @ink;
            color: @ground;
        }

        .brand {
            margin: 0 16px 0 14px;
        }

        .accent-swatch {
            border-radius: 999px;
            min-width: 0;
            min-height: 0;
            padding: 5px;
            background: none;
            box-shadow: none;
        }

        .accent-swatch:checked {
            box-shadow: inset 0 0 0 1.5px @ink;
        }

        .header-status {
            color: @dim;
        }

        .preset button,
        .preset menubutton > button {
            background: none;
            border: 1px solid @edge;
            box-shadow: none;
            min-height: 30px;
        }

        .preset-menu > button {
            border-radius: 4px;
            font-family: "Inter Display", "Inter", sans-serif;
            font-size: 15px;
            font-weight: 500;
            min-width: 120px;
            padding: 0 12px;
        }

        .preset.live .preset-menu > button {
            color: @ink;
        }

        button.bar-icon {
            background: transparent;
            border: none;
            box-shadow: none;
            color: @dim;
            min-height: 30px;
            min-width: 30px;
            padding: 0;
        }

        button.bar-icon:hover {
            color: @ink;
        }

        .bar-menu > button,
        dropdown.output-dropdown > button,
        button.assign-button {
            background: none;
            border: 1px solid @edge;
            border-radius: 4px;
            box-shadow: none;
            color: @ink;
            font-size: 12px;
            font-weight: 500;
            min-height: 30px;
            padding: 0 11px;
        }

        /* The picker (dot and output) and its action read as one joined
           control; each half lights on its own hover. */
        dropdown.output-dropdown .route-dot {
            color: @faint;
            font-size: 10px;
        }

        dropdown.output-dropdown.routed .route-dot {
            color: @signal_green;
        }

        dropdown.output-dropdown > button:checked {
            background-color: alpha(@ink, 0.08);
        }

        .output-group dropdown.output-dropdown > button {
            border-radius: 4px 0 0 4px;
        }

        .output-group > button.assign-button {
            border-left: none;
            border-radius: 0 4px 4px 0;
        }

        .output-group > button.assign-button:only-child {
            border-left: 1px solid @edge;
            border-radius: 4px;
        }

        button.save-button {
            background-color: @accent_bg_color;
            border: 1px solid @accent_bg_color;
            border-radius: 4px;
            box-shadow: none;
            color: @accent_fg_color;
            font-size: 12px;
            font-weight: 600;
            min-height: 30px;
            padding: 0 10px;
        }

        button.assign-button.primary {
            background-color: @accent_bg_color;
            border-color: @accent_bg_color;
            color: @accent_fg_color;
        }

        button.power {
            background: none;
            border: 1px solid @edge;
            border-radius: 999px;
            box-shadow: none;
            color: @dim;
            min-height: 30px;
            min-width: 30px;
            padding: 0;
            margin-left: 4px;
        }

        button.power:checked {
            border-color: @accent_bg_color;
            color: @accent_color;
            box-shadow: inset 0 0 0 1px @accent_bg_color, 0 0 12px alpha(@accent_bg_color, 0.35);
        }

        .update-button {
            background-color: transparent;
            border: 1px solid @accent_bg_color;
            border-radius: 4px;
            color: @accent_color;
            font-size: 10px;
            font-weight: 600;
            letter-spacing: 1px;
            padding: 5px 10px;
        }

        /* Preset popover */
        entry.preset-name {
            background: transparent;
            border: none;
            border-bottom: 1px solid @edge;
            border-radius: 0;
            box-shadow: none;
            font-family: "Inter Display", "Inter", sans-serif;
            font-size: 22px;
            font-weight: 500;
            letter-spacing: -0.3px;
            padding: 2px 0 6px 0;
        }

        entry.preset-name:focus-within {
            border-bottom-color: @accent_bg_color;
            box-shadow: none;
        }

        .tile-subtitle {
            color: @dim;
            font-size: 12px;
        }

        list.profile-bank,
        list.profile-bank > row {
            background: transparent;
        }

        list.profile-bank > row {
            border-radius: 0;
            border-bottom: 1px solid @rule;
            margin-bottom: 0;
            font-size: 13px;
        }

        .graph-stage .response-graph.bypassed {
            opacity: 0.35;
        }

        /* The bank sits on the popover's surface, so its hover is a lift
           above that rather than the surface colour itself. */
        list.profile-bank > row:hover {
            background-color: alpha(@ink, 0.05);
        }

        list.profile-bank > row:selected {
            background-color: alpha(@ink, 0.07);
            box-shadow: inset 2px 0 0 @ink;
        }

        list.profile-bank > row.playing .subtitle {
            color: @signal_green;
            opacity: 1;
        }

        .bank-actions button {
            background: none;
            border: 1px solid @edge;
            border-radius: 4px;
            box-shadow: none;
            min-height: 30px;
        }

        button.popover-action {
            background: transparent;
            border: none;
            box-shadow: none;
            color: @dim;
            font-size: 11px;
            font-weight: 500;
            letter-spacing: 0.6px;
        }

        button.popover-action:hover {
            color: @ink;
        }

        /* The graph stage */
        .graph-stage {
            padding: 6px 10px 0 4px;
        }

        .readouts {
            background-color: alpha(@ground, 0.85);
            border-radius: 0;
            color: @dim;
            padding: 3px 8px;
        }

        .device-state,
        .console-status {
            color: @faint;
        }

        /* The selected band's floating panel */
        .band-panel {
            background-color: alpha(@surface, 0.97);
            border: 1px solid @edge;
            border-radius: 6px;
            box-shadow: 0 12px 30px rgba(0, 0, 0, 0.7);
            padding: 10px 12px 8px 12px;
        }

        .band-panel.disabled-band knob {
            opacity: 0.45;
        }

        .kind-picker button,
        .ear-picker button {
            background: none;
            border: 1px solid @edge;
            border-radius: 0;
            box-shadow: none;
            color: @dim;
            min-height: 28px;
            padding: 0 6px;
        }

        .kind-picker button:first-child,
        .ear-picker button:first-child {
            border-radius: 4px 0 0 4px;
        }

        .kind-picker button:last-child,
        .ear-picker button:last-child {
            border-radius: 0 4px 4px 0;
        }

        .kind-picker button:checked,
        .ear-picker button:checked {
            background-color: @ink;
            border-color: @ink;
            color: @ground;
        }

        .ear-picker button {
            font-size: 10px;
            font-weight: 600;
            letter-spacing: 0.6px;
        }

        button.band-power,
        button.band-pin,
        button.band-remove {
            background: none;
            border: 1px solid @edge;
            border-radius: 4px;
            box-shadow: none;
            color: @dim;
            min-height: 28px;
            min-width: 28px;
            padding: 0;
        }

        button.preamp-mode {
            background: none;
            border: 1px solid @edge;
            border-radius: 4px;
            box-shadow: none;
            color: @dim;
            font-size: 10px;
            font-weight: 600;
            letter-spacing: 0.6px;
            min-height: 28px;
            min-width: 76px;
            padding: 0 6px;
        }

        button.preamp-mode:checked,
        button.band-pin:checked,
        button.band-power:checked {
            border-color: @accent_bg_color;
            color: @accent_color;
        }

        button.band-remove:hover {
            border-color: @signal_red;
            color: @signal_red;
        }

        knob {
            min-width: 42px;
            min-height: 42px;
        }

        .band-strip {
            padding: 8px 10px;
        }

        .labeled-knob.inline knob {
            min-width: 34px;
            min-height: 34px;
        }

        .labeled-knob.inline .knob-value {
            font-size: 14px;
            font-weight: 500;
            font-feature-settings: "tnum";
            letter-spacing: 0;
        }

        .labeled-knob.inline entry.knob-value {
            min-width: 0;
            padding: 0 2px;
        }

        .labeled-knob.inline .knob-caption {
            font-size: 9px;
        }

        .knob-value {
            font-family: "Inter Display", "Inter", sans-serif;
            font-size: 15px;
            font-weight: 300;
            letter-spacing: -0.2px;
        }

        .knob-value.signal-blue {
            color: @signal_blue;
        }

        .knob-value.signal-green {
            color: @signal_green;
        }

        .knob-value.signal-red {
            color: @signal_red;
        }

        entry.knob-value {
            min-height: 0;
            padding: 0;
            border-radius: 3px;
            background-color: @surface;
        }

        .knob-caption {
            color: @dim;
            font-size: 10px;
            letter-spacing: 1px;
        }

        /* Footer: bypass and listening, bands, macros, editors */
        .footer {
            background-color: @ground;
            border-top: 1px solid @rule;
            padding: 16px 22px 18px;
        }

        /* The playback dock floats over the plot, framed like the band
           panel so the curves behind it don't show through. */
        .plot-dock {
            background-color: alpha(@surface, 0.97);
            border: 1px solid @edge;
            border-radius: 6px;
            box-shadow: 0 12px 30px rgba(0, 0, 0, 0.7);
            padding: 10px;
        }

        .plot-dock.docked {
            background: none;
            border: none;
            box-shadow: none;
            padding: 0;
        }

        .plot-controls button,
        .plot-controls menubutton > button,
        .plot-controls dropdown > button {
            background-color: alpha(@ground, 0.92);
        }

        button.footer-toggle,
        menubutton.footer-toggle > button,
        .listen-group button {
            background: none;
            border: 1px solid @edge;
            box-shadow: none;
            color: @ink;
            font-size: 11px;
            font-weight: 600;
            letter-spacing: 1px;
            min-height: 32px;
            padding: 0 12px;
        }

        button.footer-toggle,
        menubutton.footer-toggle > button {
            border-radius: 4px;
        }

        menubutton.footer-toggle > button:checked {
            background-color: alpha(@ink, 0.08);
        }

        menubutton.volume-on > button {
            border-color: @signal_green;
            color: @signal_green;
        }

        .listen-group button {
            border-radius: 0;
        }

        .listen-group button:first-child {
            border-radius: 4px 0 0 4px;
        }

        .listen-group menubutton > button {
            border-radius: 0 4px 4px 0;
            border-left: none;
            padding: 0 8px;
        }

        button.footer-toggle:checked {
            background-color: alpha(@accent_bg_color, 0.14);
            border-color: @accent_bg_color;
            color: @accent_color;
        }

        .listen-group button.footer-toggle:checked {
            background-color: alpha(@signal_red, 0.14);
            border-color: @signal_red;
            color: @signal_red;
        }

        .band-chips,
        .band-chips > flowboxchild {
            background: transparent;
            padding: 0;
        }

        button.band-chip,
        label.band-chip {
            background: none;
            border: 1px solid @rule;
            border-radius: 4px;
            box-shadow: none;
            color: @dim;
            font-size: 11px;
            font-feature-settings: "tnum";
            font-weight: 400;
            min-height: 30px;
            padding: 0 8px;
        }

        button.band-chip:hover {
            border-color: @edge;
            color: @ink;
        }

        button.band-chip:checked {
            background: none;
            border-color: @ink;
            color: @ink;
        }

        /* Band numbers take their node's ear colour. */
        label.band-number {
            color: @ink;
            font-weight: 600;
        }

        label.band-number.left,
        button.band-chip:checked label.band-number.left {
            color: @signal_blue;
        }

        label.band-number.right,
        button.band-chip:checked label.band-number.right {
            color: @signal_red;
        }

        button.band-chip.disabled-band {
            opacity: 0.4;
        }

        button.band-chip.add {
            background: transparent;
            border: 1px dashed @edge;
            padding: 0 6px;
        }

        .footer-menu > button,
        button.footer-flat {
            background: transparent;
            border: none;
            border-radius: 4px;
            box-shadow: none;
            color: @dim;
            font-size: 11px;
            font-weight: 600;
            letter-spacing: 1px;
            min-height: 30px;
            padding: 0 10px;
        }

        .footer-menu > button:hover,
        button.footer-flat:hover {
            color: @ink;
        }

        button.footer-flat:checked,
        .footer-menu.on > button {
            color: @accent_color;
        }

        /* The graph's layers: target and measurement, and the impulse
           response. Quiet until something is loaded. */
        .graph-layers menubutton.layer-button > button {
            background-color: alpha(@ground, 0.85);
            border: 1px solid @edge;
            border-radius: 4px;
            box-shadow: none;
            color: @dim;
            font-size: 11px;
            font-weight: 600;
            letter-spacing: 1px;
            min-height: 30px;
            padding: 0 10px 0 12px;
        }

        /* The gear over the dB axis, in the width its numbers leave. */
        .graph-layers.view-settings menubutton.layer-button > button {
            min-width: 30px;
            padding: 0;
        }

        .graph-layers menubutton.layer-button > button:hover {
            background-color: alpha(@ink, 0.06);
            color: @ink;
        }

        .graph-layers menubutton.layer-button.on > button {
            border-color: alpha(@ink, 0.45);
            color: @ink;
        }

        .graph-layers menubutton.layer-button > button:checked {
            background-color: alpha(@ink, 0.1);
            border-color: @ink;
            color: @ink;
        }

        /* Graph or text: a round symbol button, inverted while text shows. */
        button.view-toggle {
            background: none;
            border: 1px solid @edge;
            border-radius: 999px;
            box-shadow: none;
            color: @dim;
            margin-left: 8px;
            min-height: 36px;
            min-width: 36px;
            padding: 0;
        }

        button.view-toggle:hover {
            border-color: alpha(@ink, 0.6);
            color: @ink;
        }

        button.view-toggle:checked {
            background-color: @ink;
            border-color: @ink;
            color: @ground;
        }

        /* Pressed: classed controls set their own fills, so each says how
           it presses. */
        .graph-layers menubutton.layer-button > button:active,
        button.view-toggle:active,
        button.menu-command:active {
            background-color: alpha(@ink, 0.14);
        }

        button.view-toggle:checked:active,
        popover button.menu-primary:active {
            background-color: shade(@ink, 0.85);
            color: @ground;
        }

        button.menu-action:active {
            color: alpha(@ink, 0.7);
        }

        .text-page {
            padding: 12px 16px;
        }

        .code-editor {
            background-color: @surface;
            border: 1px solid @rule;
            border-radius: 6px;
        }

        textview {
            background-color: @surface;
            color: @ink;
            font-family: "JetBrains Mono", "Adwaita Mono", monospace;
            font-feature-settings: normal;
            padding: 14px;
        }

        textview.invalid-draft {
            color: @signal_red;
        }

        /* Shared */
        .panel-title {
            color: @ink;
            font-weight: 600;
        }

        .section-label {
            color: @dim;
            font-size: 10px;
            letter-spacing: 1px;
        }

        .level-code {
            color: @dim;
            font-weight: 400;
            letter-spacing: 0.2px;
        }

        .comparison-candidate,
        .comparison-listen {
            background: none;
            border: 1px solid @edge;
            border-radius: 4px;
            box-shadow: none;
            font-size: 13px;
            font-weight: 400;
            min-height: 38px;
            padding: 0 12px;
        }

        .comparison-candidate:checked {
            background-color: alpha(@accent_bg_color, 0.10);
            border-color: @accent_bg_color;
        }

        .comparison-listen.active {
            background-color: @accent_bg_color;
            border-color: @accent_bg_color;
            color: @accent_fg_color;
        }

        .comparison-listen.active .comparison-mark {
            color: @accent_fg_color;
        }

        .comparison-mark {
            color: @accent_color;
            font-family: "JetBrains Mono", "Adwaita Mono", monospace;
            font-size: 10px;
            font-weight: 400;
            letter-spacing: 1px;
        }

        entry,
        spinbutton,
        dropdown > button {
            background-color: transparent;
            border: 1px solid @edge;
            border-radius: 4px;
            box-shadow: none;
            color: @ink;
        }

        entry:focus,
        spinbutton:focus-within,
        dropdown > button:focus-visible {
            border-color: @accent_bg_color;
            box-shadow: none;
        }

        button {
            border-radius: 4px;
        }

        popover button {
            font-size: 12px;
            font-weight: 500;
        }

        button.suggested-action,
        popover button.suggested-action {
            background-color: @accent_bg_color;
            border-color: @accent_bg_color;
            color: @accent_fg_color;
            font-weight: 600;
        }

        button.suggested-action:disabled {
            background: none;
            border-color: @edge;
            color: @dim;
        }

        checkbutton check {
            border: 1px solid @faint;
            border-radius: 3px;
            background: none;
        }

        checkbutton check:checked {
            background-color: @accent_bg_color;
            border-color: @accent_bg_color;
            color: @accent_fg_color;
        }

        switch {
            background-color: @rule;
        }

        switch:checked {
            background-color: @accent_bg_color;
        }

        separator {
            background-color: @rule;
        }

        .convolution-card {
            background-color: transparent;
            padding: 6px;
        }

        .convolution-name {
            font-family: "Inter Display", "Inter", sans-serif;
            font-size: 15px;
            font-weight: 500;
        }

        .tone-play {
            background: none;
            border: 1px solid @edge;
            border-radius: 999px;
            min-height: 56px;
            min-width: 56px;
            padding: 0;
        }

        .tone-play:checked {
            border-color: @signal_red;
            color: @signal_red;
        }

        .tone-readout {
            background: none;
            border: 1px solid @rule;
            border-radius: 4px;
            min-width: 130px;
            padding: 8px 14px;
        }

        .tone-value {
            font-family: "Inter Display", "Inter", sans-serif;
            font-size: 26px;
            font-weight: 200;
            letter-spacing: -0.5px;
        }

        .segmented button {
            background: none;
            border: 1px solid @edge;
            box-shadow: none;
            color: @dim;
            font-size: 10px;
            font-weight: 600;
            letter-spacing: 1px;
            padding: 6px 10px;
        }

        .segmented button:checked {
            background-color: @ink;
            border-color: @ink;
            color: @ground;
        }

        .tone-fix {
            background: none;
            border: 1px solid @edge;
            border-radius: 4px;
            font-weight: 600;
            min-width: 70px;
            padding: 8px 12px;
        }

        .graph-listen button,
        .graph-listen dropdown > button {
            font-size: 11px;
        }

        /* Sweep and Tone cursor are toggles; lit like the signal pickers. */
        .graph-listen button:checked {
            background-color: @ink;
            border-color: @ink;
            color: @ground;
        }

        /* Menus built with menu.rs, set like the website: a light display
           title, hairline-separated sections under mono capitals, body text
           in Inter, and mono capital actions. */
        .menu-panel {
            min-width: 320px;
            padding: 4px 6px 2px 6px;
        }

        .menu-head {
            padding: 0 0 12px 0;
        }

        .menu-title {
            font-family: "Inter Display", "Inter", sans-serif;
            font-size: 20px;
            font-weight: 300;
        }

        .menu-section {
            border-top: 1px solid @rule;
            padding: 12px 0 12px 0;
        }

        .menu-caption {
            color: @dim;
            font-family: "JetBrains Mono", "Adwaita Mono", monospace;
            font-size: 10px;
            font-weight: 400;
            letter-spacing: 1px;
            margin-bottom: 4px;
        }

        .menu-status,
        .menu-option {
            color: @ink;
            font-size: 13px;
        }

        .menu-help {
            color: @dim;
            font-size: 12px;
            line-height: 1.45;
        }

        .menu-status.menu-note {
            color: @dim;
            font-family: "JetBrains Mono", "Adwaita Mono", monospace;
            font-size: 11px;
            margin-top: 4px;
        }

        /* Buttons in a menu: white on black for the main action, a hairline
           for the rest, both inverting on hover as the site's do. */
        popover button.menu-primary,
        popover button.menu-secondary {
            border-radius: 0;
            font-family: "JetBrains Mono", "Adwaita Mono", monospace;
            font-size: 11px;
            font-weight: 400;
            letter-spacing: 1px;
            min-height: 34px;
            padding: 0 14px;
        }

        popover button.menu-primary {
            background-color: @ink;
            border: 1px solid @ink;
            color: @ground;
        }

        popover button.menu-primary:hover {
            background-color: @ground;
            color: @ink;
        }

        popover button.menu-secondary {
            background: none;
            border: 1px solid @edge;
            color: @ink;
        }

        popover button.menu-secondary:hover {
            background-color: @ink;
            border-color: @ink;
            color: @ground;
        }

        popover button.menu-secondary:checked {
            background-color: @ink;
            border-color: @ink;
            color: @ground;
        }

        popover button.menu-primary:disabled,
        popover button.menu-secondary:disabled {
            background: none;
            border-color: @rule;
            color: @faint;
        }

        .menu-panel dropdown > button {
            min-height: 32px;
        }

        .menu-actions {
            margin-left: -6px;
        }

        button.menu-action,
        popover button.menu-action {
            background: none;
            border: none;
            box-shadow: none;
            color: @dim;
            font-family: "JetBrains Mono", "Adwaita Mono", monospace;
            font-size: 11px;
            font-weight: 400;
            letter-spacing: 1px;
            min-height: 26px;
            padding: 0 6px;
        }

        button.menu-action:hover {
            color: @ink;
        }

        button.menu-action:disabled {
            color: @faint;
        }

        button.menu-command,
        popover button.menu-command {
            border: 1px solid @edge;
            border-radius: 4px;
            margin-top: 4px;
            padding: 9px 12px;
        }

        button.menu-command:hover {
            border-color: @ink;
        }

        button.menu-command:disabled {
            opacity: 0.5;
        }

        .menu-command-title {
            font-size: 13px;
            font-weight: 500;
        }

        .menu-command .menu-status {
            color: @dim;
            font-size: 12px;
        }

        .menu-arrow {
            color: @dim;
            font-size: 15px;
        }

        /* Dialogs: a display-face title, a lede, and a footer rule. */
        .dialog-title {
            font-family: "Inter Display", "Inter", sans-serif;
            font-size: 22px;
            font-weight: 500;
        }

        .dialog-lede {
            color: @dim;
            font-size: 13px;
        }

        .dialog-footer {
            border-top: 1px solid @rule;
            padding: 14px 24px 16px 24px;
        }

        .dialog-footer button {
            min-width: 120px;
            min-height: 34px;
        }

        .take-row {
            border-bottom: 1px solid @rule;
            padding: 6px 0;
        }

        popover > arrow {
            background-color: @surface;
            border: 1px solid @edge;
        }

        .segmented button:checked:disabled {
            background-color: alpha(@ink, 0.18);
            border-color: @edge;
            color: @dim;
        }

        popover > contents {
            background-color: @surface;
            border: 1px solid @edge;
            border-radius: 6px;
            box-shadow: 0 16px 38px rgba(0, 0, 0, 0.7);
            padding: 10px;
        }

        scale trough {
            background-color: @rule;
            border-radius: 1px;
            min-height: 2px;
        }

        scale highlight {
            background-color: @accent_bg_color;
            border-radius: 1px;
        }

        scale slider {
            background-color: @ground;
            border: 1.5px solid @ink;
            border-radius: 999px;
            box-shadow: none;
            min-height: 14px;
            min-width: 14px;
        }

        scrollbar slider {
            background-color: @edge;
            border-radius: 999px;
            min-height: 4px;
            min-width: 4px;
        }

        scrollbar slider:hover {
            background-color: @dim;
        }

        /* Hover and press. Every control answers the pointer: outlined
           controls brighten their edge over a faint fill, text controls
           brighten their text, and lit controls keep their colour. */
        .workspace-switcher button:hover:not(:checked),
        .kind-picker button:hover:not(:checked),
        .ear-picker button:hover:not(:checked),
        .segmented button:hover:not(:checked),
        .graph-listen button:hover:not(:checked) {
            background-color: alpha(@ink, 0.07);
            color: @ink;
        }

        .preset-menu > button:hover,
        .bar-menu > button:hover,
        dropdown > button:hover,
        button.assign-button:hover:not(.primary),
        .bank-actions button:hover,
        button.footer-toggle:hover:not(:checked),
        menubutton.footer-toggle > button:hover,
        .listen-group menubutton > button:hover,
        button.band-power:hover,
        button.power:hover:not(:checked),
        .tone-play:hover:not(:checked),
        .tone-fix:hover,
        .comparison-candidate:hover:not(:checked),
        .comparison-listen:hover:not(.active) {
            background-color: alpha(@ink, 0.08);
            border-color: alpha(@ink, 0.65);
            color: @ink;
        }

        entry:hover,
        spinbutton:hover {
            border-color: alpha(@ink, 0.35);
        }

        .accent-swatch:hover:not(:checked) {
            box-shadow: inset 0 0 0 1px alpha(@ink, 0.5);
        }

        button.menu-action:hover {
            background-color: alpha(@ink, 0.07);
        }

        button.popover-action:hover,
        button.bar-icon:hover {
            background-color: alpha(@ink, 0.07);
        }

        /* Lit controls deepen their own colour under the pointer. */
        button.footer-toggle:checked:hover,
        .comparison-candidate:checked:hover {
            background-color: alpha(@accent_bg_color, 0.22);
        }

        .listen-group button.footer-toggle:checked:hover {
            background-color: alpha(@signal_red, 0.22);
        }

        button.save-button:hover,
        button.assign-button.primary:hover,
        button.suggested-action:hover:not(:disabled),
        .comparison-listen.active:hover,
        checkbutton:hover check:checked,
        switch:hover:checked {
            background-color: shade(@accent_bg_color, 1.12);
            border-color: shade(@accent_bg_color, 1.12);
        }

        .update-button:hover {
            background-color: alpha(@accent_bg_color, 0.14);
        }

        .workspace-switcher button:checked:hover,
        .kind-picker button:checked:hover,
        .ear-picker button:checked:hover,
        .segmented button:checked:hover:not(:disabled),
        .graph-listen button:checked:hover,
        button.view-toggle:checked:hover {
            background-color: shade(@ink, 0.92);
        }

        checkbutton:hover check:not(:checked) {
            border-color: @dim;
        }

        switch:hover:not(:checked) {
            background-color: @edge;
        }

        scale:hover slider {
            box-shadow: 0 0 0 4px alpha(@ink, 0.12);
        }

        /* Pressed: one step past hover. */
        .preset-menu > button:active,
        .bar-menu > button:active,
        dropdown > button:active,
        button.assign-button:active:not(.primary),
        .bank-actions button:active,
        button.footer-toggle:active:not(:checked),
        .listen-group menubutton > button:active,
        button.band-power:active,
        button.power:active:not(:checked),
        .tone-play:active:not(:checked),
        .tone-fix:active,
        .comparison-candidate:active:not(:checked),
        .comparison-listen:active:not(.active),
        .workspace-switcher button:active:not(:checked),
        .kind-picker button:active:not(:checked),
        .ear-picker button:active:not(:checked),
        .segmented button:active:not(:checked),
        button.band-chip:active,
        button.menu-action:active,
        button.popover-action:active {
            background-color: alpha(@ink, 0.13);
        }

        button.save-button:active,
        button.assign-button.primary:active,
        button.suggested-action:active {
            background-color: shade(@accent_bg_color, 0.88);
        }

        /* Rows in drop-down lists and menus light under the pointer. */
        popover listview > row,
        popover.menu modelbutton {
            border-radius: 4px;
            transition: background-color 120ms ease-out;
        }

        popover listview > row:hover,
        popover.menu modelbutton:hover {
            background-color: alpha(@ink, 0.08);
        }

        popover listview > row:selected,
        popover listview > row:active {
            background-color: alpha(@ink, 0.12);
        }

        list.profile-bank > row:active {
            background-color: alpha(@ink, 0.1);
        }

        /* TONE GEN and its menu read as one control. While the tone plays,
           the arrow takes the same red, behind a quieter divider. */
        .listen-group menubutton > button:checked {
            background-color: alpha(@ink, 0.1);
            border-color: alpha(@ink, 0.45);
            color: @ink;
        }

        .listen-group button.footer-toggle:checked {
            border-right-color: alpha(@signal_red, 0.4);
        }

        .listen-group button.footer-toggle:checked + menubutton > button {
            background-color: alpha(@signal_red, 0.14);
            border-color: @signal_red;
            color: @signal_red;
        }

        .listen-group button.footer-toggle:checked + menubutton > button:hover,
        .listen-group button.footer-toggle:checked + menubutton > button:checked {
            background-color: alpha(@signal_red, 0.22);
        }

        /* Alert dialogs (update, restart, delete account): the display's
           black panel and hairline, with menu-style buttons, instead of
           Adwaita's grey sheet. */
        dialog.alert sheet,
        floating-sheet > sheet {
            background-color: @surface;
            border: 1px solid @edge;
            border-radius: 8px;
            box-shadow: 0 20px 48px rgba(0, 0, 0, 0.75);
            color: @ink;
        }

        floating-sheet > dimming {
            background-color: rgba(0, 0, 0, 0.55);
        }

        dialog.alert .message-area {
            padding: 28px 28px 22px 28px;
        }

        dialog.alert .message-area .title-2,
        dialog.alert .message-area .title-4 {
            font-family: "Inter Display", "Inter", sans-serif;
            font-size: 20px;
            font-weight: 400;
        }

        dialog.alert .message-area .body {
            color: @dim;
            font-size: 13px;
        }

        dialog.alert .response-area {
            border-top: 1px solid @rule;
            padding: 16px 20px 18px 20px;
        }

        dialog.alert .response-area > button {
            background: none;
            border: 1px solid @edge;
            border-radius: 0;
            box-shadow: none;
            color: @ink;
            font-family: "JetBrains Mono", "Adwaita Mono", monospace;
            font-size: 11px;
            font-weight: 400;
            letter-spacing: 1px;
            min-height: 34px;
            padding: 0 14px;
        }

        dialog.alert .response-area > button:hover {
            background-color: @ink;
            border-color: @ink;
            color: @ground;
        }

        dialog.alert .response-area > button.suggested,
        dialog.alert .response-area > button.suggested-action {
            background-color: @ink;
            border-color: @ink;
            color: @ground;
        }

        dialog.alert .response-area > button.suggested:hover,
        dialog.alert .response-area > button.suggested-action:hover {
            background-color: @ground;
            color: @ink;
        }

        dialog.alert .response-area > button.destructive,
        dialog.alert .response-area > button.destructive-action {
            border-color: alpha(@signal_red, 0.6);
            color: @signal_red;
        }

        dialog.alert .response-area > button.destructive:hover,
        dialog.alert .response-area > button.destructive-action:hover {
            background-color: @signal_red;
            border-color: @signal_red;
            color: @ground;
        }

        dialog.alert .response-area > button:active {
            background-color: shade(@ink, 0.8);
            color: @ground;
        }
        
        /* The Input view: the same instrument printed on paper. Ink on
           mid grey, deeper signal colours (see theme::PAPER), and accent
           text darkened so it holds its contrast. */
        @define-color paper_ground #bcbcb8;
        @define-color paper_raised #c6c6c2;
        @define-color paper_ink #0b0b0c;
        @define-color paper_dim #3e3e42;
        @define-color paper_rule #a9a9a5;
        @define-color paper_edge #9c9c98;

        .paper,
        .paper .instrument-header {
            background-color: @paper_ground;
            color: @paper_ink;
        }

        .paper .instrument-header {
            border-bottom-color: @paper_rule;
        }

        .paper button,
        .paper entry,
        .paper spinbutton,
        .paper dropdown > button,
        .paper .workspace-switcher,
        .paper button.power,
        .paper button.band-power,
        .paper button.band-remove,
        .paper .kind-picker button,
        .paper .ear-picker button {
            border-color: @paper_edge;
            color: @paper_ink;
        }

        .paper button:hover {
            background-color: alpha(@paper_ink, 0.05);
        }

        .paper button.flat,
        .paper windowcontrols button,
        .paper button.menu-action {
            border-color: transparent;
        }

        .paper .workspace-switcher button {
            color: @paper_dim;
        }

        .paper .workspace-switcher button:checked,
        .paper .kind-picker button:checked,
        .paper .ear-picker button:checked,
        .paper .segmented button:checked {
            background-color: @paper_ink;
            border-color: @paper_ink;
            color: @paper_ground;
        }

        .paper .header-status,
        .paper .knob-caption,
        .paper .menu-caption,
        .paper .level-code,
        .paper .tile-subtitle,
        .paper button.menu-action,
        .paper .menu-arrow,
        .paper .footer-menu > button,
        .paper button.band-chip {
            color: @paper_dim;
        }

        .paper button.menu-action:hover,
        .paper .footer-menu > button:hover,
        .paper .menu-status {
            color: @paper_ink;
        }

        .paper .menu-command .menu-status,
        .paper .menu-help,
        .paper .menu-status.menu-note {
            color: @paper_dim;
        }

        .paper .menu-option {
            color: @paper_ink;
        }

        .paper .graph-layers menubutton.layer-button > button {
            background-color: alpha(@paper_ground, 0.85);
            border-color: @paper_edge;
            color: @paper_dim;
        }

        .paper .graph-layers menubutton.layer-button.on > button,
        .paper .graph-layers menubutton.layer-button > button:hover {
            color: @paper_ink;
        }

        .paper button.view-toggle {
            border-color: @paper_edge;
            color: @paper_dim;
        }

        .paper button.view-toggle:checked {
            background-color: @paper_ink;
            border-color: @paper_ink;
            color: @paper_ground;
        }

        .paper .graph-listen button:checked {
            background-color: @paper_ink;
            border-color: @paper_ink;
            color: @paper_ground;
        }

        .paper popover button.menu-primary {
            background-color: @paper_ink;
            border-color: @paper_ink;
            color: @paper_ground;
        }

        .paper popover button.menu-primary:hover {
            background-color: @paper_ground;
            color: @paper_ink;
        }

        .paper popover button.menu-secondary {
            border-color: @paper_edge;
            color: @paper_ink;
        }

        .paper popover button.menu-secondary:hover {
            background-color: @paper_ink;
            border-color: @paper_ink;
            color: @paper_ground;
        }

        .paper popover button.menu-primary:disabled,
        .paper popover button.menu-secondary:disabled {
            background: none;
            border-color: @paper_rule;
            color: @paper_dim;
        }

        .paper button.menu-command:hover {
            border-color: @paper_ink;
        }

        .paper .menu-section {
            border-top-color: @paper_rule;
        }

        .paper button.band-chip {
            border-color: @paper_rule;
        }

        .paper button.band-chip:checked {
            border-color: @paper_ink;
            color: @paper_ink;
        }

        .paper label.band-number {
            color: @paper_ink;
        }

        .paper .band-panel,
        .paper .plot-dock {
            background-color: alpha(@paper_raised, 0.97);
            border-color: @paper_edge;
            box-shadow: 0 10px 26px rgba(0, 0, 0, 0.14);
        }

        .paper popover > arrow {
            background-color: @paper_raised;
            border-color: @paper_edge;
        }

        .paper .panel-title,
        .paper .menu-title {
            color: @paper_ink;
        }

        .paper .accent-swatch {
            box-shadow: inset 0 0 0 1px @paper_edge;
        }

        .paper .accent-swatch:checked {
            box-shadow: inset 0 0 0 1.5px @paper_ink;
        }

        .paper checkbutton check:checked {
            background-color: @accent_paper;
            border-color: @accent_paper;
            color: @paper_ground;
        }

        .paper .segmented button:checked:disabled {
            background-color: alpha(@paper_ink, 0.18);
            border-color: @paper_edge;
            color: @paper_dim;
        }

        .paper popover > contents {
            background-color: @paper_raised;
            border-color: @paper_edge;
            box-shadow: 0 12px 30px rgba(0, 0, 0, 0.16);
            color: @paper_ink;
        }

        .paper .knob-value {
            color: @paper_ink;
        }

        /* Draw the typed text itself in paper ink: some desktops colour a
           field's text node for their own dark scheme, which left values
           light grey on paper. */
        .paper entry > text,
        .paper spinbutton > text,
        .paper spinbutton > button,
        .paper checkbutton,
        .paper checkbutton > label {
            color: @paper_ink;
            caret-color: @paper_ink;
        }

        .paper spinbutton > button:disabled {
            color: alpha(@paper_ink, 0.35);
        }

        .paper entry > text > selection,
        .paper spinbutton > text > selection {
            background-color: alpha(@paper_ink, 0.18);
            color: @paper_ink;
        }

        .paper entry.knob-value {
            background-color: @paper_raised;
        }

        .paper .knob-value.signal-blue {
            color: #1f2fa8;
        }

        .paper .knob-value.signal-green {
            color: #04552f;
        }

        .paper .knob-value.signal-red {
            color: #8f1424;
        }

        .paper checkbutton check {
            border-color: @paper_dim;
        }

        .paper button.footer-toggle:checked {
            background-color: alpha(@accent_bg_color, 0.16);
            border-color: @accent_paper;
            color: @accent_paper;
        }

        .paper button.power:checked,
        .paper button.band-power:checked,
        .paper .footer-menu.on > button,
        .paper button.footer-flat:checked {
            border-color: @accent_paper;
            color: @accent_paper;
            box-shadow: none;
        }

        .paper entry:focus,
        .paper spinbutton:focus-within,
        .paper dropdown > button:focus-visible {
            border-color: @accent_paper;
        }

        .paper .output-group > button.assign-button:only-child {
            border-left-color: @paper_edge;
        }

        .paper scrollbar slider {
            background-color: @paper_edge;
        }

        .paper separator {
            background-color: @paper_rule;
        }

        /* Hover and press on paper, in ink rather than light. */
        .paper .workspace-switcher button:hover:not(:checked),
        .paper .kind-picker button:hover:not(:checked),
        .paper .ear-picker button:hover:not(:checked),
        .paper .segmented button:hover:not(:checked),
        .paper .graph-listen button:hover:not(:checked),
        .paper button.menu-action:hover,
        .paper button.popover-action:hover,
        .paper button.bar-icon:hover {
            background-color: alpha(@paper_ink, 0.07);
            color: @paper_ink;
        }

        .paper .preset-menu > button:hover,
        .paper .bar-menu > button:hover,
        .paper dropdown > button:hover,
        .paper button.assign-button:hover:not(.primary),
        .paper .bank-actions button:hover,
        .paper button.footer-toggle:hover:not(:checked),
        .paper menubutton.footer-toggle > button:hover,
        .paper button.band-power:hover,
        .paper button.power:hover:not(:checked),
        .paper button.band-chip:hover {
            background-color: alpha(@paper_ink, 0.07);
            border-color: alpha(@paper_ink, 0.55);
            color: @paper_ink;
        }

        .paper entry:hover,
        .paper spinbutton:hover {
            border-color: alpha(@paper_ink, 0.5);
        }

        .paper .workspace-switcher button:checked:hover,
        .paper .kind-picker button:checked:hover,
        .paper .ear-picker button:checked:hover,
        .paper .segmented button:checked:hover:not(:disabled),
        .paper .graph-listen button:checked:hover,
        .paper button.view-toggle:checked:hover {
            background-color: mix(@paper_ink, @paper_dim, 0.5);
        }

        .paper checkbutton:hover check:not(:checked) {
            border-color: @paper_ink;
        }

        .paper checkbutton:hover check:checked {
            background-color: shade(@accent_paper, 1.15);
            border-color: shade(@accent_paper, 1.15);
        }

        .paper switch:hover:not(:checked) {
            background-color: @paper_edge;
        }

        .paper scale:hover slider {
            box-shadow: 0 0 0 4px alpha(@paper_ink, 0.12);
        }

        .paper popover listview > row:hover,
        .paper popover.menu modelbutton:hover,
        .paper list.profile-bank > row:hover {
            background-color: alpha(@paper_ink, 0.07);
        }

        .paper .preset-menu > button:active,
        .paper .bar-menu > button:active,
        .paper dropdown > button:active,
        .paper button.footer-toggle:active:not(:checked),
        .paper button.band-power:active,
        .paper button.power:active:not(:checked),
        .paper .workspace-switcher button:active:not(:checked),
        .paper .kind-picker button:active:not(:checked),
        .paper .ear-picker button:active:not(:checked),
        .paper .segmented button:active:not(:checked),
        .paper button.band-chip:active,
        .paper button.menu-action:active {
            background-color: alpha(@paper_ink, 0.13);
        }

        .paper scrollbar slider:hover {
            background-color: @paper_dim;
        }
        "#,
    );
    if custom_gtk_theme() {
        provider.load_from_string(&leave_window_buttons_to_theme(&css));
    } else {
        provider.load_from_string(&css);
    }
    if let Some(display) = gtk::gdk::Display::default() {
        // Above the user's ~/.config/gtk-4.0/gtk.css: GTK themes installed
        // there restyle every button, and their light text and fills wash
        // out the Input view's paper.
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_USER + 1,
        );
    }
}

/// Keep the service's analysis of the open profile, and remember what its
/// impulse response alone contributes for later live previews.
/// Keep the service's exact analysis (with any tone hold) and show it.
fn store_service_analysis(model: &Model, mut analysis: ProfileAnalysis, label: &gtk::Label) {
    apply_tone_hold(model, &mut analysis);
    let manual = model
        .document
        .borrow()
        .as_ref()
        .is_some_and(|document| document.manual_preamp);
    MANUAL_PREAMP.with(|flag| flag.set(manual));
    set_analysis_label(label, &analysis);
    let ir_curve = model
        .document
        .borrow()
        .as_ref()
        .filter(|document| !document.convolutions.is_empty())
        .map(|document| {
            let eq = analyze_profile_preview(document, model.sample_rate.get(), 0.0);
            let without = |full: &[ResponsePoint], eq: &[ResponsePoint]| {
                full.iter()
                    .map(|point| ResponsePoint {
                        frequency: point.frequency,
                        gain_db: point.gain_db - interpolate_response(eq, point.frequency),
                    })
                    .collect::<Vec<_>>()
            };
            [
                without(&analysis.left.response, &eq.left.response),
                without(&analysis.right.response, &eq.right.response),
            ]
        });
    *model.ir_curve.borrow_mut() = ir_curve;
    *model.analysis.borrow_mut() = Some(analysis);
}

/// Instant local analysis of an edited document. The local analyser only
/// knows EQ, so with an impulse response its stored curve is added and the
/// gain readouts stay at the service's last exact values.
fn preview_analysis(model: &Model, document: &ProfileDocument) -> ProfileAnalysis {
    MANUAL_PREAMP.with(|manual| manual.set(document.manual_preamp));
    let mut preview =
        analyze_profile_preview(document, model.sample_rate.get(), model.manual_trim.get());
    if document.convolutions.is_empty() {
        apply_tone_hold(model, &mut preview);
        return preview;
    }
    if let Some(ir) = model.ir_curve.borrow().as_ref() {
        for (channel, curve) in [&mut preview.left, &mut preview.right].into_iter().zip(ir) {
            for point in &mut channel.response {
                point.gain_db += interpolate_response(curve, point.frequency);
            }
        }
    }
    if let Some(service) = model.analysis.borrow().as_ref() {
        preview.match_gain_db = service.match_gain_db;
        preview.safety_attenuation_db = service.safety_attenuation_db;
        preview.effective_gain_db = service.effective_gain_db;
        preview.headroom_limited = service.headroom_limited;
        preview.left.preamp_db = service.left.preamp_db;
        preview.right.preamp_db = service.right.preamp_db;
        if document.manual_preamp {
            preview.safety_attenuation_db = -preview.match_gain_db;
            preview.effective_gain_db = model.manual_trim.get();
            preview.headroom_limited = false;
        }
    }
    preview
}

/// Gain of a log-frequency response at `frequency`, linearly interpolated.
fn interpolate_response(points: &[ResponsePoint], frequency: f64) -> f64 {
    let Some(first) = points.first() else {
        return 0.0;
    };
    if frequency <= first.frequency {
        return first.gain_db;
    }
    for pair in points.windows(2) {
        if frequency <= pair[1].frequency {
            let span = (pair[1].frequency / pair[0].frequency).ln();
            let amount = if span > 0.0 {
                (frequency / pair[0].frequency).ln() / span
            } else {
                0.0
            };
            return pair[0].gain_db + amount * (pair[1].gain_db - pair[0].gain_db);
        }
    }
    points.last().map_or(0.0, |point| point.gain_db)
}

thread_local! {
    /// The preamp value on the profile tile; set with every analysis.
    static PREAMP_READOUT: RefCell<Option<gtk::Label>> = const { RefCell::new(None) };
    /// The tone generator is holding the gain; the readout says so.
    static LEVEL_HELD: Cell<bool> = const { Cell::new(false) };
    /// The open profile sets its own preamp; the readout says so.
    static MANUAL_PREAMP: Cell<bool> = const { Cell::new(false) };
}

/// A signed decibel value with a typographic minus.
fn signed_db(value: f64, digits: usize) -> String {
    format!("{value:+.digits$}").replace('-', "−")
}

fn set_analysis_label(label: &gtk::Label, analysis: &ProfileAnalysis) {
    let left_preamp = analysis.left.preamp_db + analysis.effective_gain_db;
    let right_preamp = analysis.right.preamp_db + analysis.effective_gain_db;
    use theme::{BLUE, GREEN, RED, WHITE, caption, span};
    let preamp = if (left_preamp - right_preamp).abs() < 0.01 {
        span(BLUE, &signed_db(left_preamp, 2))
    } else {
        format!(
            "{} {}  {} {}",
            caption("L"),
            span(BLUE, &signed_db(left_preamp, 2)),
            caption("R"),
            span(RED, &signed_db(right_preamp, 2))
        )
    };
    let levels = if LEVEL_HELD.with(Cell::get) {
        span(RED, "LEVEL HELD FOR TONE GEN")
    } else if MANUAL_PREAMP.with(Cell::get) {
        let peak = analysis.left.peak_db.max(analysis.right.peak_db) + analysis.effective_gain_db;
        if peak > -0.995 {
            format!(
                "{}     {}",
                span(GREEN, "MANUAL"),
                span(RED, "LIMITER MAY ACT")
            )
        } else {
            span(GREEN, "MANUAL")
        }
    } else {
        format!(
            "{}  {}     {}  {}",
            caption("MATCH"),
            span(GREEN, &signed_db(analysis.match_gain_db, 2)),
            caption("SAFETY"),
            span(WHITE, &signed_db(analysis.safety_attenuation_db, 2))
        )
    };
    label.set_markup(&format!(
        "{}  {preamp}     {levels}{}",
        caption("PREAMP"),
        if analysis.headroom_limited {
            format!("     {}", span(RED, "HEADROOM LIMITED"))
        } else {
            String::new()
        }
    ));
    label.set_tooltip_text(Some(&label.text()));
    PREAMP_READOUT.with(|readout| {
        if let Some(readout) = readout.borrow().as_ref() {
            readout.set_text(&format!(
                "{} dB",
                signed_db(left_preamp.min(right_preamp), 1)
            ));
        }
    });
}

/// The header's status strip: what plays on the system output, then the
/// engine's rate and rough added DSP latency.
fn header_markup(status: &serde_json::Value, model: &Model) -> String {
    use theme::{BLUE, GREEN, RED, caption, span};
    let escape = |text: &str| gtk::glib::markup_escape_text(text).to_string();
    let devices = model.devices.borrow();
    let default_device = devices
        .iter()
        .find(|device| device.connected && device.is_default);
    let default_key = default_device.map(|device| device.key.as_storage_key());
    let mut parts = Vec::new();
    if model.engine_off.get() {
        parts.push(span(RED, "ENGINE OFF"));
    } else if let Some(active) = active_output_engine(status, default_key.as_deref()) {
        let number = |key: &str| active.get(key).and_then(serde_json::Value::as_f64);
        if let Some(rate) = number("sample_rate") {
            parts.push(format!(
                "{}  {} kHz",
                caption("RATE"),
                span(BLUE, &format!("{:.1}", rate / 1000.0))
            ));
        }
        if let Some(latency) = output_dsp_latency(status, default_key.as_deref()) {
            parts.push(format!(
                "{}  {}",
                caption("DSP"),
                span(
                    GREEN,
                    &escape(&format_rough_latency_ms(latency.added_ms, false))
                )
            ));
        }
    }
    if let Some(SourceRate::Resampled { source, .. }) = source_rate(status) {
        parts.push(format!(
            "{}  {} kHz  {}",
            caption("SOURCE"),
            span(RED, &format!("{:.1}", source as f64 / 1000.0)),
            caption("RESAMPLED")
        ));
    }
    parts.join("     ")
}

fn update_compact_output_latency(label: &gtk::Label, status: &serde_json::Value, model: &Model) {
    if model.engine_off.get() {
        label.set_visible(false);
        return;
    }
    let default_key = default_device_key(model);
    let Some(latency) = output_dsp_latency(status, default_key.as_deref()) else {
        label.set_visible(false);
        return;
    };
    let rough = gtk::glib::markup_escape_text(&format_rough_latency_ms(latency.added_ms, false));
    label.set_markup(&format!(
        "{}  {}",
        theme::caption("OUT DSP"),
        theme::span(theme::GREEN, &rough)
    ));
    label.set_visible(true);
}

fn refresh_profiles(model: &Rc<Model>, list: &gtk::ListBox) {
    if let Ok(profiles) = model.client.profiles() {
        *model.profiles.borrow_mut() = profiles;
        repopulate_profiles(list, model);
    }
}
/// Re-sort the bank after a rename, keeping the open profile selected
/// without reloading it into the editor.
fn resort_profiles(model: &Rc<Model>) {
    let Some(list) = model
        .live
        .borrow()
        .as_ref()
        .map(|live| live.profile_list.clone())
    else {
        return;
    };
    sort_profiles(&mut model.profiles.borrow_mut());
    let current = model.current_id.borrow().clone();
    let position = model
        .profiles
        .borrow()
        .iter()
        .position(|profile| Some(&profile.id) == current.as_ref());
    model.reordering_profiles.set(true);
    repopulate_profiles(&list, model);
    if let Some(row) = position.and_then(|position| list.row_at_index(position as i32)) {
        list.select_row(Some(&row));
    }
    model.reordering_profiles.set(false);
}

fn repopulate_profiles(list: &gtk::ListBox, model: &Rc<Model>) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    for profile in model.profiles.borrow().iter() {
        list.append(&profile_row(&profile.name, profile.activatable));
    }
    update_live_indicators(model);
}

fn profile_row(name: &str, activatable: bool) -> adw::ActionRow {
    // Profile and output names are plain text and may contain & or <. Set the
    // title after construction, which would otherwise parse it as markup first.
    let row = adw::ActionRow::builder().use_markup(false).build();
    row.set_title(name);
    row.set_subtitle(if activatable {
        "Ready"
    } else {
        "Needs attention"
    });
    row
}

fn show_startup_error(app: &adw::Application, message: &str) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("MassiveEQ")
        .default_width(520)
        .default_height(220)
        .build();
    let status = adw::StatusPage::builder()
        .title("Could not start MassiveEQ")
        .description(message)
        .icon_name("dialog-error-symbolic")
        .build();
    window.set_content(Some(&status));
    window.present();
}

#[cfg(test)]
mod tests {
    use super::sweep_position;
    use super::{
        ChannelSelection, DeviceInfo, Filter, FilterKind, PendingDeviceBypass, ProfileDocument,
        SourceRate, can_add_filter, device_focus_target, displayed_device_bypass, engine_tooltip,
        preferred_device_index, source_rate, tone_frequency, tone_position,
    };
    use super::{PanelSide, panel_origin, steady_panel_side};

    #[test]
    #[ignore = "requires a display; run with xvfb-run and --ignored"]
    fn profile_rows_show_markup_characters_literally() {
        use super::adw::prelude::*;
        use super::gtk;

        fn labels(widget: &gtk::Widget, found: &mut Vec<String>) {
            if let Some(label) = widget.downcast_ref::<gtk::Label>() {
                found.push(label.text().to_string());
            }
            let mut child = widget.first_child();
            while let Some(widget) = child {
                labels(&widget, found);
                child = widget.next_sibling();
            }
        }

        super::adw::init().expect("GTK display");
        let row = super::profile_row("Test & <b>", true);
        row.set_subtitle("Playing on Bowers & Wilkins");
        let mut found = Vec::new();
        labels(row.upcast_ref(), &mut found);
        assert!(found.iter().any(|text| text == "Test & <b>"), "{found:?}");
        assert!(
            found
                .iter()
                .any(|text| text == "Playing on Bowers & Wilkins"),
            "{found:?}"
        );
    }

    #[test]
    fn comparison_slots_follow_the_digit_keys_on_any_layout() {
        use super::gtk::gdk::Key;
        assert_eq!(super::comparison_slot(Key::_1, 10), Some(0));
        assert_eq!(super::comparison_slot(Key::KP_9, 89), Some(8));
        // AZERTY: the unshifted 1 and 9 keys type & and ç.
        assert_eq!(super::comparison_slot(Key::ampersand, 10), Some(0));
        assert_eq!(super::comparison_slot(Key::ccedilla, 18), Some(8));
        assert_eq!(super::comparison_slot(Key::_0, 19), None);
        assert_eq!(super::comparison_slot(Key::a, 38), None);
    }

    #[test]
    fn band_panel_sits_below_high_nodes_and_above_low_ones() {
        let area = (1200.0, 700.0);
        let size = (440.0, 190.0);
        assert_eq!(
            steady_panel_side((600.0, 200.0), size, area, None),
            PanelSide::Below
        );
        assert_eq!(
            steady_panel_side((600.0, 500.0), size, area, None),
            PanelSide::Above
        );
        // A side that still clears the node holds.
        assert_eq!(
            steady_panel_side((600.0, 500.0), size, area, Some(PanelSide::Below)),
            PanelSide::Above
        );
        assert_eq!(
            steady_panel_side((600.0, 340.0), size, area, Some(PanelSide::Below)),
            PanelSide::Below
        );
    }

    #[test]
    fn band_panel_never_covers_its_node() {
        let area = (1200.0, 700.0);
        let size = (440.0, 190.0);
        for node in [(70.0, 60.0), (1150.0, 650.0), (600.0, 690.0), (40.0, 350.0)] {
            let side = steady_panel_side(node, size, area, None);
            let (left, top) = panel_origin(side, node, size, area);
            let covered = node.0 >= left - 12.0
                && node.0 <= left + size.0 + 12.0
                && node.1 >= top - 12.0
                && node.1 <= top + size.1 + 12.0;
            assert!(!covered, "{node:?} {side:?}");
        }
    }
    use massiveeq_core::DeviceKey;

    fn output(id: &str, connected: bool, is_default: bool, profile: Option<&str>) -> DeviceInfo {
        DeviceInfo {
            key: DeviceKey {
                backend: "alsa".into(),
                stable_id: id.into(),
                route: "playback".into(),
            },
            node_name: id.into(),
            description: id.into(),
            channels: 2,
            connected,
            assigned_profile: profile.map(str::to_owned),
            bypassed: false,
            is_default,
        }
    }

    #[test]
    fn sweep_moves_in_log_frequency_and_stops_at_the_end() {
        assert_eq!(sweep_position(0.25, 0.0, 30.0), 0.25);
        assert_eq!(sweep_position(0.25, 7.5, 30.0), 0.5);
        assert_eq!(sweep_position(0.9, 10.0, 15.0), 1.0);
        assert_eq!(sweep_position(0.25, -1.0, 30.0), 0.25);
    }

    #[test]
    fn tone_position_round_trips() {
        assert!((tone_frequency(tone_position(440.0)) - 440.0).abs() < 1e-9);
    }

    #[test]
    fn source_rate_tells_native_from_resampled_playback() {
        let status = |allowed: &[u32], streams: &[u32]| {
            serde_json::json!({ "graph": {
                "rate": 48_000,
                "allowed_rates": allowed,
                "streams": streams.iter().map(|rate| serde_json::json!({"name": "x", "rate": rate})).collect::<Vec<_>>(),
            }})
        };
        assert_eq!(source_rate(&status(&[48_000], &[])), None);
        assert_eq!(
            source_rate(&status(&[48_000], &[48_000])),
            Some(SourceRate::Native)
        );
        assert_eq!(
            source_rate(&status(&[48_000], &[44_100])),
            Some(SourceRate::Resampled {
                source: 44_100,
                graph: 48_000,
                allowed: false,
                fixed: true
            })
        );
        assert!(matches!(
            source_rate(&status(&[44_100, 48_000], &[48_000, 44_100])),
            Some(SourceRate::Resampled {
                allowed: true,
                fixed: false,
                ..
            })
        ));
        assert!(engine_tooltip(&status(&[48_000], &[44_100])).contains("allowed-rates"));
    }

    #[test]
    fn startup_prefers_the_system_default_output() {
        let devices = [
            output("speakers", true, false, Some("flat")),
            output("headphones", true, true, None),
        ];
        assert_eq!(preferred_device_index(&devices), Some(1));
    }

    #[test]
    fn startup_falls_back_to_an_output_with_a_profile() {
        let devices = [
            output("hdmi", true, false, None),
            output("speakers", true, false, Some("flat")),
            output("old", false, false, Some("flat")),
        ];
        assert_eq!(preferred_device_index(&devices), Some(1));
    }

    #[test]
    fn newly_connected_output_takes_focus() {
        let old = [
            output("speakers", true, true, None),
            output("buds", false, false, None),
        ];
        let new = [
            output("buds", true, false, None),
            output("speakers", true, true, None),
        ];
        assert_eq!(device_focus_target(&old, &new), Some(0));
    }

    #[test]
    fn default_output_change_takes_focus() {
        let old = [
            output("buds", true, false, None),
            output("speakers", true, true, None),
        ];
        let new = [
            output("buds", true, true, None),
            output("speakers", true, false, None),
        ];
        assert_eq!(device_focus_target(&old, &new), Some(0));
    }

    #[test]
    fn unchanged_outputs_keep_focus() {
        let old = [
            output("buds", true, true, None),
            output("speakers", false, false, None),
        ];
        assert_eq!(device_focus_target(&old, &old.clone()), None);
        let fewer = [output("buds", true, true, None)];
        assert_eq!(device_focus_target(&old, &fewer), None);
    }

    #[test]
    fn bluetooth_route_change_is_not_a_new_arrival() {
        let route = |device: &DeviceInfo, route: &str| {
            let mut device = device.clone();
            device.key.route = route.into();
            device
        };
        let speakers = output("speakers", true, true, None);
        let buds = output("buds", true, false, None);
        // The headset connected on its call route; focus already moved to it.
        let old = [route(&buds, "headset-head-unit"), speakers.clone()];
        // It switches to music and the call route is remembered, disconnected.
        let mut call = route(&buds, "headset-head-unit");
        call.connected = false;
        let new = [route(&buds, "a2dp-sink"), speakers.clone(), call];
        assert_eq!(device_focus_target(&old, &new), None);
        // A new system default on the same headset does not take focus again.
        let mut old_default = old.clone();
        old_default[0].is_default = true;
        old_default[1].is_default = false;
        let mut new_default = new.clone();
        new_default[0].is_default = true;
        new_default[1].is_default = false;
        assert_eq!(device_focus_target(&old_default, &new_default), None);
    }

    #[test]
    fn pending_filter_toggle_wins_over_stale_service_poll() {
        let pending = PendingDeviceBypass {
            device_key: "selected-output".into(),
            bypassed: true,
        };

        assert!(displayed_device_bypass(
            "selected-output",
            false,
            Some(&pending)
        ));
    }

    #[test]
    fn pending_filter_toggle_does_not_leak_to_another_output() {
        let pending = PendingDeviceBypass {
            device_key: "other-output".into(),
            bypassed: true,
        };

        assert!(!displayed_device_bypass(
            "selected-output",
            false,
            Some(&pending)
        ));
    }

    #[test]
    fn graph_add_respects_the_per_channel_band_limit() {
        let mut document = ProfileDocument::empty("limit");
        document.filters = (0..64)
            .map(|_| Filter {
                enabled: true,
                kind: FilterKind::Peaking,
                frequency: 1_000.0,
                gain_db: 0.0,
                q: 1.0,
                bandwidth: None,
                channels: ChannelSelection::Left,
            })
            .collect();

        assert!(!can_add_filter(&document, ChannelSelection::All));
        assert!(!can_add_filter(&document, ChannelSelection::Left));
        assert!(can_add_filter(&document, ChannelSelection::Right));
    }

    #[test]
    fn rough_latency_formatting_covers_zero_sub_ms_and_large_delays() {
        assert_eq!(super::format_rough_latency_ms(0.0, false), "~0 ms");
        assert_eq!(super::format_rough_latency_ms(0.4, false), "<1 ms");
        assert_eq!(super::format_rough_latency_ms(4.24, false), "~4.2 ms");
        assert_eq!(super::format_rough_latency_ms(21.33, false), "~21 ms");
        assert_eq!(super::format_rough_latency_ms(21.33, true), "~21 ms+");
    }

    #[test]
    fn output_latency_matches_default_device_and_explains_convolution_delay() {
        let status = serde_json::json!({
            "global_bypass": false,
            "graph": { "rate": 48_000, "quantum": 1_024 },
            "engine": {
                "active": [
                    {
                        "device": "alsa|speakers|playback",
                        "sample_rate": 48_000,
                        "dsp_latency_frames": 0,
                        "dsp_latency_ms": 0.0,
                        "buffer_latency_frames": 0,
                        "buffer_latency_ms": 0.0,
                        "added_latency_ms": 0.0,
                        "process_average_us": 120.0
                    },
                    {
                        "device": "alsa|headphones|playback",
                        "sample_rate": 48_000,
                        "block_frames": 512,
                        "dsp_latency_frames": 1_024,
                        "dsp_latency_ms": 21.333,
                        "buffer_latency_frames": 0,
                        "buffer_latency_ms": 0.0,
                        "added_latency_ms": 21.333,
                        "process_average_us": 450.0
                    }
                ]
            }
        });
        let speakers = super::output_dsp_latency(&status, Some("alsa|speakers|playback")).unwrap();
        assert_eq!(speakers.added_ms, 0.0);
        assert_eq!(speakers.cycle_frames, Some(1_024));
        assert!(super::output_latency_tooltip(&speakers).contains("roughly ~0 ms"));
        assert!(super::output_latency_tooltip(&speakers).contains("zero-latency EQ/limiter"));

        let headphones =
            super::output_dsp_latency(&status, Some("alsa|headphones|playback")).unwrap();
        assert!((headphones.added_ms - 21.333).abs() < 1e-6);
        assert_eq!(headphones.cycle_frames, Some(512));
        assert!(super::output_latency_tooltip(&headphones).contains("roughly ~21 ms"));
        assert!(super::output_latency_tooltip(&headphones).contains("1024 frames"));

        // Direct/unassigned default output does not inherit another device's latency.
        assert!(super::output_dsp_latency(&status, Some("alsa|hdmi|playback")).is_none());
        assert!(engine_tooltip(&status).contains("Output DSP adds roughly ~0 ms"));
    }
}
