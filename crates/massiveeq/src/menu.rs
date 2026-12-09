//! The building blocks of the footer and header menus: titled sections
//! separated by hairlines, a status line saying what is loaded, and a row of
//! small text actions, instead of a stack of full-width buttons.
use gtk4 as gtk;
use gtk4::prelude::*;

/// A menu's body, with its title and an optional control on the right.
pub fn panel(title: &str, trailing: Option<&gtk::Widget>) -> gtk::Box {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.add_css_class("menu-panel");
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    head.add_css_class("menu-head");
    let label = gtk::Label::new(Some(title));
    label.add_css_class("menu-title");
    label.set_xalign(0.0);
    label.set_hexpand(true);
    head.append(&label);
    if let Some(trailing) = trailing {
        trailing.set_valign(gtk::Align::Center);
        head.append(trailing);
    }
    body.append(&head);
    body
}

/// A section: a small caption, then the rows given.
pub fn section(panel: &gtk::Box, caption: &str) -> gtk::Box {
    let section = gtk::Box::new(gtk::Orientation::Vertical, 4);
    section.add_css_class("menu-section");
    let label = gtk::Label::new(Some(caption));
    label.add_css_class("menu-caption");
    label.set_xalign(0.0);
    section.append(&label);
    panel.append(&section);
    section
}

/// What a section currently holds, such as a file name or "None".
pub fn status(section: &gtk::Box) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.add_css_class("menu-status");
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_max_width_chars(34);
    section.append(&label);
    label
}

/// A line explaining a section, in the quieter body text.
pub fn help(section: &gtk::Box, text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("menu-help");
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_max_width_chars(44);
    section.append(&label);
    label
}

/// A row of small text actions under a section's status, set in the mono
/// capitals of the site's links. Screen readers get the plain wording.
pub fn actions(section: &gtk::Box, labels: &[&str]) -> Vec<gtk::Button> {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    row.add_css_class("menu-actions");
    let buttons = labels
        .iter()
        .map(|label| {
            let button = gtk::Button::with_label(&label.to_uppercase());
            button.add_css_class("menu-action");
            button.reset_relation(gtk::AccessibleRelation::LabelledBy);
            button.update_property(&[gtk::accessible::Property::Label(label)]);
            row.append(&button);
            button
        })
        .collect();
    section.append(&row);
    buttons
}

/// A larger row that runs a command: a title, a line explaining it, and an
/// arrow, all one button.
pub fn command(section: &gtk::Box, title: &str, detail: &str) -> gtk::Button {
    let button = gtk::Button::new();
    button.add_css_class("menu-command");
    let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    text.set_hexpand(true);
    let name = gtk::Label::new(Some(title));
    name.add_css_class("menu-command-title");
    name.set_xalign(0.0);
    let line = gtk::Label::new(Some(detail));
    line.add_css_class("menu-status");
    line.set_xalign(0.0);
    line.set_wrap(true);
    line.set_max_width_chars(34);
    text.append(&name);
    text.append(&line);
    let arrow = gtk::Label::new(Some("→"));
    arrow.add_css_class("menu-arrow");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&text);
    row.append(&arrow);
    button.set_child(Some(&row));
    button.update_property(&[gtk::accessible::Property::Label(title)]);
    section.append(&button);
    button
}
