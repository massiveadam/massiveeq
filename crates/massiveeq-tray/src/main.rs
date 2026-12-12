use anyhow::{Context, Result};
use ksni::{Status, ToolTip, TrayMethods};
use massiveeq_core::{COMPARISON_BYPASS_ID, ComparisonSet, DeviceInfo, ProfileInfo};
use std::collections::HashMap;
use tokio::sync::mpsc::{self, UnboundedSender};
use zbus::{Connection, Proxy};

const DESTINATION: &str = "org.massiveeq.Service1";
const OBJECT_PATH: &str = "/org/massiveeq/Service1";
const INTERFACE: &str = "org.massiveeq.Service1";

#[derive(Debug)]
enum Action {
    Open,
    ToggleGlobalBypass,
    SetDeviceBypass {
        key: String,
        bypassed: bool,
    },
    Assign {
        key: String,
        profile: Option<String>,
    },
    SelectComparison {
        key: String,
        profile: String,
    },
    Refresh,
    Quit,
}

#[derive(Clone, Default)]
struct Snapshot {
    online: bool,
    global_bypass: bool,
    profiles: Vec<ProfileInfo>,
    devices: Vec<DeviceInfo>,
    comparisons: HashMap<String, ComparisonSet>,
    error: Option<String>,
}

struct MassiveEqTray {
    snapshot: Snapshot,
    actions: UnboundedSender<Action>,
}

impl MassiveEqTray {
    fn send(&self, action: Action) {
        let _ = self.actions.send(action);
    }

    fn profile_name(&self, id: &str) -> &str {
        self.snapshot
            .profiles
            .iter()
            .find(|profile| profile.id == id)
            .map_or("Missing profile", |profile| profile.name.as_str())
    }

    /// The connected output desktop audio plays through.
    fn system_output(&self) -> Option<&DeviceInfo> {
        self.snapshot
            .devices
            .iter()
            .find(|device| device.connected && device.is_default)
    }

    /// Profile audible on `device`, or `None` while its EQ is not running.
    fn playing_on(&self, device: &DeviceInfo) -> Option<&str> {
        if self.snapshot.global_bypass {
            return None;
        }
        device
            .playing_profile_id(&self.snapshot.comparisons)
            .map(|id| self.profile_name(id))
    }

    /// What is playing on the system output, for the title and menu header.
    fn state_label(&self) -> String {
        if !self.snapshot.online {
            "Unavailable".into()
        } else if self.snapshot.global_bypass {
            "Engine off".into()
        } else if let Some(profile) = self
            .system_output()
            .and_then(|device| self.playing_on(device))
        {
            profile.to_owned()
        } else if self
            .snapshot
            .devices
            .iter()
            .any(|device| self.playing_on(device).is_some())
        {
            "Active".into()
        } else {
            "Idle".into()
        }
    }

    /// Output name with the profile playing on it, as shown in the menu.
    fn device_label(&self, device: &DeviceInfo) -> String {
        if !device.connected {
            return format!("{} (disconnected)", device.description);
        }
        let mut label = device.description.clone();
        if device.is_default {
            label.push_str(" (system output)");
        }
        match self.playing_on(device) {
            Some(profile) => format!("{label} — {profile}"),
            None => label,
        }
    }

