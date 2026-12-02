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
        text: "VB-Cable is not installed. Install it from vb-audio.com/Cable and reboot, then press Check again.",
      };
    }
    if (s.running && s.enabled && s.passthrough) {
      return { kind: "warn", text: "Noise removal is paused: the computer cannot keep up, audio passes through." };
    }
    if (s.last_event) return { kind: "warn", text: s.last_event };
    return null;
  }

  const api = { meterPercent, statLine, banner };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else root.Format = api;
})(typeof window !== "undefined" ? window : globalThis);
