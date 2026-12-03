import { $ } from "./state.js";
import { closeAllDropdowns } from "./dropdown.js";
import { closeDrawer } from "./settings.js";
import { closeHealthModal, runAudioHealthCheck, syncChecklistUi } from "./health.js";

export const ONBOARD_KEY = "teng_onboarded_v1";
let guideStep = 0;
export function renderGuideStep(step) {
  guideStep = Math.max(0, Math.min(2, step));
  document.querySelectorAll(".g-step").forEach((el) => {
    const idx = Number(el.dataset.gstep);
    el.classList.toggle("active", idx === guideStep);
    el.classList.toggle("done", idx < guideStep);
  });
  document.querySelectorAll(".guide-pane").forEach((el) => {
    el.classList.toggle("active", Number(el.dataset.gpane) === guideStep);
  });
  $("btnGuidePrev").classList.toggle("hidden", guideStep === 0);
  $("btnGuideNext").textContent = guideStep === 2 ? "开始使用" : "下一步";
}

export function openGuideModal() {
  closeAllDropdowns();
  closeDrawer();
  closeHealthModal();
  syncChecklistUi();
  renderGuideStep(0);
  $("guideBackdrop").classList.add("open");
  $("guideModal").classList.add("open");
  runAudioHealthCheck(true);
}

export function closeGuideModal(markDone = true) {
  $("guideBackdrop").classList.remove("open");
  $("guideModal").classList.remove("open");
  if (markDone) {
    try {
      localStorage.setItem(ONBOARD_KEY, "1");
    } catch (_) {}
  }
}


export function getGuideStep() {
  return guideStep;
}
