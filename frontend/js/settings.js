import { $, state } from "./state.js";
import { closeAllDropdowns, setDropdownValue } from "./dropdown.js";
import { closeHealthModal } from "./health.js";

export function setSwitchEl(id, val) {
  const el = $(id);
  if (!el) return;
  el.classList.toggle("on", Boolean(val));
  el.setAttribute("aria-checked", String(Boolean(val)));
}

export function syncSettingsUi() {
  setDropdownValue("ddBits", String(state.prefs.bits));
  setSwitchEl("swKeepWav", state.prefs.keepWav);
  setSwitchEl("swSendNext", state.prefs.sendNext);
  if ($("inputTargetTitle") && $("inputTargetTitle").value !== (state.prefs.targetTitle || "")) {
    $("inputTargetTitle").value = state.prefs.targetTitle || "";
  }
  setSwitchEl("swLyricsMaster", state.prefs.lyricsMaster);
  setSwitchEl("swSaveLrc", state.prefs.saveLrc);
  setSwitchEl("swEmbedLrc", state.prefs.embedLrc);
  setSwitchEl("swMergeTrans", state.prefs.mergeTrans);

  $("lyricsSubGroup").classList.toggle("dimmed", !state.prefs.lyricsMaster);
  const noTarget = state.prefs.lyricsMaster && !state.prefs.saveLrc && !state.prefs.embedLrc;
  $("lrcWarn").classList.toggle("hidden", !noTarget);

  const parts = [`${state.prefs.bits}-bit`];
  if (state.prefs.keepWav) parts.push("WAV");
  const target = (state.prefs.targetTitle || "").trim();
  if (target) {
    parts.push(`队列:${target}`);
  } else if (!state.prefs.sendNext) {
    parts.push("手动归零");
  }
  if (state.prefs.lyricsMaster && (state.prefs.saveLrc || state.prefs.embedLrc)) {
    const sub = [];
    if (state.prefs.saveLrc) sub.push("LRC");
    if (state.prefs.embedLrc) sub.push("内嵌");
    if (state.prefs.mergeTrans) sub.push("译");
    parts.push(`歌词(${sub.join("+")})`);
  } else {
    parts.push("歌词关");
  }
  $("summaryText").textContent = parts.join(" · ");
}

const ONBOARD_KEY = "teng_onboarded_v1";


export function openDrawer() {
  closeAllDropdowns();
  closeHealthModal();
  $("drawerBackdrop").classList.add("open");
  $("settingsDrawer").classList.add("open");
}

export function closeDrawer() {
  closeAllDropdowns();
  $("drawerBackdrop").classList.remove("open");
  $("settingsDrawer").classList.remove("open");
}

/* -------- SMTC & Recording UI -------- */
