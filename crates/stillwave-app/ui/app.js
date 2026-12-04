const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);
const PHONE_PREFIX = "Phone: ";
let lastMics = "";
let dragging = false;
const history = [];

function setText(id, text) {
  const el = $(id);
  if (el.textContent !== text) el.textContent = text;
}

function showIntensity(percent) {
  $("intensityOut").textContent = percent + "%";
  $("intensity").style.setProperty("--fill", percent + "%");
}

function render(s) {
  const head = Format.headline(s);
  $("hero").dataset.state = head.state;
  setText("stateTitle", head.title);
  setText("stateDetail", head.detail);
  $("power").checked = s.running && s.enabled;
  $("power").disabled = !s.running;
  if (!dragging) {
    const percent = Math.round(s.intensity * 100);
    $("intensity").value = percent;
    showIntensity(percent);
  }
  const stats = Format.statLine(s);
  setText("sLat", stats.latency);
  setText("sCpu", stats.cpu);
  setText("sUnd", stats.underruns);
  const b = Format.banner(s);
  $("banner").hidden = !b && s.running;
  if (b) $("banner").className = "banner " + b.kind;
  setText("bannerText", b ? b.text : "");
  $("retry").hidden = s.running;
  if (s.mic_label) setText("miclabel", s.mic_label);
  setText("callHint", Format.callAppHint(s));
  $("autoDefaultGroup").hidden = !s.auto_default_supported;
  $("autoDefault").checked = s.auto_default;
  setText("phoneSummary", s.mic && s.mic.startsWith(PHONE_PREFIX)
    ? "Using " + s.mic.slice(PHONE_PREFIX.length)
    : "Connect over Wi-Fi with a QR code");
  $("autostart").checked = s.start_with_windows;
  if (document.activeElement !== $("buffer")) $("buffer").value = String(s.buffer_frames);
  const sel = $("mic");
  if (document.activeElement !== sel) sel.value = s.mic === null ? "" : s.mic;
}

// Newest levels sit on the right. The grey that stays visible above the teal is the noise being removed.
function drawWave() {
  const canvas = $("wave");
  const { clientWidth: width, clientHeight: height } = canvas;
  const scale = window.devicePixelRatio || 1;
  if (canvas.width !== Math.round(width * scale)) {
    canvas.width = Math.round(width * scale);
    canvas.height = Math.round(height * scale);
  }
  const ctx = canvas.getContext("2d");
  ctx.setTransform(scale, 0, 0, scale, 0, 0);
  ctx.clearRect(0, 0, width, height);
  const css = getComputedStyle(document.documentElement);
  const raw = css.getPropertyValue("--raw");
  const clean = $("hero").dataset.state === "on" ? css.getPropertyValue("--accent") : raw;
  const step = 6;
  const count = Math.floor(width / step);
  history.splice(0, history.length - count);
  for (let i = 0; i < count; i++) {
    const level = history[history.length - count + i] || [0, 0];
    const x = i * step;
    ctx.globalAlpha = 0.25 + 0.75 * (i / count);
    [raw, clean].forEach((color, k) => {
      const h = Math.max(3, (level[k] / 100) * height);
      ctx.fillStyle = color;
      ctx.beginPath();
      ctx.roundRect(x, (height - h) / 2, 4, h, 2);
      ctx.fill();
    });
  }
}

async function fillMics(selected) {
  const [mics, fallback] = await Promise.all([invoke("list_mics"), invoke("default_mic").catch(() => null)]);
  const key = JSON.stringify([mics, fallback]);
  if (key === lastMics) return;
  const sel = $("mic");
  if (lastMics && document.activeElement === sel) return;
  lastMics = key;
  sel.replaceChildren(new Option(Format.defaultMicLabel(fallback), ""), ...mics.map((m) => new Option(m, m)));
  sel.value = selected === null ? "" : selected;
}