    fn device_menu(&self, device: &DeviceInfo) -> ksni::MenuItem<Self> {
        use ksni::menu::{CheckmarkItem, MenuItem, RadioGroup, RadioItem, SubMenu};

        let key = device.key.as_storage_key();
        let mut profile_ids = Vec::with_capacity(self.snapshot.profiles.len() + 1);
        profile_ids.push(None);
        profile_ids.extend(
            self.snapshot
                .profiles
                .iter()
                .map(|profile| Some(profile.id.clone())),
        );
        let selected = device
            .assigned_profile
            .as_ref()
            .and_then(|assigned| {
                self.snapshot
                    .profiles
                    .iter()
                    .position(|profile| &profile.id == assigned)
            })
            .map_or(0, |index| index + 1);

        let options = std::iter::once(RadioItem {
            label: "Unassigned (leave output unchanged)".into(),
            icon_name: "audio-volume-muted-symbolic".into(),
            ..Default::default()
        })
        .chain(self.snapshot.profiles.iter().map(|profile| RadioItem {
            label: profile.name.clone(),
            enabled: profile.activatable,
            icon_name: "audio-x-generic-symbolic".into(),
            ..Default::default()
        }))
        .collect();

        let assignment_key = key.clone();
        let assignment_ids = profile_ids;
        let bypass_key = key;
        let filters_active = !device.bypassed;
        let mut submenu = vec![
            RadioGroup {
                selected,
                options,
                select: Box::new(move |tray: &mut Self, index| {
                    if let Some(profile) = assignment_ids.get(index).cloned() {
                        tray.send(Action::Assign {
                            key: assignment_key.clone(),
                            profile,
                        });
                    }
                }),
            }
            .into(),
        ];
        if let Some(comparison) = self
            .snapshot
            .comparisons
            .get(&device.key.as_storage_key())
            .filter(|comparison| comparison.enabled)
        {
            let comparison_ids = comparison.profile_ids.clone();
            let comparison_selected = comparison_ids
                .iter()
                .position(|id| id == &comparison.active_profile_id)
                .unwrap_or_default();
            let comparison_options = comparison_ids
                .iter()
                .map(|id| RadioItem {
                    label: if id == COMPARISON_BYPASS_ID {
                        "Off · level matched".into()
                    } else {
                        self.snapshot
                            .profiles
                            .iter()
                            .find(|profile| &profile.id == id)
                            .map(|profile| profile.name.clone())
                            .unwrap_or_else(|| "Missing profile".into())
                    },
                    ..Default::default()
                })
                .collect();
            let comparison_key = device.key.as_storage_key();
            submenu.push(MenuItem::Separator);
            submenu.push(
                SubMenu {
                    label: "Level-matched comparison".into(),
                    icon_name: "media-playlist-shuffle-symbolic".into(),
                    submenu: vec![
                        RadioGroup {
                            selected: comparison_selected,
                            options: comparison_options,
                            select: Box::new(move |tray: &mut Self, index| {
                                if let Some(profile) = comparison_ids.get(index) {
                                    tray.send(Action::SelectComparison {
                                        key: comparison_key.clone(),
                                        profile: profile.clone(),
                                    });
                                }
                            }),
                        }
                        .into(),
                    ],
                    ..Default::default()
                }
                .into(),
            );
        }
        submenu.push(MenuItem::Separator);
        submenu.push(
            CheckmarkItem {
                label: "Filters".into(),
                checked: filters_active,
                activate: Box::new(move |tray: &mut Self| {
                    tray.send(Action::SetDeviceBypass {
                        key: bypass_key.clone(),
                        bypassed: filters_active,
                    });
                }),
                ..Default::default()
            }
            .into(),
        );
        SubMenu {
            label: self.device_label(device),
            icon_name: "audio-headphones-symbolic".into(),
            submenu,
            ..Default::default()
        }
        .into()
    }
}

