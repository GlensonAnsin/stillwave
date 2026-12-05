use crate::system_mic::Defaults;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// `None` = follow the Windows default microphone.
    pub mic: Option<String>,
    pub intensity: f32,
    pub start_with_windows: bool,
    /// Output buffer in 10 ms frames ("advanced"); applied at next start.
    pub out_target_frames: usize,
    /// Make the virtual microphone the system default while noise removal is on.
    pub auto_default: bool,
    /// Real defaults to put back; saved so they survive a crash.
    pub previous_defaults: Defaults,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            mic: None,
            intensity: 1.0,
            start_with_windows: false,
            out_target_frames: 2,
            auto_default: true,
            previous_defaults: Defaults::default(),
        }
    }
}

impl Settings {
    pub fn sanitized(mut self) -> Self {
        self.intensity = if self.intensity.is_nan() { 1.0 } else { self.intensity.clamp(0.0, 1.0) };
        self.out_target_frames = self.out_target_frames.clamp(1, 6);
        // A saved virtual-cable mic would capture our own output; fall back to the default.
        if self.mic.as_deref().is_some_and(crate::cpal_io::is_virtual_cable) {
            self.mic = None;
        }
        // A phone only exists while it is connected, so never restore it at start.
        if self.mic.as_deref().is_some_and(crate::phone::is_phone_selection) {
            self.mic = None;
        }
        self
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Settings>(&t).ok())
            .unwrap_or_default()
            .sanitized()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(&tmp, path)
    }
}

/// Post-filter strength for a slider position. The spec ties the slider to both wet/dry mix and
/// post-filter, but the Phase 4 sweep found the post-filter lowers PESQ (2.46 -> 2.39 at 0.02) and
/// adds nothing to DNSMOS/STOI, so the ceiling is 0. Raise it if a future model benefits.
pub const POST_FILTER_MAX: f32 = 0.0;

pub fn post_filter_for(intensity: f32) -> f32 {
    POST_FILTER_MAX * intensity.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("stillwave-{}-{name}", std::process::id()))
    }

    #[test]
    fn missing_file_gives_defaults() {
        assert_eq!(Settings::load(&tmp("missing.json")), Settings::default());
    }

    #[test]
    fn corrupt_file_gives_defaults() {
        let p = tmp("corrupt.json");
        std::fs::write(&p, "{ not json").unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
    }

    #[test]
    fn roundtrip_and_creates_parent_dir() {
        let p = tmp("dir").join("nested").join("s.json");
        let s = Settings { enabled: false, mic: Some("USB Mic".into()), intensity: 0.4, start_with_windows: true, out_target_frames: 3, auto_default: false, ..Default::default() };
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p), s);
        std::fs::remove_dir_all(tmp("dir")).ok();
    }

    #[test]
    fn partial_file_fills_defaults() {
        let p = tmp("partial.json");
        std::fs::write(&p, r#"{"intensity":0.25}"#).unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.intensity, 0.25);
        assert!(s.enabled);
        assert_eq!(s.out_target_frames, 2);
    }

    #[test]
    fn out_of_range_values_are_sanitized() {
        let s = Settings { intensity: 7.0, out_target_frames: 99, ..Default::default() }.sanitized();
        assert_eq!((s.intensity, s.out_target_frames), (1.0, 6));
        let s = Settings { intensity: f32::NAN, out_target_frames: 0, ..Default::default() }.sanitized();
        assert_eq!((s.intensity, s.out_target_frames), (1.0, 1));
    }

    #[test]
    fn saved_phone_mic_is_reset() {
        let s = Settings { mic: Some("Phone: Pixel 7".into()), ..Default::default() }.sanitized();
        assert_eq!(s.mic, None);
    }

    #[test]
    fn saved_virtual_cable_mic_is_reset() {
        let s = Settings { mic: Some(if cfg!(target_os = "windows") { "CABLE Output (VB-Audio Virtual Cable)" } else if cfg!(target_os = "macos") { "BlackHole 2ch" } else { "stillwave_mic" }.into()), ..Default::default() }.sanitized();
        assert_eq!(s.mic, None);
        let s = Settings { mic: Some("Headset Microphone".into()), ..Default::default() }.sanitized();
        assert_eq!(s.mic.as_deref(), Some("Headset Microphone"));
    }

    #[test]
    fn post_filter_follows_intensity() {
        assert_eq!(post_filter_for(0.0), 0.0);
        assert!((post_filter_for(1.0) - POST_FILTER_MAX).abs() < 1e-6);
        assert!((post_filter_for(5.0) - POST_FILTER_MAX).abs() < 1e-6);
    }
}
