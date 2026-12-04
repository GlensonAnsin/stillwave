const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);
let lastMics = "";
let dragging = false;

function render(s) {
  $("power").checked = s.enabled;
  if (!dragging) {
    $("intensity").value = Math.round(s.intensity * 100);
    $("intensityOut").textContent = Math.round(s.intensity * 100) + "%";
  }
  $("meterIn").style.width = Format.meterPercent(s.input_level) + "%";
  $("meterOut").style.width = Format.meterPercent(s.output_level) + "%";
  const l = Format.statLine(s);
  $("sLat").textContent = l.latency;
  $("sCpu").textContent = l.cpu;
  $("sUnd").textContent = l.underruns;
  const b = Format.banner(s);
  $("banner").hidden = !b;
  if (b) {
    $("banner").className = "banner " + b.kind;
    $("banner").textContent = b.text;
  }
  $("retry").hidden = s.running;
  $("autostart").checked = s.start_with_windows;
  $("buffer").value = String(s.buffer_frames);
  const sel = $("mic");
  if (document.activeElement !== sel) sel.value = s.mic === null ? "" : s.mic;
}

async function fillMics(selected) {
  const mics = await invoke("list_mics");
  const key = JSON.stringify(mics);
  if (key === lastMics) return;
  lastMics = key;
  const sel = $("mic");
  sel.innerHTML = "";
  sel.append(new Option("System default", ""));
  for (const m of mics) sel.append(new Option(m, m));
  sel.value = selected === null ? "" : selected;
}

$("power").onchange = (e) => invoke("set_enabled", { on: e.target.checked }).then(render);
$("intensity").onpointerdown = () => (dragging = true);
$("intensity").onpointerup = () => (dragging = false);
$("intensity").oninput = (e) => {
  $("intensityOut").textContent = e.target.value + "%";
  invoke("set_intensity", { value: e.target.value / 100 });
};
$("mic").onchange = (e) => invoke("set_mic", { name: e.target.value === "" ? null : e.target.value }).then(render);
$("retry").onclick = () => invoke("retry_start").then(render);
$("autostart").onchange = (e) => invoke("set_start_with_windows", { on: e.target.checked }).then(render);
$("buffer").onchange = (e) => invoke("set_buffer_frames", { frames: Number(e.target.value) }).then(render);
let phoneTimer = null;
function renderPhone(p) {
  $("phoneOff").hidden = p.listening;
  $("phoneOn").hidden = !p.listening;
  $("qr").innerHTML = p.qr_svg || "";
  $("phoneUrl").textContent = p.url || "";
  $("phoneState").textContent = p.connected
    ? "Connected: " + p.connected + ". Stillwave is now using it as the microphone." +
      (p.speaker ? " It is also playing this computer's sound." : "")
    : "Waiting for the phone...";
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
  $("phoneDrawer").hidden = false;
  invoke("phone_status").then(renderPhone);
  phoneTimer = setInterval(() => invoke("phone_status").then(renderPhone), 1000);
};
$("phoneClose").onclick = () => {
  $("phoneDrawer").hidden = true;
  clearInterval(phoneTimer);
};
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
      : u.available ? "Version " + u.version + " is available." : "You have the latest version.";
  } catch (e) {
    $("updateState").textContent = "Could not check for updates.";
  }
};
listen("update-available", (ev) => showUpdate(ev.payload));
invoke("check_update").then((u) => { $("version").textContent = u.current; }).catch(() => {});
$("gear").onclick = () => ($("drawer").hidden = false);
$("close").onclick = () => ($("drawer").hidden = true);

listen("status", (ev) => { const l = document.getElementById("miclabel"); if (l && ev.payload.mic_label) l.textContent = ev.payload.mic_label; render(ev.payload); });
invoke("get_status").then(async (s) => {
  await fillMics(s.mic);
  render(s);
});
setInterval(() => invoke("get_status").then((s) => fillMics(s.mic)), 3000);
