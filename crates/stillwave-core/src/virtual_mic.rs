//! Everything platform specific about the virtual microphone that call apps will select.
//!
//! - Windows: VB-Cable. We play into "CABLE Input"; apps pick "CABLE Output".
//! - macOS: BlackHole 2ch. We play into it; apps pick the same device as their microphone.
//! - Linux: a PulseAudio/PipeWire null sink plus a remapped source, created by us at start, no driver needed.

#[cfg(target_os = "windows")]
mod p {
    pub const SINK: &str = "CABLE Input";
    pub const MARKERS: &[&str] = &["vb-audio virtual cable"];
    pub const LABEL: &str = "CABLE Output";
    pub const HINT: &str = "Install VB-Cable (vb-audio.com/Cable) and reboot.";
}

#[cfg(target_os = "macos")]
mod p {
    pub const SINK: &str = "BlackHole 2ch";
    pub const MARKERS: &[&str] = &["blackhole"];
    pub const LABEL: &str = "BlackHole 2ch";
    pub const HINT: &str = "Install BlackHole: run `brew install blackhole-2ch`, then restart your Mac's audio or log out and in.";
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod p {
    pub const SINK: &str = "pulse";
    pub const MARKERS: &[&str] = &["stillwave"];
    pub const LABEL: &str = "Stillwave Mic";
    pub const HINT: &str = "Install PipeWire with its PulseAudio layer (pipewire-pulse) or PulseAudio, and the `pactl` tool.";
}

/// Name fragment of the output device we play the cleaned audio into.
pub fn sink_match() -> &'static str {
    p::SINK
}

/// The microphone name users choose in Zoom, Meet, Discord and so on.
pub fn label() -> &'static str {
    p::LABEL
}

/// Shown when the virtual microphone is missing.
pub fn install_hint() -> &'static str {
    p::HINT
}

/// True for the virtual device's own endpoints. Capturing one would feed our output back into us.
pub fn is_virtual(name: &str) -> bool {
    let n = name.to_lowercase();
    p::MARKERS.iter().any(|m| n.contains(m))
}

pub const LINUX_SINK_NAME: &str = "stillwave_sink";
pub const LINUX_SOURCE_NAME: &str = "stillwave_mic";

/// Make the virtual microphone available. A no-op on Windows and macOS (a driver provides it);
/// on Linux it creates the null sink and a source that apps can pick, and routes our playback to it.
pub fn ensure_ready() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        linux::ensure()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::process::Command;

    fn pactl(args: &[&str]) -> Result<String, String> {
        let out = Command::new("pactl").args(args).output().map_err(|e| format!("pactl not available: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    pub fn has_name(short_list: &str, name: &str) -> bool {
        short_list.lines().any(|l| l.split_whitespace().nth(1) == Some(name))
    }

    pub fn ensure() -> Result<(), String> {
        let sinks = pactl(&["list", "short", "sinks"])?;
        if !has_name(&sinks, LINUX_SINK_NAME) {
            pactl(&[
                "load-module",
                "module-null-sink",
                &format!("sink_name={LINUX_SINK_NAME}"),
                "sink_properties=device.description=Stillwave-Sink",
            ])?;
        }
        let sources = pactl(&["list", "short", "sources"])?;
        if !has_name(&sources, LINUX_SOURCE_NAME) {
            pactl(&[
                "load-module",
                "module-remap-source",
                &format!("master={LINUX_SINK_NAME}.monitor"),
                &format!("source_name={LINUX_SOURCE_NAME}"),
                "source_properties=device.description=Stillwave-Mic",
            ])?;
        }
        // cpal's "pulse" device plays to the default sink unless PULSE_SINK says otherwise.
        std::env::set_var("PULSE_SINK", LINUX_SINK_NAME);
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn parses_short_list() {
            let l = "0\talsa_output.pci\tPipeWire\ts16le 2ch 48000Hz\tSUSPENDED\n7\tstillwave_sink\tmodule-null-sink\ts16le 2ch\tIDLE\n";
            assert!(super::has_name(l, "stillwave_sink"));
            assert!(!super::has_name(l, "stillwave"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_endpoints_are_virtual_and_real_mics_are_not() {
        #[cfg(target_os = "windows")]
        {
            assert!(is_virtual("CABLE Output (VB-Audio Virtual Cable)"));
            assert!(is_virtual("CABLE In 16ch (VB-Audio Virtual Cable)"));
        }
        #[cfg(target_os = "macos")]
        assert!(is_virtual("BlackHole 2ch"));
        #[cfg(target_os = "linux")]
        assert!(is_virtual("stillwave_mic"));
        assert!(!is_virtual("Microphone (C-Media USB Headphone Set  )"));
    }

    #[test]
    fn label_and_hint_are_set() {
        assert!(!label().is_empty() && !install_hint().is_empty() && !sink_match().is_empty());
    }
}
