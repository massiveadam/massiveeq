//! The header's SYNC menu: optional account sync of profiles between this
//! computer and other devices (docs/sync.md). The audio service does the
//! syncing; this only signs in and shows how it went.
use crate::client::Client;
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use std::rc::Rc;

const PRIVACY_URL: &str = "https://massiveeq.org/privacy";
const SUPPORT_URL: &str = "https://liberapay.com/massiveadam";

/// Runs `work` on a thread and `done` back on the main loop.
fn background<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
    done: impl FnOnce(Result<T, String>) + 'static,
) {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    let mut done = Some(done);
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return gtk::glib::ControlFlow::Continue,
            Err(_) => Err("The audio service did not answer. Try again.".into()),
        };
        if let Some(done) = done.take() {
            done(result);
        }
        gtk::glib::ControlFlow::Break
    });
}

struct Ui {
    client: Client,
    window: adw::ApplicationWindow,
    stack: gtk::Stack,
    email: gtk::Entry,
    code: gtk::Entry,
    send: gtk::Button,
    sign_in: gtk::Button,
    account_email: gtk::Label,
    account_state: gtk::Label,
    sync_now: gtk::Button,
    server: gtk::Label,
    message: gtk::Label,
}

impl Ui {
    fn busy(&self, busy: bool) {
        for widget in [&self.send, &self.sign_in, &self.sync_now] {
            widget.set_sensitive(!busy);
        }
        if !busy {
            self.sign_in
                .set_sensitive(self.code.text().trim().len() == 6);
        }
    }

    fn show_error(&self, error: Option<&str>) {
        self.message.set_text(error.unwrap_or(""));
        self.message.set_visible(error.is_some());
    }

    fn apply(&self, status: &serde_json::Value) {
        let signed_in = status["signed_in"].as_bool().unwrap_or(false);
        self.stack
            .set_visible_child_name(if signed_in { "account" } else { "sign-in" });
        self.server.set_text(&format!(
            "SERVER  {}",
            status["server"]
                .as_str()
                .unwrap_or("")
                .trim_start_matches("https://")
        ));
        if signed_in {
            self.account_email
                .set_text(status["email"].as_str().unwrap_or(""));
            let state = match (status["last_error"].as_str(), status["last_sync"].as_u64()) {
                (Some(error), _) => error.to_uppercase(),
                (None, Some(at)) => format!("SYNCED {}", ago(at)),
                (None, None) => "NOT SYNCED YET".to_owned(),
            };
            self.account_state.set_text(&state);
        }
    }

    fn refresh(self: &Rc<Self>) {
        let client = self.client.clone();
        let ui = self.clone();
        background(
            move || client.sync_status().map_err(|e| e.to_string()),
            move |result| match result {
                Ok(status) => ui.apply(&status),
                Err(error) => ui.show_error(Some(&error)),
            },
        );
    }

    /// Runs one account call, then shows the status it returns.
    fn act(
        self: &Rc<Self>,
        work: impl FnOnce(&Client) -> anyhow::Result<serde_json::Value> + Send + 'static,
    ) {
        self.busy(true);
        self.show_error(None);
        let client = self.client.clone();
        let ui = self.clone();
        background(
            move || work(&client).map_err(|e| e.to_string()),
            move |result| {
                ui.busy(false);
                match result {
                    Ok(value) => {
                        let status = if value.get("status").is_some() {
                            &value["status"]
                        } else {
                            &value
                        };
                        if status.get("signed_in").is_some() {
                            ui.apply(status);
                        } else {
                            ui.refresh();
                        }
                    }
                    Err(error) => ui.show_error(Some(&error)),
                }
            },
        );
    }
}

fn ago(ms: u64) -> String {
    let minutes = ago_ms(ms) / 60_000;
    match minutes {
        0 => "JUST NOW".to_owned(),
        1..=59 => format!("{minutes} MIN AGO"),
        60..=1439 => format!("{} H AGO", minutes / 60),
        _ => format!("{} DAYS AGO", minutes / 1440),
    }
}

fn caption(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("panel-title");
    label.set_xalign(0.0);
    label
}

