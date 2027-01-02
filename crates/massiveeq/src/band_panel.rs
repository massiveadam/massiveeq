//! Shared node-anchored panel positioning for playback and microphone EQ.
use crate::{PanelSide, graph, knob::Knob, panel_origin, steady_panel_side};
use gtk::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::{cell::Cell, rc::Rc};

pub struct Anchor {
    pub index: usize,
    pub frequency: f64,
    pub gain_db: f64,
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

/// Space kept between the panel and each side of the graph, together.
const SIDE_MARGINS: f64 = 16.0;

/// Put the knobs on a row of their own, above the buttons, when the graph is
/// too narrow for one row. Wrapping alone would split them unevenly.
pub fn balance_rows(
    overlay: &gtk::Overlay,
    panel: &gtk::Box,
    strip: &adw::WrapBox,
    kind: &impl IsA<gtk::Widget>,
    knobs: &gtk::Box,
) {
    let overlay = overlay.downgrade();
    let strip = strip.clone();
    let kind = kind.clone().upcast::<gtk::Widget>();
    let knobs = knobs.clone();
    // Checked each frame like the footer: children can't be reordered while
    // the overlay is placing them.
    let last_floor = Cell::new(0.0);
    panel.add_tick_callback(move |panel, _| {
        let Some(overlay) = overlay.upgrade() else {
            return gtk::glib::ControlFlow::Break;
        };
        // The panel may have been placed before the playback dock moved.
        if let Some(graph) = overlay.child().and_downcast::<gtk::DrawingArea>() {
            let floor = floor_above_overlays(&overlay, &graph, f64::from(graph.height()));
            if last_floor.replace(floor) != floor {
                overlay.queue_allocate();
            }
        }
        let (_, natural, _, _) = panel.measure(gtk::Orientation::Horizontal, -1);
        let two_rows = f64::from(natural) > f64::from(overlay.width()) - SIDE_MARGINS;
        let knobs_first = strip.first_child().as_ref() == Some(knobs.upcast_ref());
        if two_rows != knobs_first {
            if two_rows {
                strip.reorder_child_after(&knobs, None::<&gtk::Widget>);
            } else {
                strip.reorder_child_after(&kind, None::<&gtk::Widget>);
            }
        }
        gtk::glib::ControlFlow::Continue
    });
}

/// The panel's width with its knobs on one row and its buttons on the next.
fn two_row_width(panel: &gtk::Box, natural: i32, knobs: &gtk::Widget) -> Option<i32> {
    let strip = panel.first_child().and_downcast::<adw::WrapBox>()?;
    let spacing = strip.child_spacing();
    let (mut buttons, mut content) = (-spacing, -spacing);
    let mut next = strip.first_child();
    while let Some(child) = next {
        let (_, width, _, _) = child.measure(gtk::Orientation::Horizontal, -1);
        content += width + spacing;
        if &child != knobs {
            buttons += width + spacing;
        }
        next = child.next_sibling();
    }
    let (_, knobs, _, _) = knobs.measure(gtk::Orientation::Horizontal, -1);
    Some(buttons.max(knobs) + natural - content)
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
    // put until another band is picked. Knobs claim a press once it moves;
    // buttons only claim it on release, so presses on them are turned away.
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
        let overlay = overlay.clone();
        let panel = panel.clone();
        move |gesture, x, y| {
            let on_button = panel
                .pick(x, y, gtk::PickFlags::DEFAULT)
                .is_some_and(|widget| {
                    widget.is::<gtk::Button>()
                        || widget.ancestor(gtk::Button::static_type()).is_some()
                });
            if on_button {
                grab.set(None);
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            // Measured from the corner the panel is placed by. The panel's own
            // coordinates start inside its border and padding.
            let point =
                panel.compute_point(&overlay, &gtk::graphene::Point::new(x as f32, y as f32));
            grab.set(placed.get().zip(point).map(|((index, place), point)| {
                (
                    index,
                    (
                        f64::from(point.x()) - f64::from(place.x()),
                        f64::from(point.y()) - f64::from(place.y()),
                    ),
                )
            }));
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
    let knob_row = knobs
        .first()
        .and_then(|knob| knob.ancestor(adw::WrapBox::static_type()))
        .and_then(|strip| row_holding(&strip, knobs[0].upcast_ref()));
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
            let (minimum, natural, _, _) = panel.measure(gtk::Orientation::Horizontal, -1);
            let available = width - SIDE_MARGINS;
            let wanted = if f64::from(natural) > available {
                knob_row
                    .as_ref()
                    .and_then(|knobs| two_row_width(&panel, natural, knobs))
                    .unwrap_or(natural)
            } else {
                natural
            };
            let panel_width = f64::from(wanted).min(available).max(f64::from(minimum));
            let (_, panel_height, _, _) =
                panel.measure(gtk::Orientation::Vertical, panel_width as i32);
            let size = (panel_width, panel_height as f64);
            // It stays under the buttons at the top too, unless the graph is
            // too short to spare the room.
            let ceiling = ceiling_below_overlays(overlay, &graph);
            let ceiling = if floor - ceiling < size.1 * 2.0 + 60.0 {
                0.0
            } else {
                ceiling
            };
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
            // Moving the node keeps the panel on its side while there is
            // room, so it changes sides once rather than covering the node.
            let node = (node.0, node.1 - ceiling);
            let area = (width, floor - ceiling);
            let chosen = steady_panel_side(node, size, area, previous);
            side.set(chosen);
            let (left, top) = panel_origin(chosen, node, size, area);
            let top = top + ceiling;
            let rectangle =
                gtk::gdk::Rectangle::new(left as i32, top as i32, panel_width as i32, panel_height);
            placed.set(Some((index, rectangle)));
            Some(rectangle)
        }
    });
}

/// The direct child of `strip` that `widget` sits in.
fn row_holding(strip: &gtk::Widget, widget: &gtk::Widget) -> Option<gtk::Widget> {
    let mut next = strip.first_child();
    while let Some(child) = next {
        if widget.is_ancestor(&child) {
            return Some(child);
        }
        next = child.next_sibling();
    }
    None
}

/// Overlay children with this CSS class keep the band panel below them.
pub const PANEL_CEILING_CLASS: &str = "panel-ceiling";

/// The y in `graph` below every visible overlay child marked
/// [`PANEL_CEILING_CLASS`], or 0 when there is none.
fn ceiling_below_overlays(overlay: &gtk::Overlay, graph: &gtk::DrawingArea) -> f64 {
    let mut ceiling = 0.0_f64;
    let mut next = overlay.first_child();
    while let Some(widget) = next {
        if widget.has_css_class(PANEL_CEILING_CLASS)
            && widget.is_visible()
            && let Some(bounds) = widget.compute_bounds(graph)
        {
            ceiling = ceiling.max(f64::from(bounds.y() + bounds.height()));
        }
        next = widget.next_sibling();
    }
    ceiling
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
