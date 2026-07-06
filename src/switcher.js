// Switcher overlay: renders the window row, driven entirely by events from
// the Rust backend (the event tap consumes all keys — no DOM key handling).

// Report webview status/errors to the Rust terminal — the webview console
// is invisible when running as a background utility.
function uiLog(msg) {
  try {
    window.__TAURI__.core.invoke("ui_log", { msg });
  } catch (_) {}
}
window.addEventListener("error", (e) => uiLog(`JS error: ${e.message} @ ${e.filename}:${e.lineno}`));
window.addEventListener("unhandledrejection", (e) => uiLog(`unhandled rejection: ${e.reason}`));

if (!window.__TAURI__) {
  document.body.textContent = "__TAURI__ missing (withGlobalTauri?)";
  throw new Error("__TAURI__ global missing");
}
const { listen } = window.__TAURI__.event;

const root = document.getElementById("switcher");

// Thumbnail cache (window id -> data URL). Persists across sessions so
// re-invocations show images instantly; fresh captures overwrite as they
// stream in.
const thumbCache = {};

function makeItem(w, index, selected) {
  const item = document.createElement("div");
  item.className = "item" + (selected ? " selected" : "");
  if (!w.on_screen) item.classList.add("offscreen");
  item.dataset.id = w.id;

  // Mouse: hover moves selection, click switches. The backend stays the
  // source of truth — it emits switcher-select back for the highlight.
  item.addEventListener("mouseenter", () =>
    window.__TAURI__.core.invoke("ui_select", { index })
  );
  item.addEventListener("click", () =>
    window.__TAURI__.core.invoke("ui_commit", { index })
  );

  const thumb = document.createElement("div");
  thumb.className = "thumb";
  const img = document.createElement("img");
  img.className = "shot";
  if (thumbCache[w.id]) img.src = thumbCache[w.id];
  thumb.appendChild(img);

  if (w.icon) {
    const icon = document.createElement("img");
    icon.className = "icon";
    icon.src = w.icon;
    thumb.appendChild(icon);
  }

  if (!w.on_screen) {
    const badge = document.createElement("div");
    badge.className = "badge";
    badge.textContent = "hidden";
    thumb.appendChild(badge);
  }

  const name = document.createElement("div");
  name.className = "name";
  name.textContent = w.app_name;

  const title = document.createElement("div");
  title.className = "title";
  title.textContent = w.title || " ";

  item.append(thumb, name, title);
  return item;
}

function render(payload) {
  root.innerHTML = "";
  const panel = document.createElement("div");
  panel.className = "panel";
  const wins = payload.windows;

  // Flat row of window cards, most recently used first.
  wins.forEach((w, i) => panel.appendChild(makeItem(w, i, i === payload.selected)));

  root.appendChild(panel);
}

function select(index) {
  // .item document order matches the flat (grouped) window order.
  const items = root.querySelectorAll(".item");
  items.forEach((el, i) => el.classList.toggle("selected", i === index));
  items[index]?.scrollIntoView({ inline: "nearest", block: "nearest" });
}

Promise.all([
  listen("switcher-show", (e) => render(e.payload)),
  listen("switcher-select", (e) => select(e.payload)),
  listen("switcher-thumb", (e) => {
    const { id, data_url } = e.payload;
    thumbCache[id] = data_url;
    const img = root.querySelector(`.item[data-id="${id}"] img.shot`);
    if (img) img.src = data_url;
  }),
])
  .then(() => uiLog("ui ready — listeners registered"))
  .catch((err) => uiLog(`listen() failed: ${err}`));
