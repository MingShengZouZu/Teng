import {
  $,
  DEFAULT_PREFS,
  appWindow,
  dialog,
  fmtTime,
  invoke,
  listen,
  savePrefs,
  showToast,
  state,
} from "./state.js";
import { startInkWaveLoop, triggerDoneStamp } from "./wave.js";
import {
  closeAllDropdowns,
  getDropdownValue,
  setDropdownDisabled,
  setDropdownOptions,
  setDropdownValue,
  setupDropdown,
} from "./dropdown.js";
import { closeDrawer, openDrawer, syncSettingsUi } from "./settings.js";
import {
  closeHealthModal,
  openHealthModal,
  playerChecklist,
  runAudioHealthCheck,
  saveChecklist,
  syncChecklistUi,
} from "./health.js";
import {
  ONBOARD_KEY,
  closeGuideModal,
  getGuideStep,
  openGuideModal,
  renderGuideStep,
} from "./onboarding.js";
import { renderHistory } from "./history.js";

function renderSmtc(smtc) {
  const pill = $("playStatusPill");
  const src = $("appSourceText");
  const title = $("trackTitle");
  const meta = $("trackMeta");
  const img = $("coverImg");
  const ph = $("coverPlaceholder");
  const badge = $("coverBadge");

  const stage = $("stageCard");
  if (!smtc || !smtc.title) {
    state.lastSmtcTitle = "";
    if (stage) stage.classList.remove("is-playing");
    if (!state.isRecording) {
      pill.textContent = "待命";
      pill.className = "status-pill idle";
    }
    src.textContent = "未检测到活跃播放器";
    title.textContent = "等待音频播放...";
    meta.textContent = "打开任意桌面音频应用播放即可自动识别";
    img.classList.add("hidden");
    ph.classList.remove("hidden");
    badge.classList.add("hidden");
    $("progressFill").style.width = "0%";
    $("timePos").textContent = "00:00";
    $("timeDur").textContent = "00:00";
    return;
  }

  state.lastSmtcTitle = smtc.title;
  if (stage) {
    stage.classList.toggle("is-playing", smtc.playback_status === "Playing" && !state.isRecording);
  }

  if (state.isRecording) {
    pill.textContent = "誊录中";
    pill.className = "status-pill recording";
  } else if (smtc.playback_status === "Playing") {
    pill.textContent = "播放中";
    pill.className = "status-pill playing";
  } else {
    pill.textContent = smtc.playback_status === "Paused" ? "已暂停" : smtc.playback_status;
    pill.className = "status-pill idle";
  }

  src.textContent = smtc.app_id || "系统媒体会话";
  title.textContent = smtc.title;
  meta.textContent = [smtc.artist, smtc.album].filter(Boolean).join(" · ") || "未知艺术家";

  if (smtc.cover_data_url) {
    if (img.src !== smtc.cover_data_url) img.src = smtc.cover_data_url;
    img.classList.remove("hidden");
    ph.classList.add("hidden");
    if (smtc.cover_source) {
      badge.textContent = smtc.cover_source.includes("local-cache") ? "本地原图" : "SMTC";
      badge.classList.remove("hidden");
    }
  } else {
    img.classList.add("hidden");
    ph.classList.remove("hidden");
    badge.classList.add("hidden");
  }

  const pos = smtc.position_secs ?? 0;
  const dur = smtc.duration_secs ?? 0;
  $("timePos").textContent = fmtTime(pos);
  $("timeDur").textContent = fmtTime(dur);
  const pct = dur > 0 ? Math.min(100, (pos / dur) * 100) : 0;
  $("progressFill").style.width = `${pct.toFixed(1)}%`;
}

function setRecordingUi(active) {
  state.isRecording = active;
  const btn = $("btnRecord");
  const txt = $("btnRecordText");
  const stage = $("stageCard");
  setDropdownDisabled("ddProcess", active);
  setDropdownDisabled("ddMode", active);
  setDropdownDisabled("ddBits", active);

  if (stage) {
    stage.classList.toggle("is-recording", active);
    if (active) stage.classList.remove("is-playing");
  }

  if (active) {
    btn.classList.add("recording");
    txt.textContent = "停止并封包";
  } else {
    btn.classList.remove("recording");
    txt.textContent = "开始誊录";
    state.targetWaveAmp = 0.0;
    $("meterPhase").textContent = "就绪";
    $("meterStats").textContent = "-∞ dBFS · 00:00";
  }
}


