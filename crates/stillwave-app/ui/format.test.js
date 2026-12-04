const test = require("node:test");
const assert = require("node:assert");
const { meterPercent, statLine, banner, headline, defaultMicLabel, callAppHint } = require("./format.js");

const base = { running: true, cable_present: true, install_hint: "Install VB-Cable.", enabled: true, passthrough: false, error: null, last_event: null };

test("meterPercent maps -60..0 dBFS to 0..100", () => {
  assert.strictEqual(meterPercent(0), 0);
  assert.strictEqual(meterPercent(1), 100);
  assert.strictEqual(Math.round(meterPercent(0.1)), 67); // -20 dB
  assert.strictEqual(meterPercent(5), 100);
  assert.strictEqual(meterPercent(NaN), 0);
});

test("statLine formats numbers", () => {
  const s = statLine({ latency_ms: 29.8, cpu_percent: 4.26, underruns: 3 });
  assert.deepStrictEqual(s, { latency: "30 ms", cpu: "4%", underruns: "3" });
});

test("banner priority: error, then missing cable, then passthrough, then event", () => {
  assert.strictEqual(banner(base), null);
  assert.strictEqual(banner({ ...base, error: "x" }).kind, "error");
  const nc = banner({ ...base, cable_present: false });
  assert.strictEqual(nc.kind, "error");
  assert.match(nc.text, /VB-Cable/);
  assert.strictEqual(banner({ ...base, passthrough: true, enabled: false }), null); // user turned it off: not a warning
  assert.strictEqual(banner({ ...base, passthrough: true }).kind, "warn");
  assert.strictEqual(banner({ ...base, last_event: "Microphone disconnected" }).kind, "warn");
});

test("good news from the engine is not shown as a warning", () => {
  assert.strictEqual(banner({ ...base, last_event: "Using microphone: USB Camera" }), null);
  assert.strictEqual(banner({ ...base, last_event: "Noise removal restored" }), null);
});

test("a lost microphone says what to do", () => {
  assert.match(banner({ ...base, last_event: "Microphone disconnected" }).text, /Reconnect it or choose another/);
});

test("headline describes the current state", () => {
  assert.deepStrictEqual([headline(base).state, headline(base).title], ["on", "Noise removal is on"]);
  assert.strictEqual(headline({ ...base, enabled: false }).state, "off");
  assert.strictEqual(headline({ ...base, passthrough: true }).state, "paused");
  assert.strictEqual(headline({ ...base, running: false }).state, "stopped");
});

test("defaultMicLabel names the device behind System default", () => {
  assert.strictEqual(defaultMicLabel("Microphone (USB 2.0 Camera)"), "System default: Microphone (USB 2.0 Camera)");
  assert.strictEqual(defaultMicLabel(null), "System default");
});

test("callAppHint only asks for setup when apps are not already using Stillwave", () => {
  assert.strictEqual(callAppHint({ using_as_default: true }), "Apps set to Default already use Stillwave. Elsewhere, choose");
  assert.strictEqual(callAppHint({ using_as_default: false }), "In Zoom, Meet or Discord, choose this as the mic");
});
