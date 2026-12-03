import { $, fmtTime, invoke, showToast, state } from "./state.js";

export function renderVerdictBadge(verdict) {
  if (!verdict) return "";
  const v = String(verdict);
  const low = v.toLowerCase();
  if (low.includes("hi-res") || v.includes("超高频") || v.includes("24k")) {
    return `<span class="mini-badge seal-hires" title="频谱实测：${v}">Hi-Res</span>`;
  }
  if (v.includes("有损") || low.includes("lossy") || low.includes("mp3") || v.includes("截断")) {
    return `<span class="mini-badge seal-lossy" title="频谱实测：${v}">疑似有损</span>`;
  }
  return `<span class="mini-badge seal-lossless" title="频谱实测：${v}">真无损</span>`;
}


export function renderHistory() {
  const list = $("historyList");
  const clearBtn = $("btnClearAllHistory");
  $("historyCount").textContent = `${state.historyItems.length} 条`;
  if (clearBtn) clearBtn.disabled = state.historyItems.length === 0;

  if (state.historyItems.length === 0) {
    list.innerHTML = `<div class="empty-hint">录制完成后，无损 FLAC 成品与体检结果会显示在这里</div>`;
    return;
  }

  list.innerHTML = state.historyItems
    .map((it, idx) => {
      const okDur = it.duration_ok === true;
      const durBadge =
        it.duration_diff_secs != null
          ? `<span class="mini-badge ${okDur ? "ok" : "warn"}" title="实录时长与官方时长差值">误差 ${it.duration_diff_secs >= 0 ? "+" : ""}${it.duration_diff_secs.toFixed(1)}s</span>`
          : "";
      const dropBadge = `<span class="mini-badge ${it.discontinuities === 0 ? "ok" : "warn"}">${it.discontinuities} 丢包</span>`;
      const verdictBadge = renderVerdictBadge(it.bandwidth_verdict);
      const lrcBadge = it.lyrics_source
        ? `<span class="mini-badge gold">${it.lyrics_source}</span>`
        : "";
      const srK = (it.sample_rate / 1000).toFixed(it.sample_rate % 1000 === 0 ? 0 : 1);
      return `
        <div class="track-item">
          <div class="track-item-top">
            <div class="track-item-title">${it.artist ? it.artist + " - " : ""}${it.title}</div>
            <div class="track-item-actions">
              <button class="ghost-btn ghost-btn-sm play-btn" data-play="${idx}" title="用系统播放器试听成品 FLAC">试听</button>
              <button class="ghost-btn ghost-btn-sm" data-open="${idx}">定位</button>
              <button class="ghost-btn ghost-btn-sm ghost-btn-danger" data-remove="${idx}" title="移除此条记录（不删除磁盘文件）">清除</button>
            </div>
          </div>
          <div class="track-item-bottom">
            <div class="track-item-sub mono">${srK}kHz / ${it.bits}-bit FLAC · ${it.flac_size_mb.toFixed(1)} MB · ${fmtTime(it.duration_secs)} · ${it.cover_source}</div>
            <div class="badges">
              ${verdictBadge}
              ${dropBadge}
              ${durBadge}
              ${lrcBadge}
            </div>
          </div>
        </div>
      `;
    })
    .join("");

  list.querySelectorAll("button[data-play]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const item = state.historyItems[Number(btn.dataset.play)];
      if (!item) return;
      try {
        await invoke("play_file", { path: item.flac_path });
      } catch (e) {
        showToast(`试听失败: ${e}`);
      }
    });
  });

  list.querySelectorAll("button[data-open]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const item = state.historyItems[Number(btn.dataset.open)];
      if (item) invoke("open_folder", { path: item.out_dir });
    });
  });

  list.querySelectorAll("button[data-remove]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const idx = Number(btn.dataset.remove);
      if (Number.isInteger(idx) && idx >= 0 && idx < state.historyItems.length) {
        state.historyItems.splice(idx, 1);
        renderHistory();
      }
    });
  });
}