fn note(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("level-code");
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_max_width_chars(34);
    label
}

pub fn account_menu(client: Client, window: &adw::ApplicationWindow) -> gtk::MenuButton {
    let menu = gtk::MenuButton::new();
    menu.set_label("SYNC");
    menu.add_css_class("flat");
    menu.set_valign(gtk::Align::Center);
    menu.set_tooltip_text(Some("Sync profiles with your other devices"));
    menu.update_property(&[gtk::accessible::Property::Label("Account and sync")]);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_top(10);
    content.set_margin_bottom(10);
    content.set_margin_start(10);
    content.set_margin_end(10);
    content.set_width_request(300);
    content.append(&caption("ACCOUNT"));

    // Signed out.
    let sign_in_page = gtk::Box::new(gtk::Orientation::Vertical, 8);
    sign_in_page.append(&note(
        "Sync profiles with MassiveEQ on your other computers and phones. \
         Optional: without an account nothing leaves this computer.",
    ));
    let email = gtk::Entry::new();
    email.set_placeholder_text(Some("Email"));
    email.set_input_purpose(gtk::InputPurpose::Email);
    let send = gtk::Button::with_label("Send code");
    let code = gtk::Entry::new();
    code.set_placeholder_text(Some("6-digit code from the email"));
    code.set_input_purpose(gtk::InputPurpose::Digits);
    code.set_max_length(6);
    code.set_visible(false);
    let sign_in = gtk::Button::with_label("Sign in");
    sign_in.add_css_class("suggested-action");
    sign_in.set_visible(false);
    sign_in.set_sensitive(false);
    sign_in_page.append(&email);
    sign_in_page.append(&send);
    sign_in_page.append(&code);
    sign_in_page.append(&sign_in);

    // Signed in.
    let account_page = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let account_email = gtk::Label::new(None);
    account_email.set_xalign(0.0);
    let account_state = note("");
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let sync_now = gtk::Button::with_label("Sync now");
    sync_now.add_css_class("suggested-action");
    let sign_out = gtk::Button::with_label("Sign out");
    let delete = gtk::Button::with_label("Delete account…");
    actions.append(&sync_now);
    actions.append(&sign_out);
    account_page.append(&account_email);
    account_page.append(&account_state);
    account_page.append(&actions);
    account_page.append(&delete);
    account_page.append(&note(
        "Profiles sync between every device on this account. Which output plays \
         which profile stays on each device.",
    ));

    let stack = gtk::Stack::new();
    stack.add_named(&sign_in_page, Some("sign-in"));
    stack.add_named(&account_page, Some("account"));
    stack.set_vhomogeneous(false);
    content.append(&stack);

    let message = note("");
    message.add_css_class("error");
    message.set_visible(false);
    content.append(&message);

    // What sync stores, and a way to help pay for it. Neither is required.
    let links = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    for (label, url) in [("Privacy", PRIVACY_URL), ("Support MassiveEQ", SUPPORT_URL)] {
        let link = gtk::LinkButton::with_label(url, label);
        link.add_css_class("flat");
        links.append(&link);
    }
    content.append(&links);

    let server_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let server = note("");
    server.set_hexpand(true);
    server.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let change_server = gtk::Button::with_label("Change…");
    change_server.add_css_class("flat");
    server_row.append(&server);
    server_row.append(&change_server);
    content.append(&server_row);

    let popover = gtk::Popover::new();
    popover.set_child(Some(&content));
    menu.set_popover(Some(&popover));

    let ui = Rc::new(Ui {
        client,
        window: window.clone(),
        stack,
        email,
        code,
        send,
        sign_in,
        account_email,
        account_state,
        sync_now,
        server,
        message,
    });

    popover.connect_show({
        let ui = ui.clone();
        move |_| ui.refresh()
    });
    ui.send.connect_clicked({
        let ui = ui.clone();
        move |_| {
            let address = ui.email.text().trim().to_owned();
            if !address.contains('@') {
                ui.show_error(Some("Enter your email address."));
                return;
            }
            ui.busy(true);
            ui.show_error(None);
            let client = ui.client.clone();
            let done = ui.clone();
            background(
                move || {
                    client
                        .sync_start_sign_in(&address)
                        .map_err(|e| e.to_string())
                },
                move |result| {
                    done.busy(false);
                    match result {
                        Ok(()) => {
                            done.send.set_label("Send a new code");
                            done.code.set_visible(true);
                            done.sign_in.set_visible(true);
                            done.code.grab_focus();
                        }
                        Err(error) => done.show_error(Some(&error)),
                    }
                },
            );
        }
    });
    ui.email.connect_activate({
        let ui = ui.clone();
        move |_| ui.send.emit_clicked()
    });
    ui.code.connect_changed({
        let ui = ui.clone();
        move |entry| ui.sign_in.set_sensitive(entry.text().trim().len() == 6)
    });
    ui.code.connect_activate({
        let ui = ui.clone();
        move |_| {
            if ui.sign_in.is_sensitive() {
                ui.sign_in.emit_clicked();
            }
        }
    });
    ui.sign_in.connect_clicked({
        let ui = ui.clone();
        move |_| {
            let (address, code) = (
                ui.email.text().trim().to_owned(),
                ui.code.text().trim().to_owned(),
            );
            ui.act(move |client| client.sync_finish_sign_in(&address, &code));
        }
    });
    ui.sync_now.connect_clicked({
        let ui = ui.clone();
        move |_| {
            ui.account_state.set_text("SYNCING…");
            ui.act(|client| client.sync_now());
        }
    });
    sign_out.connect_clicked({
        let ui = ui.clone();
        move |_| {
            ui.code.set_text("");
            ui.code.set_visible(false);
            ui.sign_in.set_visible(false);
            ui.send.set_label("Send code");
            ui.act(|client| client.sync_sign_out());
        }
    });
    delete.connect_clicked({
        let ui = ui.clone();
        let popover = popover.clone();
        move |_| {
            popover.popdown();
            let dialog = adw::AlertDialog::new(
                Some("Delete your account?"),
                Some(
                    "This erases your synced profiles from the server and signs out every \
                     device. Profiles on your devices stay.",
                ),
            );
            dialog.add_response("cancel", "Cancel");
            dialog.add_response("delete", "Delete account");
            dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
            dialog.set_default_response(Some("cancel"));
            let window = ui.window.clone();
            let ui = ui.clone();
            dialog.connect_response(None, move |_, response| {
                if response == "delete" {
                    ui.act(|client| client.sync_delete_account());
                }
            });
            dialog.present(Some(&window));
        }
    });
    change_server.connect_clicked({
        let ui = ui.clone();
        let popover = popover.clone();
        move |_| {
            popover.popdown();
            let entry = gtk::Entry::new();
            let current = ui.server.text().trim_start_matches("SERVER").trim().to_owned();
            entry.set_text(&if current.starts_with("http") { current } else { format!("https://{current}") });
            let dialog = adw::AlertDialog::new(
                Some("Sync server"),
                Some("Use your own server (sync-server/ in the MassiveEQ sources). Changing it signs out."),
            );
            dialog.set_extra_child(Some(&entry));
            dialog.add_response("cancel", "Cancel");
            dialog.add_response("save", "Use server");
            dialog.set_default_response(Some("save"));
            let window = ui.window.clone();
            let ui = ui.clone();
            dialog.connect_response(None, move |_, response| {
                if response == "save" {
                    let server = entry.text().trim().to_owned();
                    ui.act(move |client| client.sync_set_server(&server));
                }
            });
            dialog.present(Some(&window));
        }
    });
    // Opening the editor is when other devices' edits matter: catch up if the
    // last sync is more than a few minutes old.
    background(
        {
            let client = ui.client.clone();
            move || {
                let status = client.sync_status().map_err(|e| e.to_string())?;
                let stale = ago_ms(status["last_sync"].as_u64().unwrap_or(0)) > 5 * 60_000;
                if status["signed_in"].as_bool() == Some(true) && stale {
                    client.sync_now().map_err(|e| e.to_string())?;
                }
                Ok(())
            }
        },
        |_| {},
    );
    menu
}

fn ago_ms(at: u64) -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    now.saturating_sub(at)
}
