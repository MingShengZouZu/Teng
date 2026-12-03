import { $, invoke } from "./state.js";
import { closeAllDropdowns, getDropdownValue } from "./dropdown.js";
import { closeDrawer } from "./settings.js";

const CHECKLIST_KEY = "teng_player_checklist_v1";

export function loadChecklist() {
  try {
    const raw = localStorage.getItem(CHECKLIST_KEY);
    if (raw) return JSON.parse(raw);
  } catch (_) {}
  return { quality: false, fx: false, fade: false, vol: false };
}

export function saveChecklist(c) {
  try {
    localStorage.setItem(CHECKLIST_KEY, JSON.stringify(c));
  } catch (_) {}
}

export const playerChecklist = loadChecklist();

export function syncChecklistUi() {
  const map = [
    ["chkPlayerQuality", "gChkQuality", "quality"],
    ["chkPlayerFx", "gChkFx", "fx"],
    ["chkPlayerFade", "gChkFade", "fade"],
    ["chkPlayerVol", "gChkVol", "vol"],
  ];
  let done = 0;
  map.forEach(([id1, id2, key]) => {
    const val = Boolean(playerChecklist[key]);
    if ($(id1)) $(id1).checked = val;
    if ($(id2)) $(id2).checked = val;
    if (val) done += 1;
  });
  const prog = $("checklistProgress");
  if (prog) prog.textContent = `${done}/4`;
}

export async function runAudioHealthCheck(updateTopbar = true) {
  const hint = getDropdownValue("ddProcess") || null;
  try {
    const h = await invoke("check_audio_health", { processHint: hint });
    const srK = (h.sample_rate / 1000).toFixed(h.sample_rate % 1000 === 0 ? 0 : 1);
    const fmtOk = h.sample_rate >= 48000 && h.bits_per_sample >= 24;
    const isHiRes = h.sample_rate >= 96000 && h.bits_per_sample >= 24;
    const apoOk = h.sys_fx_disabled === true;
    const volOk =
      h.process_volume == null
        ? true
        : h.process_volume >= 0.99 && h.process_muted !== true;

    // Update both Health Modal and Onboarding Guide Step 1 items
    const fmtText = fmtOk
      ? `${srK} kHz / ${h.bits_per_sample}-bit${isHiRes ? " · Hi-Res 就绪" : " · 达标"}`
      : `${srK} kHz / ${h.bits_per_sample}-bit（偏低，建议调至 48~192 kHz / 24-bit）`;
    ["hDotFmt", "gDotFmt"].forEach((id) => {
      if ($(id)) $(id).className = `h-dot ${fmtOk ? "ok" : "warn"}`;
    });
    ["hDescFmt", "gDescFmt"].forEach((id) => {
      if ($(id)) $(id).textContent = fmtText;
    });

    const apoState =
      h.sys_fx_disabled === true ? "ok" : h.sys_fx_disabled === false ? "warn" : "idle";
    const apoText =
      h.sys_fx_disabled === true
        ? "已关闭（无系统 EQ / 空间音效染色）"
        : h.sys_fx_disabled === false
          ? "已开启！请在设备属性中关闭「音频增强」以保无损"
          : "未读取到状态，建议在声音设置中确认已关闭";
    ["hDotApo", "gDotApo"].forEach((id) => {
      if ($(id)) $(id).className = `h-dot ${apoState}`;
    });
    ["hDescApo", "gDescApo"].forEach((id) => {
      if ($(id)) $(id).textContent = apoText;
    });

    let volState = "idle";
    let volText = "未检测到活跃音频会话（播放音频后再测即可）";
    let showFix = false;
    if (h.process_volume != null) {
      const pct = Math.round(h.process_volume * 100);
      const muted = h.process_muted === true;
      if (pct >= 99 && !muted) {
        volState = "ok";
        volText = `${hint || "目标进程"} · 100%（无系统衰减）`;
      } else {
        volState = "warn";
        volText = muted
          ? `${hint || "目标进程"} · 已静音！`
          : `${hint || "目标进程"} · 当前 ${pct}%（会拉低实录动态）`;
        showFix = true;
      }
    }
    ["hDotVol", "gDotVol"].forEach((id) => {
      if ($(id)) $(id).className = `h-dot ${volState}`;
    });
    ["hDescVol", "gDescVol"].forEach((id) => {
      if ($(id)) $(id).textContent = volText;
    });
    ["btnFixVol", "gBtnFixVol"].forEach((id) => {
      if ($(id)) $(id).classList.toggle("hidden", !showFix);
    });

    const hasFlac = h.has_external_flac === true;
    const flacBlocked = !hasFlac && h.sample_rate > 96000;
    const flacState = hasFlac ? "ok" : "warn";
    const flacText = hasFlac
      ? "已就绪 · Xiph 官方 flac.exe（支持最高 192kHz+ / 24-bit 极速编码）"
      : flacBlocked
        ? `当前系统为 ${srK} kHz，超过内置 Rust 编码器 96 kHz 上限！请将 Xiph 官方 flac.exe 放入程序同目录或 PATH（否则录完将自动保存为无损 WAV 兜底）`
        : "未检测到 flac.exe，已自动启用内置 Rust 编码器（≤96 kHz 100% 逐比特无损，编码稍慢、体积略大 5%~15%；若使用 192 kHz 必须放置官方 flac.exe）";
    ["hDotFlac", "gDotFlac"].forEach((id) => {
      if ($(id)) $(id).className = `h-dot ${flacState}`;
    });
    ["hDescFlac", "gDescFlac"].forEach((id) => {
      if ($(id)) $(id).textContent = flacText;
    });
    if ($("flacFallbackNotice")) {
      $("flacFallbackNotice").classList.toggle("hidden", hasFlac);
    }

    if (updateTopbar) {
      const badgeEl = $("sysAudioBadge");
      const anyWarn = !fmtOk || h.sys_fx_disabled === false || !volOk || flacBlocked;
      badgeEl.classList.toggle("warn", anyWarn);
      badgeEl.classList.toggle("hires", !anyWarn && isHiRes);
      if (anyWarn) {
        $("sysAudioText").textContent = `${srK} kHz / ${h.bits_per_sample}-bit · 待体检`;
        badgeEl.title = "检测到系统音频项可优化，点击打开「音质环境体检」";
      } else if (isHiRes) {
        $("sysAudioText").textContent = `${srK} kHz / ${h.bits_per_sample}-bit · Hi-Res`;
        badgeEl.title = "音质环境全绿（点击可查看详情）";
      } else {
        $("sysAudioText").textContent = `${srK} kHz / ${h.bits_per_sample}-bit`;
        badgeEl.title = "音质环境正常（点击可查看详情）";
      }
    }
  } catch (_) {}
}

export function openHealthModal() {
  closeAllDropdowns();
  closeDrawer();
  syncChecklistUi();
  $("healthBackdrop").classList.add("open");
  $("healthModal").classList.add("open");
  runAudioHealthCheck(true);
}

export function closeHealthModal() {
  $("healthBackdrop").classList.remove("open");
  $("healthModal").classList.remove("open");
}
