//! Making the virtual microphone the system's default input, so apps use Stillwave without being set up.

use crate::settings::Settings;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Windows keeps a separate default per role: console, multimedia and communications.
pub const ROLES: usize = 3;

/// Device ids per role.
pub type Defaults = [Option<String>; ROLES];

/// Name of the real microphone to capture while the virtual one is the system default.
pub type PreferredMic = Arc<Mutex<Option<String>>>;

pub trait SystemMic: Send {
    fn supported(&self) -> bool;
    fn defaults(&self) -> Defaults;
    /// The virtual microphone that call apps should capture from.
    fn virtual_id(&self) -> Option<String>;
    /// Any real microphone, for when the remembered one has gone.
    fn first_real_id(&self) -> Option<String>;
    fn name(&self, id: &str) -> Option<String>;
    fn set_default(&self, role: usize, id: &str) -> Result<(), String>;
}

/// Records the real defaults that are about to be replaced. Persist `saved` before calling `claim`.
pub fn remember(sys: &dyn SystemMic, saved: &mut Defaults) {
    let Some(cable) = sys.virtual_id() else { return };
    let current = sys.defaults();
    for (slot, id) in saved.iter_mut().zip(&current) {
        if id.as_ref().is_some_and(|id| *id != cable) {
            slot.clone_from(id);
        }
    }
    // A role already on the virtual mic still needs something real to go back to, or apps would
    // hear silence once Stillwave closes.
    let spare = saved.iter().flatten().next().cloned().or_else(|| sys.first_real_id());
    for (slot, id) in saved.iter_mut().zip(&current) {
        if slot.is_none() && id.as_ref() == Some(&cable) {
            slot.clone_from(&spare);
        }
    }
}

/// Makes the virtual microphone the default in every role. True when it is.
pub fn claim(sys: &dyn SystemMic) -> bool {
    let Some(cable) = sys.virtual_id() else { return false };
    let mut all = true;
    for (role, current) in sys.defaults().iter().enumerate() {
        if current.as_deref() != Some(cable.as_str()) {
            all &= sys.set_default(role, &cable).is_ok();
        }
    }
    all
}

/// Puts the remembered microphones back, leaving alone any role the user has since changed.
pub fn release(sys: &dyn SystemMic, saved: &mut Defaults) {
    if saved.iter().all(Option::is_none) {
        return;
    }
    let cable = sys.virtual_id();
    for (role, current) in sys.defaults().into_iter().enumerate() {
        let Some(previous) = saved[role].clone() else { continue };
        let restored = current != cable
            || sys.set_default(role, &previous).is_ok()
            || sys.first_real_id().is_some_and(|id| sys.set_default(role, &id).is_ok());
        if restored {
            saved[role] = None;
        }
    }
}

/// Restores from a settings file without starting the app (used by the uninstaller).
pub fn restore(sys: &dyn SystemMic, settings: &Path) {
    let mut s = Settings::load(settings);
    let before = s.previous_defaults.clone();
    release(sys, &mut s.previous_defaults);
    if s.previous_defaults != before {
        if let Err(e) = s.save(settings) {
            eprintln!("could not save settings: {e}");
        }
    }
}

/// For platforms where Stillwave does not change the default microphone.
pub struct Unsupported;

impl SystemMic for Unsupported {
    fn supported(&self) -> bool {
        false
    }
    fn defaults(&self) -> Defaults {
        Defaults::default()
    }
    fn virtual_id(&self) -> Option<String> {
        None
    }
    fn first_real_id(&self) -> Option<String> {
        None
    }
    fn name(&self, _id: &str) -> Option<String> {
        None
    }
    fn set_default(&self, _role: usize, _id: &str) -> Result<(), String> {
        Err("changing the default microphone is not supported here".into())
    }
}

#[cfg(windows)]
#[path = "system_mic_windows.rs"]
mod windows_impl;

