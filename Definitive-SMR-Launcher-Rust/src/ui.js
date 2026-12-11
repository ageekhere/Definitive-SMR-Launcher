"use strict";
const $ = (id) => document.getElementById(id);
const pending = new Map(),
  history = [];
let appVersion = "";
let requestId = 0,
  popup = "",
  generation = 0,
  busy = false;
let state = {},
  maps = [],
  selected = null,
  available = [],
  languages = {};
let player,
  audioGeneration = 0,
  noticeTimer,
  mapStamp = "",
  serverCounts;
const ratings = new Map();
function node(tag, text, cls) {
  const el = document.createElement(tag);
  if (text !== undefined) el.textContent = text;
  if (cls) el.className = cls;
  return el;
}
function log(message) {
  history.push(new Date().toLocaleTimeString() + "  " + message);
  if (history.length > 1200) history.shift();
  if (popup === "logs") {
    const list = $("content").querySelector(".log");
    if (list) {
      list.textContent = history.join("\n");
      list.scrollTop = list.scrollHeight;
    }
  }
}
function note(message) {
  $("notice").textContent = message;
  $("notice").hidden = false;
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => ($("notice").hidden = true), 5500);
}
function call(op, args = {}) {
  return new Promise((resolve, reject) => {
    const request = ++requestId;
    pending.set(request, { resolve, reject, op });
    window.ipc.postMessage(JSON.stringify({ request, op, args }));
  });
}
window.receive = (msg) => {
  if (msg.event === "busy") {
    note(label("WaitTaskFinish"));
    return;
  }
  if (msg.event === "startupProgress") {
    $("splash").querySelector("span").textContent = msg.message;
    return;
  }
  if (msg.event === "progress") {
    const progress = $("content").querySelector(".progress");
    if (progress) progress.textContent = msg.message;
    return;
  }
  const job = pending.get(msg.request);
  if (!job) return;
  pending.delete(msg.request);
  if (msg.error) {
    log(job.op + ": " + msg.error);
    job.reject(Error(msg.error));
  } else job.resolve(msg.value);
};
const handle =
  (fn) =>
  async (...args) => {
    try {
      await fn(...args);
    } catch (e) {
      note(e.message);
    }
  };