impl ksni::Tray for MassiveEqTray {
    // A bar click opens quick controls. The editor stays available in the menu.
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "massiveeq-tray".into()
    }

    fn title(&self) -> String {
        format!("MassiveEQ — {}", self.state_label())
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::Hardware
    }

    fn status(&self) -> Status {
        if self.snapshot.online {
            Status::Active
        } else {
            Status::NeedsAttention
        }
    }

    fn icon_name(&self) -> String {
        if !self.snapshot.online {
            "dialog-error-symbolic".into()
        } else if self.snapshot.global_bypass {
            "audio-volume-muted-symbolic".into()
        } else {
            "org.massiveeq.MassiveEQ".into()
        }
    }

    fn attention_icon_name(&self) -> String {
        "dialog-error-symbolic".into()
    }

    fn tool_tip(&self) -> ToolTip {
        let description = if let Some(error) = &self.snapshot.error {
            error.clone()
        } else {
            let active = self
                .snapshot
                .devices
                .iter()
                .filter(|device| device.connected)
                .map(|device| {
                    let key = device.key.as_storage_key();
                    let profile = self
                        .snapshot
                        .comparisons
                        .get(&key)
                        .filter(|comparison| comparison.enabled)
                        .map(|comparison| {
                            if comparison.active_profile_id == COMPARISON_BYPASS_ID {
                                "Comparing: Off".to_owned()
                            } else {
                                let name = self
                                    .snapshot
                                    .profiles
                                    .iter()
                                    .find(|profile| profile.id == comparison.active_profile_id)
                                    .map_or("Missing profile", |profile| profile.name.as_str());
                                format!("Comparing: {name}")
                            }
                        })
                        .unwrap_or_else(|| {
                            device
                                .assigned_profile
                                .as_ref()
                                .and_then(|id| self.snapshot.profiles.iter().find(|p| &p.id == id))
                                .map_or("Unassigned", |profile| profile.name.as_str())
                                .to_owned()
                        });
                    let marker = if device.is_default {
                        "System output: "
                    } else {
                        ""
                    };
                    if device.bypassed {
                        format!(
                            "{marker}{} — Filters off · level matched to {profile}",
                            device.description
                        )
                    } else {
                        format!("{marker}{} — {profile}", device.description)
                    }
                })
                .collect::<Vec<_>>();
            if active.is_empty() {
                "No connected outputs".into()
            } else {
                active.join("\n")
            }
        };
        ToolTip {
            icon_name: self.icon_name(),
            title: self.title(),
            description,
            ..Default::default()
        }
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.send(Action::ToggleGlobalBypass);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};

        let mut menu = vec![
            StandardItem {
                label: format!("MassiveEQ — {}", self.state_label()),
                enabled: false,
                icon_name: self.icon_name(),
                ..Default::default()
            }
            .into(),
        ];

        if self.snapshot.online {
            if self.snapshot.devices.is_empty() {
                menu.push(
                    StandardItem {
                        label: "No playback outputs found".into(),
                        enabled: false,
                        ..Default::default()
                    }
                    .into(),
                );
            } else {
                // System output first, then the other connected outputs.
                let mut devices = self.snapshot.devices.iter().collect::<Vec<_>>();
                devices.sort_by_key(|device| (!device.is_default, !device.connected));
                menu.extend(devices.into_iter().map(|device| self.device_menu(device)));
            }
            menu.push(MenuItem::Separator);
            menu.push(
                CheckmarkItem {
                    label: "Engine enabled".into(),
                    checked: !self.snapshot.global_bypass,
                    activate: Box::new(|tray: &mut Self| {
                        tray.send(Action::ToggleGlobalBypass);
                    }),
                    ..Default::default()
                }
                .into(),
            );
        } else {
            menu.push(
                StandardItem {
                    label: self
                        .snapshot
                        .error
                        .clone()
                        .unwrap_or_else(|| "Audio service is unavailable".into()),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
            menu.push(
                StandardItem {
                    label: "Retry connection".into(),
                    icon_name: "view-refresh-symbolic".into(),
                    activate: Box::new(|tray: &mut Self| tray.send(Action::Refresh)),
                    ..Default::default()
                }
                .into(),
            );
        }

        menu.extend([
            MenuItem::Separator,
            StandardItem {
                label: "Open MassiveEQ".into(),
                icon_name: "org.massiveeq.MassiveEQ".into(),
                activate: Box::new(|tray: &mut Self| tray.send(Action::Open)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit tray icon".into(),
                icon_name: "application-exit-symbolic".into(),
                activate: Box::new(|tray: &mut Self| tray.send(Action::Quit)),
                ..Default::default()
            }
            .into(),
        ]);
        menu
    }
}

struct Client {
    connection: Connection,
}

impl Client {
    async fn connect() -> Result<Self> {
        let connection = Connection::session()
            .await
            .context("could not connect to the user session")?;
        let client = Self { connection };
        client
            .proxy()
            .await?
            .call::<_, _, String>("Ping", &())
            .await?;
        Ok(client)
    }

    async fn proxy(&self) -> Result<Proxy<'_>> {
        Proxy::new(&self.connection, DESTINATION, OBJECT_PATH, INTERFACE)
            .await
            .context("could not connect to MassiveEQ")
    }

    async fn snapshot(&self) -> Result<Snapshot> {
        let profiles: Vec<ProfileInfo> = self.call_json("ListProfiles", &()).await?;
        let devices: Vec<DeviceInfo> = self.call_json("ListDevices", &()).await?;
        let comparisons: HashMap<String, ComparisonSet> =
            self.call_json("ListComparisons", &()).await?;
        let status: serde_json::Value = self.call_json("Status", &()).await?;
        Ok(Snapshot {
            online: true,
            global_bypass: status
                .get("global_bypass")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            profiles,
            devices,
            comparisons,
            error: None,
        })
    }

    async fn assign(&self, key: &str, profile: Option<&str>) -> Result<()> {
        self.proxy()
            .await?
            .call("AssignProfile", &(key, profile.unwrap_or_default()))
            .await
            .context("could not update output assignment")
    }

    async fn set_device_bypass(&self, key: &str, bypassed: bool) -> Result<()> {
        self.proxy()
            .await?
            .call("SetDeviceBypass", &(key, bypassed))
            .await
            .context("could not update output bypass")
    }

    async fn set_global_bypass(&self, bypassed: bool) -> Result<()> {
        self.proxy()
            .await?
            .call("SetGlobalBypass", &(bypassed))
            .await
            .context("could not update global bypass")
    }

    async fn select_comparison(&self, key: &str, profile: &str) -> Result<()> {
        self.proxy()
            .await?
            .call("SelectComparisonProfile", &(key, profile))
            .await
            .context("could not switch comparison profile")
    }

    async fn call_json<
        R: serde::de::DeserializeOwned,
        B: serde::ser::Serialize + zbus::zvariant::DynamicType,
    >(
        &self,
        method: &str,
        body: &B,
    ) -> Result<R> {
        let json: String = self.proxy().await?.call(method, body).await?;
        serde_json::from_str(&json).with_context(|| format!("invalid {method} response"))
    }
}