async function refreshProbe() {
  try {
    const selected = getDropdownValue("ddProcess") || null;
    const data = await invoke("probe_state", { processHint: selected });

    const badgeEl = $("sysAudioBadge");
    if (data.system_audio) {
      const f = data.system_audio;
      const srK = (f.sample_rate / 1000).toFixed(f.sample_rate % 1000 === 0 ? 0 : 1);
      const isLow = f.sample_rate < 48000 || f.bits_per_sample < 24;
      const isHiRes = f.sample_rate >= 96000 && f.bits_per_sample >= 24;
      badgeEl.classList.toggle("warn", isLow);
      badgeEl.classList.toggle("hires", isHiRes);
      if (isLow) {
        $("sysAudioText").textContent = `${srK} kHz / ${f.bits_per_sample}-bit · 低规格`;
        badgeEl.title =
          "当前 Windows 共享输出低于 48kHz/24-bit（可能切换了蓝牙或低规格设备），建议在系统声音设置中调高格式";
      } else if (isHiRes) {
        $("sysAudioText").textContent = `${srK} kHz / ${f.bits_per_sample}-bit · Hi-Res`;
        badgeEl.title = "Hi-Res 高解析直通就绪";
      } else {
        $("sysAudioText").textContent = `${srK} kHz / ${f.bits_per_sample}-bit`;
        badgeEl.title = "当前 Windows 共享模式输出格式";
      }
    } else {
      badgeEl.classList.remove("warn", "hires");
      $("sysAudioText").textContent = "音频设备未知";
    }

    const uniqueNames = [...new Set((data.processes || []).map((p) => p.name))];
    const items =
      uniqueNames.length === 0
        ? [{ value: "", label: "未检测到活跃桌面应用（点击刷新）" }]
        : uniqueNames.map((n) => ({ value: n, label: n }));
    setDropdownOptions("ddProcess", items, selected);

    if (!$("outDirInput").value && data.default_out_dir) {
      $("outDirInput").value = data.default_out_dir;
    }

    renderSmtc(data.smtc);
    setRecordingUi(Boolean(data.recording));
  } catch (e) {
    showToast(`探测失败: ${e}`);
  }
}

let isPolling = false;
async function pollNowPlaying() {
  if (isPolling) return;
  isPolling = true;
  try {
    const hint = getDropdownValue("ddProcess") || null;
    const smtc = await invoke("poll_now_playing", { processHint: hint });
    renderSmtc(smtc);
  } catch (_) {
  } finally {
    isPolling = false;
  }
}