const background = (fn) => fn().catch(() => {});
function button(text, fn, cls) {
  const el = node("button", text, cls);
  el.onclick = handle(fn);
  return el;
}
function options(select, values, value) {
  select.replaceChildren(...values.map((v) => new Option(v, v)));
  if (values.includes(value)) select.value = value;
}
const label = (k) => (state.labels?.[k]?.text || k).trim();
function title() {
  let t = label("gApp_title") + " " + appVersion;
  if (serverCounts)
    t +=
      " (" +
      label("OnlineServers") +
      " " +
      serverCounts[0] +
      " | " +
      label("PlayersInGame") +
      " " +
      serverCounts[1] +
      ")";
  document.title = t;
  window.ipc.postMessage(JSON.stringify({ title: t }));
}
function paintState(s) {
  state = s;
  document.documentElement.lang =
    {
      English: "en",
      French: "fr",
      German: "de",
      Italian: "it",
      Dutch: "nl",
      Spanish: "es",
      Hindi: "hi",
      "Mandarin Chinese": "zh",
    }[s.language] || "en";
  document
    .querySelectorAll("[data-label]")
    .forEach((el) => (el.textContent = label(el.dataset.label)));
  options($("edition"), ["Steam", "Other"], s.edition);
  options($("language"), s.languages, s.language);
  options($("voice"), s.voices.length ? s.voices : ["Install Voice"], s.voice);
  $("voice").disabled = !s.voices.length;
  for (const id of ["difficulty", "editor", "patch"]) $(id).checked = s[id];
  for (const id of ["difficulty", "edition", "patch", "start"])
    $(id).disabled = !s.validGame;
  $("gamePath").textContent = s.game || label("gGameLocation_label");
  $("gamePath").title = s.game;
  const tips = {
    updates: "gUpdate_maps_button",
    edition: "gGameTypeDrop",
    patch: "Custom_exe_button",
    difficulty: "Custom_levels_button",
    editor: "Editor_button",
    path: "gGamepath_button",
    unload: "unload_map",
    language: "languageDrop",
    voice: "languageAudioDrop",
    voiceShop: "downnload_audio_lang",
    start: "Start_button_tip",
  };
  Object.entries(tips).forEach(([id, key]) => ($(id).title = label(key)));
  $("unload").disabled = !selected;
  paintUpdates();
  title();
}
function paintUpdates() {
  $("updates").textContent =
    label("gUpdate_maps_button") +
    (available.length ? " (" + available.length + ")" : "");
  $("updates").disabled = !available.length;
}
async function setting(key, value) {
  try {
    paintState(await call("setting", { key, value }));
    log(key + " = " + value);
  } catch (e) {
    paintState(await call("snapshot"));
    throw e;
  }
}
function openPopup(kind, heading) {
  popup = kind;
  generation++;
  $("content").replaceChildren();
  $("heading").textContent = heading;
  if (!$("modal").open) $("modal").showModal();
  return generation;
}
function stopAudio() {
  audioGeneration++;
  if (player) {
    player.pause();
    player.removeAttribute("src");
    player.load();
    player = null;
  }
  background(() => call("stopSpeech"));
}
function closePopup() {
  if (busy) {
    note(label("WaitTaskFinish"));
    return;
  }
  if (popup === "info") stopAudio();
  generation++;
  popup = "";
  $("modal").close();
}
$("close").onclick = closePopup;
$("modal").oncancel = (e) => {
  e.preventDefault();
  closePopup();
};
const stars = (value) =>
  value == null
    ? ""
    : value < 1
      ? "🛑"
      : "⭐".repeat(Math.min(5, Math.floor(value)));
const score = (m) =>
  ratings.has(m.meta?.url) ? ratings.get(m.meta.url) : m.score;
function repaintSelection() {
  document.querySelectorAll(".card").forEach((el) => {
    el.classList.toggle("selected", el.dataset.id === selected);
    el.firstChild.setAttribute(
      "aria-pressed",
      String(el.dataset.id === selected),
    );
  });
  $("unload").disabled = !selected;
}
let warnedMapEntries = "";
async function warnForeignMapEntries() {
  if (!$("game-lock").hidden || $("modal").open) return;
  const entries = await call("foreignMapEntries");
  const key = entries.join("\n");
  if (!entries.length) { warnedMapEntries = ""; return; }
  if (key === warnedMapEntries || $("modal").open || !$("game-lock").hidden) return;
  warnedMapEntries = key;
  openPopup("map-files", "Extra files can affect map loading");
  const list = node("ul", undefined, "scroll");
  for (const path of entries) list.append(node("li", path));
  $("content").append(
    node("p", "Railroads can load these files or folders alongside the selected map. Move them out of UserMaps or CustomAssets before starting the game."),
    list,
    button("OK", closePopup),
  );
}
async function selectMap(m) {
  await warnForeignMapEntries();
  if ($("modal").open) return;
  selected = await call("activate", { id: m.id });
  repaintSelection();
  log("Loaded " + m.id);
}
let observer,
  ratingQueue = [],
  ratingWorkers = 0;
