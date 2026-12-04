(function (root) {
  function meterPercent(level) {
    if (!(level > 0)) return 0;
    const db = 20 * Math.log10(level);
    return Math.max(0, Math.min(100, ((db + 60) / 60) * 100));
  }

  function statLine(s) {
    return {
      latency: Math.round(s.latency_ms) + " ms",
      cpu: Math.round(s.cpu_percent) + "%",
      underruns: String(s.underruns),
    };
  }

  function banner(s) {
    if (s.error) return { kind: "error", text: s.error };
    if (!s.cable_present) {
      return {
        kind: "error",
        text: "The virtual microphone is not installed. " + (s.install_hint || "") + " Then press Check again.",
      };
    }
    if (s.running && s.enabled && s.passthrough) {
      return { kind: "warn", text: "Noise removal is paused: the computer cannot keep up, audio passes through." };
    }
    const e = s.last_event;
    if (!e || e.startsWith("Using microphone") || e === "Noise removal restored") return null;
    if (e === "Microphone disconnected") {
      return { kind: "warn", text: "Microphone disconnected. Reconnect it or choose another one below." };
    }
    return { kind: "warn", text: e };
  }

  function headline(s) {
    if (!s.running) return { state: "stopped", title: "Stillwave isn't running", detail: "Fix the problem above, then check again." };
    if (!s.enabled) return { state: "off", title: "Noise removal is off", detail: "Your mic passes through unchanged." };
    if (s.passthrough) return { state: "paused", title: "Noise removal is paused", detail: "Your mic passes through for now." };
    return { state: "on", title: "Noise removal is on", detail: "Others hear your voice, cleaned up." };
  }

  function defaultMicLabel(name) {
    return name ? "System default: " + name : "System default";
  }

  function callAppHint(s) {
    return s.using_as_default
      ? "Apps set to Default already use Stillwave. Elsewhere, choose"
      : "In Zoom, Meet or Discord, choose this as the mic";
  }

  const api = { meterPercent, statLine, banner, headline, defaultMicLabel, callAppHint };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else root.Format = api;
})(typeof window !== "undefined" ? window : globalThis);
