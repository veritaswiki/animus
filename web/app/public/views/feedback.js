import { t } from "../i18n/index.js";
import { $ } from "../store.js";

export async function copyTextWithFallback(text, sourceEl = null) {
const value = String(text || "");
if (!value) return "empty";
try {
if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
await navigator.clipboard.writeText(value);
return "copied";
}
} catch {}
try {
if (sourceEl && typeof window !== "undefined" && window.getSelection && document.createRange) {
const range = document.createRange();
range.selectNodeContents(sourceEl);
const selection = window.getSelection();
selection?.removeAllRanges();
selection?.addRange(range);
}
if (typeof document.execCommand === "function" && document.execCommand("copy")) return "copied";
} catch {}
return "selected";
}

export function hideAppBanner() {
const banner = $("app-banner");
if (!banner) return;
banner.textContent = "";
banner.classList?.add("hidden");
banner.classList?.remove("banner-error", "banner-warn");
}

export function showAppBanner({ severity = "error", title, detail, onRetry, onOpenDemo, onSubmitToken }) {
const banner = $("app-banner");
if (!banner) return;
banner.textContent = "";
banner.classList?.remove("hidden", "banner-error", "banner-warn");
banner.classList?.add(severity === "warn" ? "banner-warn" : "banner-error");
const copy = document.createElement("div");
copy.className = "app-banner-copy";
const strong = document.createElement("strong");
strong.textContent = title || t("banner.netErrorTitle");
const msg = document.createElement("span");
msg.textContent = detail || "";
copy.append(strong, msg);
const actions = document.createElement("div");
actions.className = "app-banner-actions";
const mkBtn = (cls, label, fn) => {
const b = document.createElement("button");
b.type = "button";
b.className = cls;
b.textContent = label;
b.addEventListener("click", fn);
return b;
};
if (onSubmitToken) {
const inp = document.createElement("input");
inp.type = "password";
inp.className = "input";
inp.autocomplete = "off";
inp.placeholder = t("banner.tokenPlaceholder");
inp.setAttribute("aria-label", t("banner.tokenAria"));
const submit = () => { const v = inp.value.trim(); if (v) onSubmitToken(v); };
inp.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); submit(); } });
actions.append(inp, mkBtn("btn btn-primary btn-sm", t("banner.tokenSubmit"), submit));
}
if (onRetry) actions.appendChild(mkBtn("btn btn-sm", t("banner.retry"), () => onRetry()));
if (onOpenDemo) actions.appendChild(mkBtn("btn btn-primary btn-sm", t("banner.openDemo"), () => onOpenDemo()));
const dismissBtn = mkBtn("btn btn-ghost btn-sm", t("banner.dismiss"), () => hideAppBanner());
dismissBtn.setAttribute("aria-label", t("banner.dismissAria"));
actions.appendChild(dismissBtn);
banner.append(copy, actions);
}
