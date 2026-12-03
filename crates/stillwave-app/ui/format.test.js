const test = require("node:test");
const assert = require("node:assert");
const { meterPercent, statLine, banner } = require("./format.js");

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
  const base = { running: true, cable_present: true, install_hint: "Install VB-Cable.", enabled: true, passthrough: false, error: null, last_event: null };
  assert.strictEqual(banner(base), null);
  assert.strictEqual(banner({ ...base, error: "x" }).kind, "error");
  const nc = banner({ ...base, cable_present: false });
  assert.strictEqual(nc.kind, "error");
  assert.match(nc.text, /VB-Cable/);
  assert.strictEqual(banner({ ...base, passthrough: true, enabled: false }), null); // user turned it off: not a warning
  assert.strictEqual(banner({ ...base, passthrough: true }).kind, "warn");
  assert.strictEqual(banner({ ...base, last_event: "Microphone disconnected" }).kind, "warn");
});
