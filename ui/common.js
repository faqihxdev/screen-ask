"use strict";
const $ = selector => document.querySelector(selector);
const invoke = window.__TAURI__.core.invoke;
$(".close").innerHTML = '<svg><path d="m6 6 12 12M18 6 6 18"/></svg>';
for (const icon of document.querySelectorAll("svg:not(.outline)")) {
  icon.setAttribute("viewBox", "0 0 24 24");
  icon.setAttribute("aria-hidden", "true");
}
document.addEventListener("contextmenu", event => {
  if (!event.target.matches("textarea,input")) event.preventDefault();
});
