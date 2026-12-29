//! The gear beside the graph: its dB scale, then the app's appearance. The
//! choices are shared by the Output and Microphone views.
use crate::{Segmented, accent, graph, menu};
use gtk4 as gtk;
use gtk4::prelude::*;
use std::{cell::Cell, rc::Rc};

const SETTING: &str = "graph_range_db";
const PRESETS: [f64; 3] = [6.0, 12.0, 20.0];
const CUSTOM: usize = PRESETS.len() + 1;

/// The option showing a range: Auto, a preset, or Custom.
fn option_for(range: Option<f64>) -> usize {
    range.map_or(0, |range| {
        PRESETS
            .iter()
            .position(|preset| *preset == range)
            .map_or(CUSTOM, |index| index + 1)
    })
}

fn choose(range: Option<f64>) {
    if graph::fixed_range() != range {
        graph::fix_range(range);
        accent::save_setting(SETTING, range.into());
    }
}

/// Restore the saved scale. Call once, before the first graph is drawn.
pub fn load() {
    graph::fix_range(accent::setting(SETTING).and_then(|value| value.as_f64()));
}

/// The gear over the dB axis and its menu.
pub fn attach(overlay: &gtk::Overlay, graph: &gtk::DrawingArea) {
    let button = gtk::MenuButton::new();
    button.set_icon_name("emblem-system-symbolic");
    button.add_css_class("layer-button");
    button.set_tooltip_text(Some("View settings"));
    button.update_property(&[gtk::accessible::Property::Label("View settings")]);

    let panel = menu::panel("View", None);
    let section = menu::section(&panel, "GRAPH SCALE");
    let options = Rc::new(Segmented::new(
        &["AUTO", "±6", "±12", "±20", "CUSTOM"],
        option_for(graph::fixed_range()),
    ));
    section.append(&options.root);
    let custom = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    custom.set_margin_top(8);
    let (low, high) = graph::FIXED_RANGE_DB;
    let spin = gtk::SpinButton::with_range(low, high, 1.0);
    spin.set_width_chars(4);
    spin.update_property(&[gtk::accessible::Property::Label(
        "Custom graph range in decibels",
    )]);
    custom.append(&gtk::Label::new(Some("±")));
    custom.append(&spin);
    custom.append(&gtk::Label::new(Some("dB")));
    section.append(&custom);
    let help = menu::help(
        &section,
        "Auto widens to fit the EQ. A fixed range stays put; bands past it sit at the edge.",
    );
    help.set_margin_top(6);
    let popover = gtk::Popover::new();
    popover.add_css_class("menu-popover");
    accent::add_appearance(&panel, &popover);
    popover.set_child(Some(&panel));
    button.set_popover(Some(&popover));

    // Setting the controls to the current scale must not choose a new one.
    let syncing = Rc::new(Cell::new(false));
    let sync: Rc<dyn Fn()> = Rc::new({
        let options = options.clone();
        let (spin, custom, graph) = (spin.clone(), custom.clone(), graph.clone());
        let syncing = syncing.clone();
        move || {
            let range = graph::fixed_range();
            syncing.set(true);
            // Typing a custom range that matches a preset stays on Custom.
            if options.selected() as usize != CUSTOM || range.is_none() {
                options.buttons[option_for(range)].set_active(true);
            }
            if let Some(range) = range {
                spin.set_value(range);
            }
            custom.set_visible(options.selected() as usize == CUSTOM);
            syncing.set(false);
            graph.queue_draw();
        }
    });
    options.connect_changed({
        // The buttons own this callback, so it can't own them.
        let options = Rc::downgrade(&options);
        let (spin, sync, syncing) = (spin.clone(), sync.clone(), syncing.clone());
        move || {
            let Some(options) = options.upgrade().filter(|_| !syncing.get()) else {
                return;
            };
            choose(match options.selected() as usize {
                0 => None,
                // Start from the range on screen.
                CUSTOM => Some(graph::shown_range().clamp(low, high)),
                preset => Some(PRESETS[preset - 1]),
            });
            sync();
            if options.selected() as usize == CUSTOM {
                spin.grab_focus();
            }
        }
    });
    spin.connect_value_changed({
        let (sync, syncing) = (sync.clone(), syncing.clone());
        move |spin| {
            if !syncing.get() {
                choose(Some(spin.value()));
                sync();
            }
        }
    });

    let holder = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    holder.add_css_class("graph-layers");
    holder.add_css_class("view-settings");
    holder.set_halign(gtk::Align::Start);
    holder.set_valign(gtk::Align::Start);
    holder.set_margin_start(18);
    holder.set_margin_top(12);
    holder.append(&button);
    overlay.add_overlay(&holder);
    // Under the band panel, as the layer buttons are.
    holder.insert_after(overlay, overlay.child().as_ref());
    sync();
    // The other view may have changed the scale since this one was shown.
    holder.connect_map(move |_| sync());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_range_shows_as_its_own_option() {
        assert_eq!(option_for(None), 0);
        assert_eq!(option_for(Some(6.0)), 1);
        assert_eq!(option_for(Some(20.0)), 3);
        assert_eq!(option_for(Some(15.0)), CUSTOM);
    }
}
