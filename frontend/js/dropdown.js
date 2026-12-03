import { $ } from "./state.js";

export function closeAllDropdowns(exceptId = null) {
  document.querySelectorAll(".ink-dropdown").forEach((dd) => {
    if (dd.id !== exceptId) {
      dd.classList.remove("open");
      dd.querySelector(".dd-menu")?.classList.add("hidden");
    }
  });
}

export function setupDropdown(id, onChange) {
  const dd = $(id);
  if (!dd) return;
  const trigger = dd.querySelector(".dd-trigger");
  const menu = dd.querySelector(".dd-menu");

  trigger.addEventListener("click", (e) => {
    e.stopPropagation();
    if (dd.classList.contains("disabled")) return;
    const willOpen = !dd.classList.contains("open");
    closeAllDropdowns(id);
    dd.classList.toggle("open", willOpen);
    menu.classList.toggle("hidden", !willOpen);
  });

  menu.addEventListener("click", (e) => {
    const opt = e.target.closest(".dd-option");
    if (!opt) return;
    const val = opt.dataset.val;
    setDropdownValue(id, val, opt.textContent);
    closeAllDropdowns();
    if (onChange) onChange(val);
  });
}

export function setDropdownOptions(id, items, preferredVal) {
  const dd = $(id);
  if (!dd) return;
  const menu = dd.querySelector(".dd-menu");
  menu.innerHTML = items
    .map(
      (it) =>
        `<div class="dd-option" data-val="${it.value}">${it.label}</div>`
    )
    .join("");
  const chosen =
    items.find((it) => it.value === preferredVal) || items[0] || { value: "", label: "无可用项" };
  setDropdownValue(id, chosen.value, chosen.label);
}

export function setDropdownValue(id, val, labelOverride) {
  const dd = $(id);
  if (!dd) return;
  dd.dataset.value = val;
  const menu = dd.querySelector(".dd-menu");
  let matchedLabel = labelOverride;
  menu.querySelectorAll(".dd-option").forEach((opt) => {
    const isSel = opt.dataset.val === String(val);
    opt.classList.toggle("selected", isSel);
    if (isSel && !matchedLabel) matchedLabel = opt.textContent;
  });
  dd.querySelector(".dd-label").textContent = matchedLabel || String(val);
}

export function getDropdownValue(id) {
  return $(id)?.dataset.value || "";
}

export function setDropdownDisabled(id, disabled) {
  const dd = $(id);
  if (!dd) return;
  dd.classList.toggle("disabled", disabled);
  if (disabled) {
    dd.classList.remove("open");
    dd.querySelector(".dd-menu")?.classList.add("hidden");
  }
}

/* -------- Settings Drawer & Summary Sync -------- */