async function init() {
  // Custom dropdown wiring
  setupDropdown("ddProcess");
  setupDropdown("ddMode");
  setupDropdown("ddBits", (val) => {
    state.prefs.bits = Number(val) === 16 ? 16 : 24;
    savePrefs();
    syncSettingsUi();
  });

  document.addEventListener("click", () => closeAllDropdowns());
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      closeAllDropdowns();
      closeDrawer();
      closeHealthModal();
      closeGuideModal(true);
    }
  });

  // Audio Health Check modal wiring
  $("sysAudioBadge").addEventListener("click", openHealthModal);
  $("btnCloseHealth").addEventListener("click", closeHealthModal);
  $("btnHealthDone").addEventListener("click", closeHealthModal);
  $("healthBackdrop").addEventListener("click", closeHealthModal);
  $("btnRecheckHealth").addEventListener("click", () => {
    runAudioHealthCheck(true);
    showToast("已重新扫描系统音频环境");
  });
  const openSound = async () => {
    try {
      await invoke("open_sound_settings");
    } catch (e) {
      showToast(`打开声音设置失败: ${e}`);
    }
  };
  $("btnOpenSound1").addEventListener("click", openSound);
  $("btnOpenSound2").addEventListener("click", openSound);
  $("gBtnSound1").addEventListener("click", openSound);
  $("gBtnSound2").addEventListener("click", openSound);
  const doFixVol = async () => {
    try {
      const hint = getDropdownValue("ddProcess") || null;
      await invoke("fix_process_volume", { processHint: hint });
      await runAudioHealthCheck(true);
      showToast("已将目标进程系统音量拉满至 100%");
    } catch (e) {
      showToast(`调整音量失败: ${e}`);
    }
  };
  $("btnFixVol").addEventListener("click", doFixVol);
  $("gBtnFixVol").addEventListener("click", doFixVol);
  $("gBtnRecheck").addEventListener("click", () => {
    runAudioHealthCheck(true);
    showToast("已重新扫描系统音频环境");
  });
  [
    ["chkPlayerQuality", "gChkQuality", "quality"],
    ["chkPlayerFx", "gChkFx", "fx"],
    ["chkPlayerFade", "gChkFade", "fade"],
    ["chkPlayerVol", "gChkVol", "vol"],
  ].forEach(([id1, id2, key]) => {
    const onToggle = (e) => {
      playerChecklist[key] = e.target.checked;
      saveChecklist(playerChecklist);
      syncChecklistUi();
    };
    $(id1).addEventListener("change", onToggle);
    $(id2).addEventListener("change", onToggle);
  });
  syncChecklistUi();

  // Onboarding guide wizard wiring
  $("btnReplayGuide").addEventListener("click", openGuideModal);
  $("btnSkipGuide").addEventListener("click", () => closeGuideModal(true));
  $("guideBackdrop").addEventListener("click", () => closeGuideModal(true));
  $("btnGuidePrev").addEventListener("click", () => renderGuideStep(getGuideStep() - 1));
  $("btnGuideNext").addEventListener("click", () => {
    if (getGuideStep() < 2) renderGuideStep(getGuideStep() + 1);
    else closeGuideModal(true);
  });
  document.querySelectorAll(".g-step").forEach((el) => {
    el.addEventListener("click", () => renderGuideStep(Number(el.dataset.gstep)));
  });

  // Frameless window controls (Apple orb shape + ink-wash palette)
  $("btnWinMin").addEventListener("click", () => appWindow.minimize());
  $("btnWinClose").addEventListener("click", () => appWindow.close());

  // Settings drawer triggers & switches
  $("btnOpenSettings").addEventListener("click", openDrawer);
  $("btnSummaryPill").addEventListener("click", openDrawer);
  $("btnCloseSettings").addEventListener("click", closeDrawer);
  $("drawerBackdrop").addEventListener("click", closeDrawer);

  $("swKeepWav").addEventListener("click", () => {
    state.prefs.keepWav = !state.prefs.keepWav;
    savePrefs();
    syncSettingsUi();
  });
  $("swSendNext").addEventListener("click", () => {
    state.prefs.sendNext = !state.prefs.sendNext;
    savePrefs();
    syncSettingsUi();
  });
  $("inputTargetTitle").addEventListener("input", (e) => {
    state.prefs.targetTitle = e.target.value;
    savePrefs();
    syncSettingsUi();
  });
  $("btnFillCurrentTitle").addEventListener("click", () => {
    if (!state.lastSmtcTitle) {
      showToast("当前未检测到正在播放的音频");
      return;
    }
    const existing = (state.prefs.targetTitle || "")
      .split(/[,，;；]/)
      .map((s) => s.trim())
      .filter(Boolean);
    if (!existing.includes(state.lastSmtcTitle)) {
      existing.push(state.lastSmtcTitle);
    }
    state.prefs.targetTitle = existing.join(", ");
    $("inputTargetTitle").value = state.prefs.targetTitle;
    savePrefs();
    syncSettingsUi();
    showToast(`已加入录制队列：${state.lastSmtcTitle}`);
  });
  $("btnClearTargetTitle").addEventListener("click", () => {
    state.prefs.targetTitle = "";
    $("inputTargetTitle").value = "";
    savePrefs();
    syncSettingsUi();
  });
  $("swLyricsMaster").addEventListener("click", () => {
    state.prefs.lyricsMaster = !state.prefs.lyricsMaster;
    savePrefs();
    syncSettingsUi();
  });
  $("swSaveLrc").addEventListener("click", () => {
    state.prefs.saveLrc = !state.prefs.saveLrc;
    savePrefs();
    syncSettingsUi();
  });
  $("swEmbedLrc").addEventListener("click", () => {
    state.prefs.embedLrc = !state.prefs.embedLrc;
    savePrefs();
    syncSettingsUi();
  });
  $("swMergeTrans").addEventListener("click", () => {
    state.prefs.mergeTrans = !state.prefs.mergeTrans;
    savePrefs();
    syncSettingsUi();
  });
  $("btnResetSettings").addEventListener("click", () => {
    state.prefs = { ...DEFAULT_PREFS };
    savePrefs();
    syncSettingsUi();
    showToast("已恢复默认偏好设置");
  });

  syncSettingsUi();
  await refreshProbe();
  runAudioHealthCheck(true);

  // Auto-show 3-step onboarding guide on first run
  try {
    if (!localStorage.getItem(ONBOARD_KEY)) {
      openGuideModal();
    }
  } catch (_) {}

  $("btnRefresh").addEventListener("click", async () => {
    await refreshProbe();
    await runAudioHealthCheck(true);
    showToast("已刷新进程与系统音频环境");
  });

  $("btnPickDir").addEventListener("click", async () => {
    const picked = await dialog.open({ directory: true, multiple: false });
    if (typeof picked === "string" && picked) {
      $("outDirInput").value = picked;
    }
  });

  $("btnOpenDir").addEventListener("click", () => {
    const dir = $("outDirInput").value;
    if (dir) invoke("open_folder", { path: dir });
  });

  $("btnClearAllHistory").addEventListener("click", () => {
    if (state.historyItems.length === 0) return;
    state.historyItems = [];
    renderHistory();
    showToast("已清空誊写记录（磁盘文件已保留）");
  });

  $("btnRecord").addEventListener("click", async () => {
    if (state.isRecording) {
      await invoke("stop_recording");
      $("meterPhase").textContent = "正在收尾并封包...";
      return;
    }

    const processName = getDropdownValue("ddProcess");
    const outDir = $("outDirInput").value;
    if (!processName) {
      showToast("请先选择目标音频进程");
      return;
    }
    try {
      setRecordingUi(true);
      await invoke("start_recording", {
        req: {
          process_name: processName,
          out_dir: outDir,
          bits: state.prefs.bits,
          save_lrc_file: state.prefs.lyricsMaster && state.prefs.saveLrc,
          embed_lyrics: state.prefs.lyricsMaster && state.prefs.embedLrc,
          merge_translation: state.prefs.lyricsMaster && state.prefs.mergeTrans,
          keep_wav: state.prefs.keepWav,
          continuous: getDropdownValue("ddMode") === "continuous",
          send_next_key: state.prefs.sendNext,
          target_title: (state.prefs.targetTitle || "").trim() || null,
        },
      });
    } catch (e) {
      setRecordingUi(false);
      showToast(`启动失败: ${e}`);
    }
  });

  await listen("teng://meter", (ev) => {
    const m = ev.payload;
    state.targetWaveAmp = Math.min(1.0, Math.pow(Math.max(0, m.peak_linear), 0.45));
    $("meterPhase").textContent = m.phase;
    const dbStr = m.peak_dbfs <= -100 ? "-∞" : m.peak_dbfs.toFixed(1);
    $("meterStats").textContent = `${dbStr} dBFS · ${fmtTime(m.elapsed_secs)}${m.discontinuities > 0 ? ` · ${m.discontinuities}丢包` : ""}`;
  });

  await listen("teng://track_done", (ev) => {
    state.historyItems.unshift(ev.payload);
    renderHistory();
    triggerDoneStamp();
    const lrcTip = ev.payload.lyrics_source ? ` · ${ev.payload.lyrics_source}` : "";
    const v = String(ev.payload.bandwidth_verdict || "");
    if (ev.payload.peak_dbfs != null && ev.payload.peak_dbfs < -6.0 && ev.payload.peak_dbfs > -100) {
      showToast(
        `已完成「${ev.payload.title}」· 峰值偏低 (${ev.payload.peak_dbfs.toFixed(1)} dBFS)，建议检查播放器内音量与音量平衡`
      );
    } else if (v.includes("有损") || v.toLowerCase().includes("lossy") || v.includes("截断")) {
      showToast(
        `已完成「${ev.payload.title}」· 频谱疑似有损，建议检查播放器是否已选无损/母带音质`
      );
    } else {
      showToast(`已完成：${ev.payload.title} (${ev.payload.flac_size_mb.toFixed(1)} MB${lrcTip})`);
    }
  });

  await listen("teng://recording_stopped", () => {
    setRecordingUi(false);
  });

  await listen("teng://status", (ev) => {
    showToast(String(ev.payload));
  });

  await listen("teng://error", (ev) => {
    showToast(String(ev.payload));
  });

  startInkWaveLoop();
  state.pollTimer = setInterval(pollNowPlaying, 1000);
}

init().catch((err) => {
  console.error("[teng init error]", err);
  try {
    showToast(`界面初始化异常：${err?.message || err}`);
  } catch (_) {}
});