fn offline_snapshot(error: impl std::fmt::Display) -> Snapshot {
    Snapshot {
        error: Some(error.to_string()),
        ..Default::default()
    }
}

async fn refresh(client: &mut Option<Client>) -> Snapshot {
    if client.is_none() {
        *client = Client::connect().await.ok();
    }
    match client.as_ref() {
        Some(active_client) => match active_client.snapshot().await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                *client = None;
                offline_snapshot(error)
            }
        },
        None => offline_snapshot("MassiveEQ audio service is unavailable"),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let (actions, mut receiver) = mpsc::unbounded_channel();
    let mut client = Client::connect().await.ok();
    let initial = refresh(&mut client).await;
    let tray = MassiveEqTray {
        snapshot: initial,
        actions,
    };
    let handle = tray
        .assume_sni_available(true)
        .spawn()
        .await
        .context("could not register the MassiveEQ tray icon")?;
    let mut poll = tokio::time::interval(std::time::Duration::from_secs(3));

    loop {
        let action = tokio::select! {
            action = receiver.recv() => match action {
                Some(action) => action,
                None => break,
            },
            _ = poll.tick() => {
                // Upgraded under us: become the new version.
                if massiveeq_core::upgrade::executable_replaced() {
                    let error = massiveeq_core::upgrade::exec_new_version();
                    eprintln!("massiveeq-tray: could not start the new version: {error}");
                    std::process::exit(massiveeq_core::upgrade::UPGRADE_RESTART_EXIT);
                }
                Action::Refresh
            }
            _ = tokio::signal::ctrl_c() => break,
        };

        let result = match action {
            Action::Open => {
                launch_editor().await;
                continue;
            }
            Action::ToggleGlobalBypass => {
                if let Some(client) = client.as_ref() {
                    let current = client
                        .snapshot()
                        .await
                        .is_ok_and(|snapshot| snapshot.global_bypass);
                    client.set_global_bypass(!current).await
                } else {
                    Err(anyhow::anyhow!("MassiveEQ audio service is unavailable"))
                }
            }
            Action::SetDeviceBypass { key, bypassed } => {
                if let Some(client) = client.as_ref() {
                    client.set_device_bypass(&key, bypassed).await
                } else {
                    Err(anyhow::anyhow!("MassiveEQ audio service is unavailable"))
                }
            }
            Action::Assign { key, profile } => {
                if let Some(client) = client.as_ref() {
                    client.assign(&key, profile.as_deref()).await
                } else {
                    Err(anyhow::anyhow!("MassiveEQ audio service is unavailable"))
                }
            }
            Action::SelectComparison { key, profile } => {
                if let Some(client) = client.as_ref() {
                    client.select_comparison(&key, &profile).await
                } else {
                    Err(anyhow::anyhow!("MassiveEQ audio service is unavailable"))
                }
            }
            Action::Refresh => Ok(()),
            Action::Quit => break,
        };

        let snapshot = if let Err(error) = result {
            offline_snapshot(error)
        } else {
            refresh(&mut client).await
        };
        let _ = handle
            .update(move |tray: &mut MassiveEqTray| {
                tray.snapshot = snapshot;
                true
            })
            .await;
    }

    Ok(())
}

