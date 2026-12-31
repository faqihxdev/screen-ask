"use strict";
const $ = selector => document.querySelector(selector);
const invoke = window.__TAURI__.core.invoke;
// WebKit can run these scripts before the stylesheets are in, so wait for this before measuring.
const styled = document.readyState === "complete" ? Promise.resolve() :
  new Promise(resolve => window.addEventListener("load",() => resolve(),{once:true}));
$(".close").innerHTML = '<svg><path d="m6 6 12 12M18 6 6 18"/></svg>';
for (const icon of document.querySelectorAll("svg:not(.outline)")) {
  icon.setAttribute("viewBox", "0 0 24 24");
  icon.setAttribute("aria-hidden", "true");
}
document.addEventListener("contextmenu", event => {
  if (!event.target.matches("textarea,input")) event.preventDefault();
});

function copyFeedback(button,read) {
  const label = button.querySelector("span") || button;
  const original = label.textContent;
  let timer;
  button.setAttribute("aria-live","polite");
  button.onclick = async () => {
    const text = read();
    let copied = false;
    try {
      await navigator.clipboard.writeText(text);
      copied = true;
    } catch {
      const field = document.createElement("textarea");
      field.value = text;
      document.body.append(field);
      field.select();
      try { copied = document.execCommand("copy"); }
      catch { copied = false; }
      finally { field.remove(); button.focus(); }
    }
    label.textContent = copied ? "Copied" : "Copy failed";
    clearTimeout(timer);
    timer = setTimeout(() => { label.textContent = original; },1800);
  };
}
