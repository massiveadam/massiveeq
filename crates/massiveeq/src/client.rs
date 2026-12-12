use anyhow::{Context, Result};
use massiveeq_core::{ComparisonSet, DeviceInfo, ProfileAnalysis, ProfileInfo};
use std::collections::HashMap;
use zbus::blocking::{Connection, Proxy};

#[derive(Clone)]
pub struct Client {
    connection: Connection,
}

impl Client {
    pub fn connect() -> Result<Self> {
        let connection = Connection::session().context("could not connect to the user D-Bus")?;
        let client = Self { connection };
        if client.proxy()?.call::<_, _, String>("Ping", &()).is_err() {
            let _ = std::process::Command::new("systemctl")
                .args(["--user", "start", "massiveeq.service"])
                .status();
            std::thread::sleep(std::time::Duration::from_millis(250));
            client
                .proxy()?
                .call::<_, _, String>("Ping", &())
                .context("MassiveEQ service is unavailable")?;
        }
        let _ = std::process::Command::new("systemctl")
            .args(["--user", "enable", "massiveeq.service"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        Ok(client)
    }

    fn proxy(&self) -> Result<Proxy<'_>> {
        Proxy::new(
            &self.connection,
            "org.massiveeq.Service1",
            "/org/massiveeq/Service1",
            "org.massiveeq.Service1",
        )
        .context("could not create service proxy")
    }

    pub fn profiles(&self) -> Result<Vec<ProfileInfo>> {
        // The service sorts too; sorting here keeps an older service in order.
        let mut profiles: Vec<ProfileInfo> = self.call_json("ListProfiles", &())?;
        massiveeq_core::sort_profiles(&mut profiles);
        Ok(profiles)
    }
    pub fn devices(&self) -> Result<Vec<DeviceInfo>> {
        self.call_json("ListDevices", &())
    }
    pub fn comparisons(&self) -> Result<HashMap<String, ComparisonSet>> {
        self.call_json("ListComparisons", &())
    }
    pub fn configure_comparison(
        &self,
        device_key: &str,
        profile_ids: &[String],
    ) -> Result<ComparisonSet> {
        let json =
            serde_json::to_string(profile_ids).context("could not encode comparison bank")?;
        self.call_json("ConfigureComparison", &(device_key, json))
    }
    pub fn select_comparison_profile(&self, device_key: &str, profile_id: &str) -> Result<()> {
        self.proxy()?
            .call("SelectComparisonProfile", &(device_key, profile_id))
            .context("comparison switch failed")
    }
    pub fn delete_comparison(&self, device_key: &str) -> Result<()> {
        self.proxy()?
            .call("DeleteComparison", &(device_key))
            .context("comparison bank removal failed")
    }
    pub fn create(&self, name: &str) -> Result<ProfileInfo> {
        self.call_json("CreateProfile", &(name))
    }
    pub fn import(&self, path: &str) -> Result<ProfileInfo> {
        self.call_json("ImportProfile", &(path))
    }
    pub fn set_convolution(&self, id: &str, path: &str, channel: &str) -> Result<ProfileInfo> {
        self.call_json("SetConvolution", &(id, path, channel))
    }
    pub fn curves(&self, id: &str) -> Result<massiveeq_core::Curves> {
        self.call_json("GetCurves", &(id,))
    }
    /// Save a "measurement" or "target" curve; an empty path removes it.
    pub fn set_curve(&self, id: &str, kind: &str, path: &str) -> Result<massiveeq_core::Curves> {
        self.call_json("SetCurve", &(id, kind, path))
    }
    pub fn set_curve_metadata(
        &self,
        id: &str,
        kind: massiveeq_core::CurveKind,
        metadata: &massiveeq_core::CurveMetadata,
    ) -> Result<massiveeq_core::Curves> {
        let kind = match kind {
            massiveeq_core::CurveKind::Measurement => "measurement",
            massiveeq_core::CurveKind::Target => "target",
        };
        self.call_json(
            "SetCurveMetadata",
            &(id, kind, serde_json::to_string(metadata)?),
        )
    }
    pub fn set_target_adjustment(
        &self,
        id: &str,
        adjustment: massiveeq_core::TargetAdjustment,
    ) -> Result<massiveeq_core::Curves> {
        self.call_json(
            "SetTargetAdjustment",
            &(id, serde_json::to_string(&adjustment)?),
        )
    }
    pub fn set_measurements(
        &self,
        id: &str,
        set: &massiveeq_core::MeasurementSet,
    ) -> Result<massiveeq_core::Curves> {
        self.call_json("SetMeasurements", &(id, serde_json::to_string(set)?))
    }
    pub fn put_if_unchanged(
        &self,
        id: &str,
        name: &str,
        text: &str,
        trim: f64,
        base: &str,
    ) -> Result<ProfileInfo> {
        self.call_json("PutProfileIfUnchanged", &(id, (name, text, trim, base)))
    }

    pub fn put(&self, id: &str, name: &str, text: &str, trim: f64) -> Result<ProfileInfo> {
        self.call_json("PutProfile", &(id, name, text, trim))
    }
    pub fn preview_profile(&self, id: &str, request: &str) -> Result<()> {
        self.proxy()?
            .call("PreviewProfile", &(id, request))
            .context("live audio preview failed")
    }
    pub fn end_preview(&self, id: &str) -> Result<()> {
        self.proxy()?
            .call("EndPreview", &(id,))
            .context("ending live preview failed")
    }
    pub fn delete(&self, id: &str) -> Result<()> {
        self.proxy()?
            .call("DeleteProfile", &(id))
            .context("delete failed")
    }
    pub fn export(&self, id: &str, destination: &str) -> Result<()> {
        let (text, files) = self
            .proxy()?
            .call("ExportProfile", &(id,))
            .context("export failed")?;
        let export = massiveeq_core::storage::ExportedProfile { text, files };
        export
            .write_new(std::path::Path::new(destination))
            .context("export failed")
    }
    pub fn assign(&self, device_key: &str, profile_id: &str) -> Result<()> {
        self.proxy()?
            .call("AssignProfile", &(device_key, profile_id))
            .context("assignment failed")
    }
    pub fn set_device_bypass(&self, device_key: &str, bypassed: bool) -> Result<()> {
        self.proxy()?
            .call("SetDeviceBypass", &(device_key, bypassed))
            .context("bypass failed")
    }
    pub fn set_volume_options(
        &self,
        device_key: &str,
        in_dsp: bool,
        block_jumps: bool,
    ) -> Result<()> {
        self.proxy()?
            .call("SetVolumeOptions", &(device_key, in_dsp, block_jumps))
            .context("could not change the volume settings")
    }
    /// Start or retune the test tone; repeat within five seconds to keep it playing.
    pub fn play_tone(&self, device_key: &str, settings: &serde_json::Value) -> Result<()> {
        self.proxy()?
            .call("PlayTone", &(device_key, settings.to_string()))
            .context("could not play the test tone")
    }
    pub fn stop_tone(&self) -> Result<()> {
        self.proxy()?
            .call("StopTone", &())
            .context("could not stop the test tone")
    }
    pub fn set_global_bypass(&self, bypassed: bool) -> Result<()> {
        self.proxy()?
            .call("SetGlobalBypass", &(bypassed))
            .context("global bypass failed")
    }
    pub fn analyze(&self, id: &str) -> Result<ProfileAnalysis> {
        let sample_rate = self
            .status()
            .ok()
            .and_then(|status| {
                status
                    .pointer("/engine/active/0/sample_rate")
                    .and_then(serde_json::Value::as_u64)
            })
            .and_then(|rate| u32::try_from(rate).ok())
            .unwrap_or(48_000);
        self.call_json("Analyze", &(id, sample_rate))
    }
    // --- account sync (docs/sync.md) ---

    pub fn sync_status(&self) -> Result<serde_json::Value> {
        self.call_json("SyncStatus", &())
    }
    pub fn sync_set_server(&self, server: &str) -> Result<serde_json::Value> {
        self.call_json("SyncSetServer", &(server,))
    }
    pub fn sync_start_sign_in(&self, email: &str) -> Result<()> {
        self.proxy()?
            .call::<_, _, ()>("SyncStartSignIn", &(email,))
            .map_err(dbus_message)
    }
    pub fn sync_finish_sign_in(&self, email: &str, code: &str) -> Result<serde_json::Value> {
        self.call_json("SyncFinishSignIn", &(email, code))
    }
    pub fn sync_now(&self) -> Result<serde_json::Value> {
        self.call_json("SyncNow", &())
    }
    pub fn sync_sign_out(&self) -> Result<serde_json::Value> {
        self.call_json("SyncSignOut", &())
    }
    pub fn sync_delete_account(&self) -> Result<serde_json::Value> {
        self.call_json("SyncDeleteAccount", &())
    }

    pub fn status(&self) -> Result<serde_json::Value> {
        self.call_json("Status", &())
    }

    fn call_json<
        R: serde::de::DeserializeOwned,
        B: serde::ser::Serialize + zbus::zvariant::DynamicType,
    >(
        &self,
        method: &str,
        body: &B,
    ) -> Result<R> {
        let json: String = self.proxy()?.call(method, body).map_err(dbus_message)?;
        serde_json::from_str(&json).with_context(|| format!("invalid {method} response"))
    }
}

/// The service's own message for a failed call ("that code is not right"),
/// without D-Bus decoration, so dialogs can show it as is.
fn dbus_message(error: zbus::Error) -> anyhow::Error {
    match error {
        zbus::Error::MethodError(_, Some(message), _) => anyhow::anyhow!(message),
        zbus::Error::FDO(error) => match *error {
            zbus::fdo::Error::Failed(message) | zbus::fdo::Error::InvalidArgs(message) => {
                anyhow::anyhow!(message)
            }
            other => anyhow::anyhow!(other.to_string()),
        },
        other => anyhow::anyhow!(other.to_string()),
    }
}