/// What the editor needs to reach the desktop. The tray can start before the
/// compositor exports these to the user manager, so it would otherwise launch
/// an editor that fails with "Failed to open display".
const SESSION_VARIABLES: &[&str] = &[
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
];

async fn launch_editor() {
    let mut command = tokio::process::Command::new("massiveeq");
    if SESSION_VARIABLES
        .iter()
        .any(|name| std::env::var_os(name).is_none())
    {
        for (name, value) in session_variables(&manager_environment().await) {
            if std::env::var_os(&name).is_none() {
                command.env(name, value);
            }
        }
    }
    if let Err(error) = command.spawn() {
        eprintln!("massiveeq-tray: could not open MassiveEQ: {error}");
    }
}

/// The user manager's current environment, which the session updates after
/// login.
async fn manager_environment() -> Vec<String> {
    let Ok(connection) = Connection::session().await else {
        return Vec::new();
    };
    let Ok(manager) = Proxy::new(
        &connection,
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    )
    .await
    else {
        return Vec::new();
    };
    manager
        .get_property::<Vec<String>>("Environment")
        .await
        .unwrap_or_default()
}

fn session_variables(environment: &[String]) -> Vec<(String, String)> {
    environment
        .iter()
        .filter_map(|entry| entry.split_once('='))
        .filter(|(name, _)| SESSION_VARIABLES.contains(name))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_only_the_display_variables_from_the_manager() {
        let environment = [
            "PATH=/usr/bin".to_owned(),
            "WAYLAND_DISPLAY=wayland-1".to_owned(),
            "DISPLAY=:0".to_owned(),
            "XDG_CURRENT_DESKTOP=Hyprland".to_owned(),
            "MALFORMED".to_owned(),
        ];
        assert_eq!(
            session_variables(&environment),
            [
                ("WAYLAND_DISPLAY".to_owned(), "wayland-1".to_owned()),
                ("DISPLAY".to_owned(), ":0".to_owned()),
                ("XDG_CURRENT_DESKTOP".to_owned(), "Hyprland".to_owned()),
            ]
        );
    }

    #[test]
    fn empty_snapshot_is_unavailable() {
        let (actions, _) = mpsc::unbounded_channel();
        let tray = MassiveEqTray {
            snapshot: Snapshot::default(),
            actions,
        };
        assert_eq!(tray.state_label(), "Unavailable");
    }

    fn output(id: &str, is_default: bool, profile: Option<&str>) -> DeviceInfo {
        DeviceInfo {
            key: massiveeq_core::DeviceKey {
                backend: "alsa".into(),
                stable_id: id.into(),
                route: "playback".into(),
            },
            node_name: id.into(),
            description: id.into(),
            channels: 2,
            connected: true,
            assigned_profile: profile.map(str::to_owned),
            bypassed: false,
            is_default,
        }
    }

    fn tray_with(devices: Vec<DeviceInfo>) -> MassiveEqTray {
        let (actions, _) = mpsc::unbounded_channel();
        MassiveEqTray {
            snapshot: Snapshot {
                online: true,
                profiles: vec![ProfileInfo {
                    sync_base: String::new(),
                    id: "harman".into(),
                    name: "Harman".into(),
                    text: String::new(),
                    manual_trim_db: 0.0,
                    activatable: true,
                    diagnostics: Vec::new(),
                    impulse_layout: None,
                }],
                devices,
                ..Default::default()
            },
            actions,
        }
    }

    #[test]
    fn title_names_the_profile_on_the_system_output() {
        let mut tray = tray_with(vec![
            output("Speakers", false, None),
            output("Buds", true, Some("harman")),
        ]);
        assert_eq!(tray.state_label(), "Harman");
        assert_eq!(
            tray.device_label(&tray.snapshot.devices[1]),
            "Buds (system output) — Harman"
        );
        assert_eq!(tray.device_label(&tray.snapshot.devices[0]), "Speakers");

        tray.snapshot.devices[1].bypassed = true;
        assert_eq!(tray.state_label(), "Idle");
        assert_eq!(
            tray.device_label(&tray.snapshot.devices[1]),
            "Buds (system output)"
        );
        tray.snapshot.global_bypass = true;
        assert_eq!(tray.state_label(), "Engine off");
    }
}
