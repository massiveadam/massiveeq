//! Shared node-anchored panel positioning for playback and microphone EQ.
use crate::{PanelSide, graph, knob::Knob, panel_origin, steady_panel_side};
use gtk::prelude::*;
use gtk4 as gtk;
use std::{cell::Cell, rc::Rc};

pub struct Anchor {
    pub index: usize,
    pub frequency: f64,
    pub gain_db: f64,
    pub graph_dragging: bool,
}

/// Holds the panel in one place for every band. Off, it follows each node.
pub fn pin_button() -> gtk::ToggleButton {
    let pin = gtk::ToggleButton::new();
    pin.set_icon_name("view-pin-symbolic");
    pin.add_css_class("band-pin");
    pin.set_tooltip_text(Some("Keep this panel here for every band"));
    pin.update_property(&[gtk::accessible::Property::Label("Pin panel in place")]);
    pin.set_focus_on_click(false);
    pin
}

fn save_pin(key: &str, place: Option<(f64, f64)>) {
    crate::accent::save_setting(
        key,
        place.map_or(serde_json::Value::Null, |(x, y)| serde_json::json!([x, y])),
    );
}

fn saved_pin(key: &str) -> Option<(f64, f64)> {
    let value = crate::accent::setting(key)?;
    let point = value.as_array()?;
    let at = |index: usize| point.get(index)?.as_f64().filter(|value| value.is_finite());
    Some((at(0)?, at(1)?))
}

