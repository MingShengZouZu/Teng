export const { invoke } = window.__TAURI__.core;
export const { listen } = window.__TAURI__.event;
export const dialog = window.__TAURI__.dialog;
export const appWindow = window.__TAURI__.window.getCurrentWindow();

export const $ = (id) => document.getElementById(id);

export const SETTINGS_KEY = "teng_prefs_v3";
export const DEFAULT_PREFS = {
  bits: 24,
  keepWav: false,
  sendNext: true,
  targetTitle: "",
  lyricsMaster: true,
  saveLrc: true,
  embedLrc: true,
  mergeTrans: true,
};

export function loadPrefs() {
  try {
    const raw = localStorage.getItem(SETTINGS_KEY);
    if (!raw) return { ...DEFAULT_PREFS };
    return { ...DEFAULT_PREFS, ...JSON.parse(raw) };
  } catch {
    return { ...DEFAULT_PREFS };
  }
}

export const state = {
  prefs: loadPrefs(),
  isRecording: false,
  historyItems: [],
  pollTimer: null,
  lastSmtcTitle: "",
  targetWaveAmp: 0.0,
};

export function savePrefs() {
  try {
    localStorage.setItem(SETTINGS_KEY, JSON.stringify(state.prefs));
  } catch {}
}

export function fmtTime(sec) {
  if (sec == null || Number.isNaN(sec)) return "--:--";
  const total = Math.max(0, Math.round(sec));
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

export function showToast(msg) {
  const el = $("toast");
  el.textContent = msg;
  el.classList.remove("hidden");
  clearTimeout(showToast._t);
  showToast._t = setTimeout(() => el.classList.add("hidden"), 2600);
}
