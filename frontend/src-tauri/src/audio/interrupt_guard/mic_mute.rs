// Mutes and restores the microphone through CoreAudio. This mutes the
// device for every app (the call app included), which is the point.

use super::mute_state::{MuteOutcome, MuteRecord};

#[cfg(target_os = "macos")]
pub use mac::{mute_input, output_is_loudspeaker, restore};

#[cfg(not(target_os = "macos"))]
pub use other::{mute_input, output_is_loudspeaker, restore};

#[cfg(target_os = "macos")]
mod mac {
    use cidre::{cf, core_audio as ca};
    use log::{info, warn};

    use super::super::detector::is_loudspeaker;
    use super::{MuteOutcome, MuteRecord};

    fn mute_addr() -> ca::PropAddr {
        ca::PropSelector::DEVICE_MUTE.input_addr()
    }

    fn volume_addr() -> ca::PropAddr {
        ca::PropSelector::DEVICE_VOLUME_SCALAR.input_addr()
    }

    /// The device Meetily records from, by name; the default input device
    /// when no device has that name.
    fn find_input_device(name: &str) -> Result<ca::Device, String> {
        let devices =
            ca::System::devices().map_err(|e| format!("Failed to list audio devices: {e:?}"))?;
        for device in devices {
            if device.name().ok().map(|n| n.to_string()).as_deref() == Some(name) {
                return Ok(device);
            }
        }
        warn!("Interrupt guard: no audio device named '{name}', muting the default input");
        ca::System::default_input_device()
            .map_err(|e| format!("No default input device to mute: {e:?}"))
    }

    fn settable(device: &ca::Device, addr: &ca::PropAddr) -> bool {
        device.has_prop(addr) && device.is_prop_settable(addr).unwrap_or(false)
    }

    /// Mute the named input device: its mute switch if it has one, else its
    /// input volume. Leaves a mic the user already muted alone.
    pub fn mute_input(device_name: &str) -> MuteOutcome {
        let device = match find_input_device(device_name) {
            Ok(device) => device,
            Err(e) => return MuteOutcome::Unsupported(e),
        };
        let device_uid = match device.uid() {
            Ok(uid) => uid.to_string(),
            Err(e) => {
                return MuteOutcome::Unsupported(format!(
                    "Can't identify microphone '{device_name}': {e:?}"
                ))
            }
        };

        if settable(&device, &mute_addr()) {
            if device.prop::<u32>(&mute_addr()).unwrap_or(0) == 1 {
                return MuteOutcome::AlreadyMuted;
            }
            return match device.set_prop(&mute_addr(), &1u32) {
                Ok(()) => MuteOutcome::Muted(MuteRecord::MuteProperty { device_uid }),
                Err(e) => MuteOutcome::Unsupported(format!(
                    "Failed to mute microphone '{device_name}': {e:?}"
                )),
            };
        }

        if settable(&device, &volume_addr()) {
            let previous = device.prop::<f32>(&volume_addr()).unwrap_or(1.0);
            if previous <= 0.0 {
                return MuteOutcome::AlreadyMuted;
            }
            return match device.set_prop(&volume_addr(), &0.0f32) {
                Ok(()) => MuteOutcome::Muted(MuteRecord::Volume {
                    device_uid,
                    previous,
                }),
                Err(e) => MuteOutcome::Unsupported(format!(
                    "Failed to turn down microphone '{device_name}': {e:?}"
                )),
            };
        }

        MuteOutcome::Unsupported(format!(
            "Microphone '{device_name}' has no mute or volume control"
        ))
    }

    /// Undo a mute recorded in `record`.
    ///
    /// # Errors
    /// Returns a message naming the device when it can't be found or set.
    pub fn restore(record: &MuteRecord) -> Result<(), String> {
        let uid = match record {
            MuteRecord::MuteProperty { device_uid } | MuteRecord::Volume { device_uid, .. } => {
                device_uid
            }
        };
        let device = ca::Device::with_uid(&cf::String::from_str(uid))
            .map_err(|e| format!("Microphone {uid} not found to unmute: {e:?}"))?;
        let result = match record {
            MuteRecord::MuteProperty { .. } => device.set_prop(&mute_addr(), &0u32),
            MuteRecord::Volume { previous, .. } => device.set_prop(&volume_addr(), previous),
        };
        result.map_err(|e| format!("Failed to unmute microphone {uid}: {e:?}"))?;
        info!("Interrupt guard: microphone {uid} restored");
        Ok(())
    }

    /// Whether the default output plays through a loudspeaker (see
    /// `is_loudspeaker`). False when it can't be told.
    pub fn output_is_loudspeaker() -> bool {
        let Ok(device) = ca::System::default_output_device() else {
            return false;
        };
        let Ok(transport) = device.transport_type() else {
            return false;
        };
        let name = device.name().map(|n| n.to_string()).unwrap_or_default();
        is_loudspeaker(transport.0.to_be_bytes(), &name)
    }
}

#[cfg(not(target_os = "macos"))]
mod other {
    use super::{MuteOutcome, MuteRecord};

    pub fn mute_input(_device_name: &str) -> MuteOutcome {
        MuteOutcome::Unsupported("Muting the microphone is only supported on macOS".to_string())
    }

    pub fn restore(_record: &MuteRecord) -> Result<(), String> {
        Ok(())
    }

    pub fn output_is_loudspeaker() -> bool {
        false
    }
}