/// Keep controls just below or above their node, inside the graph.
/// Hold their position while hovering, dragging a knob, or typing a value.
pub fn attach(
    overlay: &gtk::Overlay,
    graph: &gtk::DrawingArea,
    panel: &gtk::Box,
    knobs: &[&Knob],
    // The pin button, and the setting that remembers its place.
    (pin, pin_setting): (&gtk::ToggleButton, &'static str),
    anchor: impl Fn() -> Option<Anchor> + 'static,
) {
    // The panel follows its node, but holds still while the pointer is on it
    // or one of its knobs is dragged: a panel moving under the pointer would
    // carry a knob away mid-drag and send the mouse wheel to the graph.
    let hovered = Rc::new(Cell::new(false));
    let dragging = Rc::new(Cell::new(false));
    let placed = Rc::new(Cell::new(None::<(usize, gtk::gdk::Rectangle)>));
    let motion = gtk::EventControllerMotion::new();
    motion.connect_enter({
        let hovered = hovered.clone();
        move |_, _, _| hovered.set(true)
    });
    motion.connect_leave({
        let hovered = hovered.clone();
        let overlay = overlay.clone();
        move |_| {
            hovered.set(false);
            overlay.queue_allocate();
        }
    });
    panel.add_controller(motion);
    for control in knobs {
        let dragging = dragging.clone();
        let overlay = overlay.clone();
        control.connect_dragging(move |active| {
            dragging.set(active);
            if !active {
                overlay.queue_allocate();
            }
        });
    }
    // Dragging the panel's background moves it, and it stays where it was
    // put until another band is picked. Knobs and buttons claim their own
    // presses, so only empty parts of the panel start a move.
    let pinned = Rc::new(Cell::new(None::<(usize, (f64, f64))>));
    // Where the pin button holds the panel, whichever band is picked.
    let fixed = Rc::new(Cell::new(saved_pin(pin_setting)));
    pin.set_active(fixed.get().is_some());
    pin.connect_toggled({
        let fixed = fixed.clone();
        let placed = placed.clone();
        let overlay = overlay.clone();
        move |pin| {
            fixed.set(if pin.is_active() {
                placed
                    .get()
                    .map(|(_, place)| (f64::from(place.x()), f64::from(place.y())))
            } else {
                None
            });
            save_pin(pin_setting, fixed.get());
            overlay.queue_allocate();
        }
    });
    // The band being moved, and where in the panel the pointer took hold.
    let grab = Rc::new(Cell::new(None::<(usize, (f64, f64))>));
    let drag = gtk::GestureDrag::new();
    drag.connect_drag_begin({
        let placed = placed.clone();
        let grab = grab.clone();
        let panel = panel.clone();
        move |_, x, y| {
            grab.set(placed.get().map(|(index, _)| (index, (x, y))));
            panel.set_cursor_from_name(Some("grabbing"));
        }
    });
    drag.connect_drag_update({
        let grab = grab.clone();
        let pinned = pinned.clone();
        let fixed = fixed.clone();
        let overlay = overlay.clone();
        let panel = panel.clone();
        move |gesture, _, _| {
            // Measured against the overlay, which stays put while the panel
            // moves under the pointer.
            let Some((index, (grab_x, grab_y))) = grab.get() else {
                return;
            };
            let Some((x, y)) = gesture.point(None) else {
                return;
            };
            let Some(point) =
                panel.compute_point(&overlay, &gtk::graphene::Point::new(x as f32, y as f32))
            else {
                return;
            };
            let place = (f64::from(point.x()) - grab_x, f64::from(point.y()) - grab_y);
            if fixed.get().is_some() {
                fixed.set(Some(place));
            } else {
                pinned.set(Some((index, place)));
            }
            overlay.queue_allocate();
        }
    });
    drag.connect_drag_end({
        let panel = panel.clone();
        let grab = grab.clone();
        let fixed = fixed.clone();
        move |_, _, _| {
            grab.set(None);
            if fixed.get().is_some() {
                save_pin(pin_setting, fixed.get());
            }
            panel.set_cursor(None::<&gtk::gdk::Cursor>);
        }
    });
    panel.add_controller(drag);
    // Otherwise sit just below or above the node, the same way every time.
    let side = Rc::new(Cell::new(PanelSide::Below));
    overlay.connect_get_child_position({
        let graph = graph.clone();
        let panel = panel.clone();
        move |overlay, child| {
            if child != panel.upcast_ref::<gtk::Widget>() {
                return None;
            }
            let anchor = anchor()?;
            let index = anchor.index;
            let (frequency, gain_db) = (anchor.frequency, anchor.gain_db);
            let (width, height) = (graph.width() as f64, graph.height() as f64);
            let node = graph::filter_point_position(frequency, gain_db, width, height);
            // The panel stays above anything floating at the bottom of the
            // graph (the band chips), so it never covers another band's chip.
            let floor = floor_above_overlays(overlay, &graph, height);
            // Narrow graphs get a narrower panel; its top row wraps to fit.
            let (minimum, natural, _, _) = panel.measure(gtk::Orientation::Horizontal, -1);
            let panel_width = (natural as f64).min(width - 16.0).max(minimum as f64);
            let (_, panel_height, _, _) =
                panel.measure(gtk::Orientation::Vertical, panel_width as i32);
            let size = (panel_width, panel_height as f64);
            // A panel moved for one band goes back to automatic placement
            // once another band is picked.
            if pinned
                .get()
                .is_some_and(|(pinned_index, _)| pinned_index != index)
            {
                pinned.set(None);
            }
            let held = fixed.get().or_else(|| {
                pinned
                    .get()
                    .filter(|(pinned_index, _)| *pinned_index == index)
                    .map(|(_, place)| place)
            });
            if let Some((left, top)) = held {
                let left = left.clamp(8.0, (width - panel_width - 8.0).max(8.0));
                let top = top.clamp(8.0, (floor - size.1 - 8.0).max(8.0));
                let rectangle = gtk::gdk::Rectangle::new(
                    left as i32,
                    top as i32,
                    panel_width as i32,
                    panel_height,
                );
                placed.set(Some((index, rectangle)));
                return Some(rectangle);
            }
            if (hovered.get()
                || dragging.get()
                || panel
                    .root()
                    .and_then(|root| root.focus())
                    .is_some_and(|focus| focus.is::<gtk::Text>() && focus.is_ancestor(&panel)))
                && let Some((placed_index, rectangle)) = placed.get()
                && placed_index == index
            {
                return Some(rectangle);
            }
            let previous = (placed
                .get()
                .is_some_and(|(placed_index, _)| placed_index == index))
            .then(|| side.get());
            // Moving the node keeps the panel on its side rather than
            // letting it hop around under the pointer.
            let chosen = match previous {
                Some(previous) if anchor.graph_dragging => previous,
                _ => steady_panel_side(node, size, (width, floor), previous),
            };
            side.set(chosen);
            let (left, top) = panel_origin(chosen, node, size, (width, floor));
            let rectangle =
                gtk::gdk::Rectangle::new(left as i32, top as i32, panel_width as i32, panel_height);
            placed.set(Some((index, rectangle)));
            Some(rectangle)
        }
    });
}

/// Overlay children with this CSS class keep the band panel above them.
pub const PANEL_FLOOR_CLASS: &str = "panel-floor";

/// The y in `graph` above every visible overlay child marked
/// [`PANEL_FLOOR_CLASS`], or `height` when there is none.
fn floor_above_overlays(overlay: &gtk::Overlay, graph: &gtk::DrawingArea, height: f64) -> f64 {
    let mut floor = height;
    let mut next = overlay.first_child();
    while let Some(widget) = next {
        if widget.has_css_class(PANEL_FLOOR_CLASS)
            && widget.is_visible()
            && widget.height() > 0
            && let Some(bounds) = widget.compute_bounds(graph)
        {
            floor = floor.min(f64::from(bounds.y()));
        }
        next = widget.next_sibling();
    }
    floor
}