$("power").onchange = (e) => invoke("set_enabled", { on: e.target.checked }).then(render);
$("intensity").onpointerdown = () => (dragging = true);
$("intensity").onpointerup = () => (dragging = false);
$("intensity").onpointercancel = () => (dragging = false);
$("intensity").oninput = (e) => {
  showIntensity(Number(e.target.value));
  invoke("set_intensity", { value: e.target.value / 100 });
};
$("mic").onchange = (e) => {
  e.target.blur();
  invoke("set_mic", { name: e.target.value === "" ? null : e.target.value }).then(render);
};
$("retry").onclick = () => invoke("retry_start").then(render);
$("autostart").onchange = (e) => invoke("set_start_with_windows", { on: e.target.checked }).then(render);
$("autoDefault").onchange = (e) => invoke("set_auto_default", { on: e.target.checked }).then(render);
$("buffer").onchange = (e) => invoke("set_buffer_frames", { frames: Number(e.target.value) }).then(render);

let phoneTimer = null;
let lastQr = "";
function renderPhone(p) {
  $("phoneOff").hidden = p.listening;
  $("phoneOn").hidden = !p.listening;
  $("phonePair").hidden = !!p.connected;
  if ((p.qr_svg || "") !== lastQr) {
    lastQr = p.qr_svg || "";
    $("qr").innerHTML = lastQr;
  }
  setText("phoneUrl", p.url || "");
  setText("phoneState", p.connected
    ? "Connected to " + p.connected + ". Stillwave is using it as your microphone" +
      (p.speaker ? " and playing this computer's sound on it." : ".")
    : "Waiting for your phone to connect.");
}
async function phoneAct(cmd) {
  $("phoneError").hidden = true;
  try {
    renderPhone(await invoke(cmd));
  } catch (e) {
    $("phoneError").textContent = "Could not start: " + e;
    $("phoneError").hidden = false;
  }
}
$("phoneBtn").onclick = () => {
  $("phoneDrawer").showModal();
  invoke("phone_status").then(renderPhone);
  phoneTimer = setInterval(() => invoke("phone_status").then(renderPhone), 1000);
};
$("phoneClose").onclick = () => $("phoneDrawer").close();
$("phoneDrawer").onclose = () => clearInterval(phoneTimer);
$("phoneStart").onclick = () => phoneAct("phone_start");
$("phoneStop").onclick = () => phoneAct("phone_stop");

function showUpdate(u) {
  $("update").hidden = !u.available;
  if (u.available) $("updateText").textContent = "Version " + u.version + " is available.";
}
$("updateInstall").onclick = async () => {
  $("updateInstall").disabled = true;
  $("updateText").textContent = "Downloading the update...";
  try {
    await invoke("install_update");
  } catch (e) {
    $("updateText").textContent = "Update failed: " + e;
    $("updateInstall").disabled = false;
  }
};
$("updateCheck").onclick = async () => {
  $("updateState").textContent = "Checking...";
  try {
    const u = await invoke("check_update");
    $("version").textContent = u.current;
    showUpdate(u);
    $("updateState").textContent = !u.supported
      ? "Updates for this install come from your package manager."
      : u.available ? "Version " + u.version + " is available. Press Done to install it." : "You have the latest version.";
  } catch (e) {
    $("updateState").textContent = "Could not check for updates. Check your internet connection.";
  }
};
listen("update-available", (ev) => showUpdate(ev.payload));
invoke("check_update").then((u) => { $("version").textContent = u.current; }).catch(() => {});
$("gear").onclick = () => $("drawer").showModal();
$("close").onclick = () => $("drawer").close();

listen("status", (ev) => {
  const s = ev.payload;
  render(s);
  history.push([Format.meterPercent(s.input_level), Format.meterPercent(s.output_level)]);
  if (!document.hidden) drawWave();
});
invoke("get_status").then(async (s) => {
  await fillMics(s.mic);
  render(s);
  drawWave();
});
setInterval(() => invoke("get_status").then((s) => fillMics(s.mic)), 3000);