pub fn native() -> Box<dyn SystemMic> {
    #[cfg(windows)]
    {
        Box::new(windows_impl::WindowsMic)
    }
    #[cfg(not(windows))]
    {
        Box::new(Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{FakeSystemMic, CABLE_ID};

    fn all(id: &str) -> Defaults {
        std::array::from_fn(|_| Some(id.to_string()))
    }

    #[test]
    fn claim_takes_every_role_and_release_puts_each_back() {
        let sys = FakeSystemMic::new();
        sys.put(["usb", "usb", "headset"]);
        let mut saved = Defaults::default();
        remember(&sys, &mut saved);
        assert!(claim(&sys));
        assert_eq!(sys.defaults(), all(CABLE_ID));
        release(&sys, &mut saved);
        assert_eq!(sys.ids(), ["usb", "usb", "headset"]);
        assert_eq!(saved, Defaults::default());
    }

    #[test]
    fn remember_never_records_the_virtual_mic() {
        let sys = FakeSystemMic::new();
        sys.put(["usb"; ROLES]);
        let mut saved = Defaults::default();
        remember(&sys, &mut saved);
        claim(&sys);
        remember(&sys, &mut saved);
        assert_eq!(saved, all("usb"));
    }

    #[test]
    fn a_role_already_on_the_virtual_mic_borrows_another_roles_real_one() {
        let sys = FakeSystemMic::new();
        sys.put([CABLE_ID, CABLE_ID, "usb"]);
        let mut saved = Defaults::default();
        remember(&sys, &mut saved);
        assert_eq!(saved, all("usb"));
    }

    #[test]
    fn with_every_role_on_the_virtual_mic_any_real_one_is_remembered() {
        let sys = FakeSystemMic::new();
        sys.put([CABLE_ID; ROLES]);
        let mut saved = Defaults::default();
        remember(&sys, &mut saved);
        assert_eq!(saved, all("headset"));
    }

    #[test]
    fn a_newly_plugged_default_replaces_the_remembered_one() {
        let sys = FakeSystemMic::new();
        sys.put(["usb"; ROLES]);
        let mut saved = Defaults::default();
        remember(&sys, &mut saved);
        claim(&sys);
        sys.put(["headset"; ROLES]);
        remember(&sys, &mut saved);
        claim(&sys);
        release(&sys, &mut saved);
        assert_eq!(sys.ids(), ["headset"; ROLES]);
    }

    #[test]
    fn release_respects_a_choice_the_user_made_meanwhile() {
        let sys = FakeSystemMic::new();
        sys.put(["usb"; ROLES]);
        let mut saved = Defaults::default();
        remember(&sys, &mut saved);
        claim(&sys);
        sys.put(["headset"; ROLES]);
        release(&sys, &mut saved);
        assert_eq!(sys.ids(), ["headset"; ROLES]);
    }

    #[test]
    fn release_uses_another_real_mic_when_the_remembered_one_is_gone() {
        let sys = FakeSystemMic::new();
        sys.put(["usb"; ROLES]);
        let mut saved = Defaults::default();
        remember(&sys, &mut saved);
        claim(&sys);
        sys.unplug("usb");
        release(&sys, &mut saved);
        assert_eq!(sys.ids(), ["headset"; ROLES]);
    }

    #[test]
    fn release_without_anything_remembered_changes_nothing() {
        let sys = FakeSystemMic::new();
        sys.put([CABLE_ID; ROLES]);
        release(&sys, &mut Defaults::default());
        assert_eq!(sys.ids(), [CABLE_ID; ROLES]);
    }

    #[test]
    fn claim_fails_without_a_virtual_mic() {
        let sys = FakeSystemMic::new();
        sys.put(["usb"; ROLES]);
        sys.unplug(CABLE_ID);
        assert!(!claim(&sys));
        assert_eq!(sys.ids(), ["usb"; ROLES]);
    }

    #[test]
    fn restore_works_from_the_settings_file_alone() {
        let path = std::env::temp_dir().join(format!("stillwave-restore-{}.json", std::process::id()));
        Settings { previous_defaults: all("usb"), ..Default::default() }.save(&path).unwrap();
        let sys = FakeSystemMic::new();
        sys.put([CABLE_ID; ROLES]);
        restore(&sys, &path);
        assert_eq!(sys.ids(), ["usb"; ROLES]);
        assert_eq!(Settings::load(&path).previous_defaults, Defaults::default());
        std::fs::remove_file(&path).ok();
    }
}