function fetchRatings() {
  while (ratingWorkers < 3 && ratingQueue.length) {
    const { id, el } = ratingQueue.shift();
    if (!el.isConnected || ratingAttempted.has(id)) continue;
    ratingAttempted.add(id);
    ratingWorkers++;
    call("rating", { id })
      .then((value) => {
        if (value != null) {
          ratings.set(id, value);
          for (const item of document.querySelectorAll(".map-rating[data-discussion]")) {
            if (item.dataset.discussion === id) item.textContent = stars(value);
          }
        }
      })
      .catch(() => {})
      .finally(() => {
        ratingWorkers--;
        fetchRatings();
        if (!ratingWorkers && $("map-sort").value === "rating") paintMaps();
      });
  }
}
const mapTitle = (map) => map.meta?.map_name || map.id.replaceAll("_", " ");
const ratingAttempted = new Set();
function filteredMaps() {
  const query = $("map-search").value.toLowerCase().trim().replaceAll("_", " ");
  const mode = $("map-mode").value;
  const order = $("map-sort").value;
  return maps.filter(m => (!mode || m.playerMode === mode) &&
    (mapTitle(m).toLowerCase().includes(query) ||
     m.id.toLowerCase().replaceAll("_", " ").includes(query)))
    .sort((a, b) => {
      const rank = order === "updated" ? (b.updated ?? 0) - (a.updated ?? 0)
        : order === "rating" ? (score(b) ?? -1) - (score(a) ?? -1) : 0;
      return rank || mapTitle(a).localeCompare(mapTitle(b), undefined, { numeric: true });
    });
}
function paintMaps(next = maps) {
  maps = next;
  const visible = filteredMaps();
  observer?.disconnect();
  ratingQueue = [];
  observer = new IntersectionObserver(
    (items) => {
      for (const item of items)
        if (item.isIntersecting) {
          observer.unobserve(item.target);
          ratingQueue.push({
            id: item.target.dataset.discussion,
            el: item.target,
          });
        }
      fetchRatings();
    },
    { root: document.querySelector("main") },
  );
  const frag = document.createDocumentFragment();
  for (const m of visible) {
    const display = mapTitle(m);
    const card = node("article", undefined, "card");
    card.dataset.id = m.id;
    const imageButton = button("", () => selectMap(m), "map-image");
    imageButton.title = display;
    imageButton.setAttribute("aria-label", "Load " + display);
    const img = node("img");
    img.loading = "lazy";
    img.alt = "";
    img.src = "/map.jpg?id=" + encodeURIComponent(m.id);
    imageButton.append(img);
    const info = button("", () => showInfo(m), "info");
    const unstable = m.meta?.is_stable === "n";
    info.classList.toggle("unstable", unstable);
    info.title = label("MapInformation") + " " + display +
      (unstable ? " " + label("UnstableMap") : "");
    info.setAttribute("aria-label", info.title);
    const footer = node("footer", undefined, "map-footer");
    const heading = node("div", undefined, "map-heading");
    const title = node("h2", display, "map-title");
    title.title = display;
    heading.append(title, info);
    const playerMode = { y: "Multiplayer", n: "Single-player" }[m.playerMode];
    const detail = node("div", undefined, "details");
    if (playerMode) detail.append(node("span", playerMode, "map-mode"));
    const rating = node("b", stars(score(m)), "map-rating");
    detail.append(rating);
    footer.append(heading, detail);
    card.append(imageButton, footer);
    frag.append(card);
    if (m.meta?.url && score(m) == null) {
      rating.dataset.discussion = m.meta.url;
      if ($("map-sort").value === "rating") {
        ratingQueue.push({ id: m.meta.url, el: rating });
      } else {
        observer.observe(rating);
      }
    }
  }
  $("cards").replaceChildren(frag);
  repaintSelection();
  $("empty").hidden = visible.length > 0;
  $("empty").textContent = maps.length ? "No maps match these filters."
    : "No installed maps. Use " + label("gUpdate_maps_button") + " to install a map.";
  fetchRatings();
}
async function showInfo(m) {
  const token = openPopup(
    "info",
    label("MapInformation") +
      " " +
      (m.meta?.map_name || m.id) +
      (m.meta?.is_stable === "n" ? " " + label("UnstableMap") : ""),
  );
  const bar = node("div", undefined, "toolbar");
  const rate = button(
    (stars(score(m)) || "Rating unavailable") + " " + label("rate_map"),
    () => call("open", { kind: "rating", id: m.meta.url }),
  );
  rate.disabled = !m.meta?.url;
  const select = node("select");
  select.setAttribute("aria-label", "Briefing language");
  Object.entries(languages)
    .sort((a, b) => a[1].localeCompare(b[1]))
    .forEach(([code, title]) =>
      select.add(new Option(title + " (" + code + ")", code)),
    );
  select.value = state.translation;
  bar.append(rate, select);
  const body = node("div", "…", "briefing"),
    status = node("div", "", "progress");
  const speak = button(
    "🔊",
    async () => {
      if (speak.dataset.active === "yes") {
        stopAudio();
        reset();
        return;
      }
      const turn = ++audioGeneration;
      speak.dataset.active = "yes";
      speak.textContent = "■";
      status.textContent = label("EncodingWait");
      try {
        const voice = await call("speech", {
          id: m.id,
          text: body.textContent,
        });
        if (turn !== audioGeneration || token !== generation) return;
        player = new Audio(
          "/audio.wav?id=" +
            encodeURIComponent(m.id) +
            "&voice=" +
            encodeURIComponent(voice) +
            "&v=" +
            Date.now(),
        );
        player.onended = reset;
        player.onerror = () => {
          reset();
          note("Could not play the briefing audio.");
        };
        await player.play();
        status.textContent = "";
      } catch (e) {
        if (turn === audioGeneration) {
          reset();
          status.textContent = e.message;
        }
      }
    },
    "audio",
  );
  function reset() {
    speak.dataset.active = "";
    speak.textContent = "🔊";
    status.textContent = "";
  }
  speak.title = "Read or stop mission briefing";
  speak.disabled = true;
  $("content").append(bar, body, speak, status);
  const original = await call("info", { id: m.id });
  if (generation !== token) return;
  let translationRevision = 0;
  const retry = button("Retry translation", () =>
    translate(select.value, false),
  );
  retry.hidden = true;
  bar.append(retry);
  async function translate(code, persist) {
    const revision = ++translationRevision;
    stopAudio();
    reset();
    body.textContent = original;
    speak.disabled = true;
    if (persist) await setting("option5", code);
    retry.hidden = true;
    status.textContent = "Translating…";
    try {
      const text = await call("translate", { text: original, lang: code });
      if (generation === token && revision === translationRevision) {
        body.textContent = text;
        status.textContent = "";
      }
    } catch (e) {
      if (generation === token && revision === translationRevision) {
        status.textContent = e.message;
        retry.hidden = false;
      }
    }
    if (generation === token && revision === translationRevision) {
      speak.disabled = !state.voices.length;
    }
  }
  select.onchange = handle(() => translate(select.value, true));
  await translate(select.value || "en", false);
}
async function mapList(online) {
  available = await call("available", { online });
  paintUpdates();
}
function showUpdates() {
  openPopup("maps", label("gUpdateWindow"));
  const list = node("div", undefined, "scroll"),
    checks = [];
  for (const item of available) {
    const row = node("label", undefined, "row"),
      check = node("input");
    check.type = "checkbox";
    check.value = item.id;
    row.append(
      check,
      document.createTextNode(
        item.id + (item.local ? " — Local" : " — Download"),
      ),
    );
    checks.push(check);
    list.append(row);
  }
  const tools = node("div", undefined, "toolbar"),
    progress = node("div", "", "progress");
  const all = button(label("SelectAll"), () => {
    const on = !checks.every((c) => c.checked);
    checks.forEach((c) => (c.checked = on));
    all.textContent = label(on ? "DeselectAll" : "SelectAll");
  });
  const cancel = button(label("Cancel"), async () => {
    if (busy) await call("cancel");
    else closePopup();
  });
  const install = button(label("InstallMaps"), async () => {
    const ids = checks.filter((c) => c.checked).map((c) => c.value);
    if (!ids.length) return;
    busy = true;
    install.disabled = all.disabled = true;
    checks.forEach((c) => (c.disabled = true));
    try {
      await call("install", { ids });
      log("Installed " + ids.join(", "));
    } finally {
      busy = false;
      paintMaps(await call("maps"));
      await mapList(false);
      if (available.length) showUpdates();
      else closePopup();
    }
  });
  tools.append(all, install, cancel);
  $("content").append(tools, list, progress);
}
async function showVoices() {
  const token = openPopup("voices", label("voice_heading"));
  const content = $("content"),
    progress = node("div", label("loading_voices"), "progress");
  content.append(progress);
  const installed = node("div", undefined, "scroll");
  content.prepend(installed);
  let voices = [];
  async function refreshInstalled() {
    const models = await call("installedVoices");
    installed.hidden = !models.length;
    installed.replaceChildren();
    for (const model of models) {
      const row = node("div", undefined, "row");
      const remove = button("Delete", async () => {
        if (busy) return;
        if (remove.dataset.confirm !== "yes") {
          remove.dataset.confirm = "yes";
          remove.textContent = "Confirm delete";
          return;
        }
        busy = true;
        installed.inert = true;
        try {
          paintState(await call("deleteVoice", { model }));
          const entry = voices.find(v => model === v.id + ".onnx");
          if (entry) { entry.status = "Install"; render(); }
          await refreshInstalled();
          note("Deleted voice " + model);
        } finally {
          busy = false;
          installed.inert = false;
        }
      });
      remove.setAttribute("aria-label", "Delete " + model);
      row.append(node("span", model), remove);
      installed.append(row);
    }
  }
  await refreshInstalled();
  try { voices = await call("voices"); }
  catch (error) { progress.textContent = "Voice catalogue unavailable. " + error.message; return; }
  if (generation !== token) return;
  progress.textContent = "";
  const filter = node("input");
  filter.type = "search";
  filter.placeholder = "Find voice or language";
  filter.setAttribute("aria-label", filter.placeholder);
  const list = node("div", undefined, "scroll");
  content.replaceChildren(installed, filter, list, progress);
  const dates = new Map();
  const waiting = new Set();
  let loading = 0;
  async function dateFor(id, slot) {
    if (dates.has(id)) {
      slot.textContent = dates.get(id);
      return;
    }
    if (waiting.has(id) || loading >= 2) return;
    waiting.add(id);
    loading++;
    try {
      const date = await call("voiceDate", { id });
      const shown = date ? String(date).slice(0, 10) : "";
      dates.set(id, shown);
      slot.textContent = shown;
    } catch (_) {
      dates.set(id, "");
    } finally {
      waiting.delete(id);
      loading--;
      if (token === generation) requestAnimationFrame(updateDates);
    }
  }
  function updateDates() {
    const bounds = list.getBoundingClientRect();
    for (const el of list.children) {
      if (loading >= 2) break;
      const rect = el.getBoundingClientRect();
      if (rect.bottom >= bounds.top && rect.top <= bounds.bottom)
        dateFor(el.dataset.id, el.querySelector("small"));
    }
  }
  function render() {
    list.replaceChildren();
    const q = filter.value.toLowerCase();
    for (const v of voices.filter((v) =>
      (v.id + " " + v.lang).toLowerCase().includes(q),
    )) {
      const row = node("div", undefined, "row");
      row.dataset.id = v.id;
      const install = button(v.status, async () => {
        if (busy) return;
        busy = true;
        list.inert = true;
        progress.textContent = v.id;
        try {
          paintState(await call("installVoice", { id: v.id }));
          v.status = install.textContent = "Installed";
          progress.textContent = v.id + " ✓";
          log("Installed voice " + v.id);
          await refreshInstalled();
        } finally {
          busy = false;
          list.inert = false;
        }
      });
      row.append(node("span", v.id), node("small", ""), install);
      list.append(row);
    }
    requestAnimationFrame(updateDates);
  }
  list.onscroll = updateDates;
  filter.oninput = render;
  render();
}
function wire() {
  for (const [id, key] of Object.entries({
    edition: "gametype",
    language: "option3",
    voice: "option4",
    patch: "enableopenspy",
    difficulty: "customdifficulty",
    editor: "editor",
  })) {
    $(id).onchange = handle(() =>
      setting(
        key,
        $(id).type === "checkbox" ? ($(id).checked ? "1" : "0") : $(id).value,
      ),
    );
  }
  $("path").onclick = handle(async () => paintState(await call("path")));
  $("start").onclick = handle(async () => {
    await warnForeignMapEntries();
    if ($("modal").open) return;
    await call("launch");
    showGameLock(true);
    log("Started the game");
  });
  $("unload").onclick = handle(async () => {
    await call("unload");
    selected = null;
    repaintSelection();
    log("Unloaded map");
  });
  $("updates").onclick = showUpdates;
  $("voiceShop").onclick = handle(showVoices);
  $("about").onclick = () => {
    openPopup("about", label("gApp_title") + " " + appVersion);
    const link = node("a", "Definitive SMR Launcher on GitHub", "about-link");
    link.href = "https://github.com/ageekhere/Definitive-SMR-Launcher";
    link.onclick = handle(async (event) => {
      event.preventDefault();
      await call("open", { kind: "repository" });
    });
    $("content").append(node("p", "Created by ageekhere"), link);
  };
  $("logs").onclick = () => {
    openPopup("logs", label("gLog_button"));
    const box = node("div", history.join("\n"), "log");
    $("content").append(box, button("Check for Launcher Updates", () => {
      closePopup();
      return checkRelease(true);
    }));
    box.scrollTop = box.scrollHeight;
  };
}
async function checkRelease(refresh) {
  const release = await call("release", { refresh });
  if (!release) return;
  if (release.current) { note("You have the latest version."); return; }
  if ($("modal").open) {
    $("modal").addEventListener("close", () => offerRelease(release), { once: true });
  } else {
    offerRelease(release);
  }
}
function offerRelease(release) {
  if (!$("game-lock").hidden) return;
  openPopup("release", "New update " + release.tag);
  const status = node("div", "", "progress");
  const action = button(release.canInstall ? "Update and Restart" : "Download at GitHub", async () => {
    if (!release.canInstall) { await call("open", { kind: "release" }); return; }
    busy = true;
    action.disabled = true;
    status.textContent = "Preparing update…";
    try {
      await call("applyUpdate");
    } catch (error) {
      busy = false;
      action.disabled = false;
      status.textContent = error.message;
    }
  });
  $("content").append(action, status);
}
function showGameLock(running) {
  const overlay = $("game-lock");
  if (overlay.hidden === !running) return;
  if (running && $("modal").open && !busy) closePopup();
  overlay.hidden = !running;
  for (const selector of ["aside", "main"]) document.querySelector(selector).inert = running;
}
async function pollGame() {
  showGameLock(await call("gameRunning"));
}
async function boot() {
  const data = await call("init");
  appVersion = data.version.replace(/\.0$/, "");
  selected = data.selected;
  languages = data.translations;
  wire();
  $("map-search").addEventListener("input", () => paintMaps());
  $("map-sort").addEventListener("change", () => paintMaps());
  $("map-mode").addEventListener("change", () => paintMaps());
  paintState(data.state);
  paintMaps(data.maps);
  await pollGame().catch(error => { log(error.message); showGameLock(true); });
  setInterval(() => background(pollGame), 1500);
  $("splash").hidden = true;
  background(warnForeignMapEntries);
  log("Loaded " + maps.length + " maps");
  mapStamp = JSON.stringify(await call("stamp"));
  await mapList(false);
  background(() => mapList(true));
  setInterval(() => background(() => mapList(true)), 1800000);
  const servers = async () => {
    serverCounts = await call("servers");
    title();
  };
  background(servers);
  setInterval(() => background(servers), 60000);
  background(async () => {
    paintMaps(await call("index"));
  });
  background(() => checkRelease(false));
  let checking = false;
  setInterval(async () => {
    if (checking || busy) return;
    checking = true;
    try {
      const stamp = JSON.stringify(await call("stamp"));
      if (mapStamp !== stamp) {
        paintMaps(await call("maps"));
        await mapList(false);
        mapStamp = stamp;
      }
    } catch (_) {
    } finally {
      checking = false;
    }
  }, 2000);
}
boot().catch((e) => {
  $("splash").querySelector("span").textContent = e.message;
});
