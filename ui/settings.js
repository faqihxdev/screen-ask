"use strict";
const PROMPT = "Set up ScreenAsk for me by following https://github.com/faqihxdev/screen-ask/blob/main/skills/screenask/SKILL.md";
const native = window.__TAURI__.window.getCurrentWindow();
const card = $("article"), content = $("#content");
overlayScrollbar(content);
copyFeedback($("#agent"),() => PROMPT);

function make(tag,props,...children) {
  const node = Object.assign(document.createElement(tag),props);
  node.append(...children);
  return node;
}

function toolRow(tool,choice,connect) {
  const row = make("div",{className:"row"});
  const pick = make("input",{type:"radio",name:"default",id:"default-" + tool.id,checked:tool.default,disabled:!tool.on});
  pick.onchange = () => change({default:tool.id});
  const label = make("label",{className:"tool"},pick,make("span",{className:"name",textContent:tool.name,title:tool.name}));
  label.classList.toggle("off",!tool.on);
  if (tool.note) label.append(make("small",{textContent:tool.note}));
  if (choice && tool.on) {
    const chip = make("span",{className:"chip",textContent:tool.default ? "Default" : "Make default"});
    chip.setAttribute("aria-hidden","true");
    label.append(chip);
  }
  row.append(label);
  if (tool.install) {
    const install = make("button",{className:"small",id:"install-" + tool.id,textContent:"Install"});
    install.setAttribute("aria-label","Install " + tool.name);
    install.onclick = () => run("settings_action",{action:tool.id});
    row.append(install);
  } else if (tool.id === "t3" && tool.on && connect) {
    const button = make("button",{className:"small primary",id:"connect",textContent:connect,disabled:connect.endsWith("…"),
      title:"Allows full access to run tasks using each project’s default mode"});
    button.onclick = () => run("settings_action",{action:"connect"});
    row.append(button);
  }
  if (tool.on || !tool.note) {
    const toggle = make("input",{type:"checkbox",id:"on-" + tool.id,checked:tool.on});
    toggle.setAttribute("role","switch");
    toggle.setAttribute("aria-label",tool.name);
    toggle.onchange = () => change({tool:{id:tool.id,on:toggle.checked}});
    row.append(toggle);
  }
  return row;
}

function folderRow(path) {
  const [,parent,name] = path.match(/^(.*?)[\\/]?([^\\/]*)[\\/]*$/);
  const remove = make("button",{className:"round",id:"remove-" + path,title:"Remove"});
  remove.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 6 12 12M18 6 6 18"/></svg>';
  remove.setAttribute("aria-label","Remove " + path);
  remove.onclick = () => change({remove:path});
  return make("div",{className:"row"},make("span",{className:"name",title:path},name || path," ",make("small",{textContent:parent})),remove);
}

let shown, editingKey = false, savingKey = false, hasVoiceKey = false;

function fitWindow() {
  return invoke("fit_settings", { height: card.offsetHeight + content.scrollHeight - content.clientHeight + 24 });
}

function syncKeyEditor() {
  $("#voiceKeyForm").hidden = !editingKey;
  $("#voiceKeyEdit").textContent = editingKey ? "Cancel" : hasVoiceKey ? "Replace" : "Paste";
  $("#voiceKeyClear").hidden = !hasVoiceKey || editingKey;
  $("#voiceGetKeyNote").hidden = hasVoiceKey || editingKey;
}

async function render(view) {
  const next = JSON.stringify(view);
  // An unchanged page stays as it is, so a click that also focuses the window still lands.
  if (next === shown) return;
  shown = next;
  const focused = document.activeElement?.id;
  const readable = view.tools.length > 0;
  const choice = view.tools.filter(tool => tool.on).length > 1;
  $("#tools").hidden = $("#folders").hidden = !readable;
  $("#tools").replaceChildren(...view.tools.map(tool => toolRow(tool,choice,view.connect)));
  $("#paths").replaceChildren(...view.folders.map(folderRow));
  $("#autoListen").checked = Boolean(view.auto_listen);
  hasVoiceKey = Boolean(view.voice_key);
  $("#voiceKeyState").textContent = hasVoiceKey ? "Saved · Gemini Live" : "Off · Using " + view.voice_os;
  $("#voiceNote").textContent = hasVoiceKey
    ? "Real-time smart dictation with Gemini Live."
    : "No key needed · uses " + view.voice_os + ".";
  syncKeyEditor();
  const renderShortcut = (el, value) => el.replaceChildren(...(value ? value.split(" + ").map(key => make("kbd",{textContent:key})) :
    [make("small",{textContent:"Shortcut used by another app"})]));
  renderShortcut($("#shortcut"), view.shortcut);
  renderShortcut($("#askShortcut"), view.ask_shortcut);
  $("#login").checked = view.login;
  for (const area of ["login","file"]) {
    const line = $("#" + area + "Problem");
    line.hidden = view.problem?.area !== area;
    line.textContent = line.hidden ? "" : view.problem.text;
  }
  $("#file").textContent = readable ? "Edit settings file" : "Fix settings file";
  if (focused) (document.getElementById(focused) ?? (focused.startsWith("remove-") ? $("#add") : null))?.focus();
  await fitWindow();
}

// Commands run one at a time and only the last reply is drawn, so a switch never flips back.
let queue = styled, latest = 0;
function run(command,args) {
  const turn = ++latest;
  queue = queue.then(() => invoke(command,args)).then(view => {
    if (turn === latest) return render(view);
  }).catch(console.error);
}
function change(change) {
  shown = null;
  run("change_settings",{change});
}

window.refreshSettings = () => run("settings");
$("#add").onclick = () => run("add_folders");
$("#autoListen").onchange = () => change({auto_listen:$("#autoListen").checked});
$("#voiceKeyEdit").onclick = () => {
  editingKey = !editingKey;
  $("#voiceProblem").hidden = true;
  $("#voiceProblem").textContent = "";
  if (editingKey) $("#voiceKeyInput").value = "";
  syncKeyEditor();
  if (editingKey) $("#voiceKeyInput").focus();
  fitWindow().catch(() => {});
};
$("#voiceKeyForm").onsubmit = async e => {
  e.preventDefault();
  if (savingKey) return;
  const key = $("#voiceKeyInput").value.trim();
  if (!key) {
    $("#voiceProblem").textContent = "Paste your Gemini API key.";
    $("#voiceProblem").hidden = false;
    fitWindow().catch(() => {});
    return;
  }
  savingKey = true;
  $("#voiceKeySave").disabled = true;
  $("#voiceKeySave").textContent = "Checking…";
  $("#voiceProblem").hidden = true;
  try {
    await invoke("voice_set_key", { key });
    editingKey = false;
    $("#voiceKeyInput").value = "";
    syncKeyEditor();
    shown = null;
    window.refreshSettings();
  } catch (err) {
    $("#voiceProblem").textContent = String(err);
    $("#voiceProblem").hidden = false;
    fitWindow().catch(() => {});
  } finally {
    savingKey = false;
    $("#voiceKeySave").disabled = false;
    $("#voiceKeySave").textContent = "Save";
  }
};
$("#voiceKeyClear").onclick = async () => {
  $("#voiceProblem").hidden = true;
  try {
    await invoke("voice_clear_key");
    shown = null;
    window.refreshSettings();
  } catch (err) {
    $("#voiceProblem").textContent = String(err);
    $("#voiceProblem").hidden = false;
    fitWindow().catch(() => {});
  }
};
$("#voiceGetKey").onclick = $("#voiceGetKeyNote").onclick = () => run("settings_action", { action: "gemini_key" });
$("#speechPrivacy").onclick = () => run("settings_action", { action: "speech_privacy" });
$("#login").onchange = () => change({login:$("#login").checked});
$("#file").onclick = () => run("settings_action",{action:"file"});
$(".close").onclick = () => native.close();
document.onkeydown = e => {
  if (e.key !== "Escape" || e.repeat) return;
  if (editingKey) {
    e.preventDefault();
    editingKey = false;
    $("#voiceProblem").hidden = true;
    syncKeyEditor();
    fitWindow().catch(() => {});
    $("#voiceKeyEdit").focus();
    return;
  }
  native.close();
};
$("header").onmousedown = e => {
  if (e.button === 0 && !e.target.closest("button")) native.startDragging();
};
window.addEventListener("focus",window.refreshSettings);
window.refreshSettings();
