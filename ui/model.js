"use strict";
// The chip that shows what a question runs with, and the menu that changes it.
const modelPicker = (() => {
  const svg = (path,name = "") => `<svg class="${name}" viewBox="0 0 24 24" aria-hidden="true">${path}</svg>`;
  const LOGOS = {
    codex:svg('<path d="M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z"/>',"logo"),
    claude:svg('<path stroke="currentColor" stroke-width="2.3" d="M12 2v20M2 12h20M5 5l14 14M19 5 5 19M8.2 2.8l7.6 18.4M21.2 8.2 2.8 15.8"/>',"logo"),
    gemini:svg('<path d="M12 1c1 6.5 4.5 10 11 11-6.5 1-10 4.5-11 11-1-6.5-4.5-10-11-11 6.5-1 10-4.5 11-11Z"/>',"logo"),
    other:svg('<rect x="5" y="5" width="14" height="14" rx="3"/><path d="M10 10h4v4h-4zM9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3"/>'),
  };
  const BOLT = svg('<path d="M14 2 4 14h7l-1 8 10-12h-7Z"/>',"bolt");
  const TICK = svg('<path d="m4 12 5 5L20 6"/>');
  const chip = $("#model"), form = chip.form;
  form.insertAdjacentHTML("beforeend",`<div id="modelPicker" class="panel" role="dialog" aria-label="Model" hidden>
    <div class="search">${svg('<path d="M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0zm-2 5 6 6"/>')}
      <input id="findModel" type="search" placeholder="Search models" aria-label="Search models" autocomplete="off" maxlength="64">
      <button id="closeModels" type="button" aria-label="Close" title="Close (Esc)">${svg('<path d="m6 6 12 12M18 6 6 18"/>')}</button></div>
    <div class="scroll-area"><div id="models" role="group" aria-label="Models"></div></div>
    <div id="settings"><div id="reasoning"><div class="group">Reasoning</div><div id="levels" role="group" aria-label="Reasoning"></div></div>
      <button type="button" id="fast" role="switch"><span>Fast</span><i></i></button></div></div>`);
  chip.setAttribute("aria-haspopup","dialog");
  chip.setAttribute("aria-expanded","false");
  chip.setAttribute("aria-controls","modelPicker");
  const panel = $("#modelPicker"), search = $("#findModel"), list = $("#models");
  const settings = $("#settings"), levels = $("#levels"), fast = $("#fast");
  const resetScroll = overlayScrollbar(list);
  const visible = () => !panel.hidden;

  // What new sessions of each tool start with, and how each model ran last.
  const storageKey = "screenask.models.v1";
  let prefs = {tools:{},options:{}};
  try {
    const saved = JSON.parse(localStorage.getItem(storageKey));
    if (saved?.tools && saved.options) prefs = saved;
  } catch {}

  // `choice` is null when only the tool knows. A session keeps its model until another is `picked`.
  let tool, session = false, choice = null, picked = false, onpick;
  let timer, started = false, revision = 0, uses = 0;

  const key = m => JSON.stringify([m.instance,m.id]);
  const keyOf = c => JSON.stringify([c.instanceId,c.model]);
  const isLevel = id => ["effort","reasoningEffort","thought_level","variant"].includes(id);
  const entryOf = c => c && tool.catalog.get(keyOf(c));
  function short(label) {
    const name = label.split("/").pop().replace(/^(claude|gpt)[- ]/i,"");
    if (name.includes(" ")) return name;
    return name.replace(/\b(\d)-(\d)\b/g,"$1.$2").split("-").map(capital).join(" ");
  }
  const capital = word => word.slice(0,1).toUpperCase() + word.slice(1);
  const readable = level => ({"xhigh":"Extra High","t3:default":"Default"}[level] || capital(level));
  const logo = id => LOGOS[/gpt|codex/i.test(id) ? "codex" : /claude|sonnet|opus|haiku|fable/i.test(id) ? "claude" :
    /gemini/i.test(id) ? "gemini" : "other"];
  const levelOf = c => Object.entries(c.options).find(([id]) => isLevel(id))?.[1];
  const isFast = c => c.options.serviceTier === "priority";

  // How a model would run if it was picked now.
  function optionsOf(entry) {
    const same = choice && keyOf(choice) === key(entry);
    const before = same ? choice.options : prefs.options[key(entry)] || {};
    // A thread can have more options than the menu shows. A command takes only those listed.
    const options = same && !tool.models ? {...before} : {};
    for (const {id,values,default:usual,fixed} of entry.options) {
      const value = fixed && session ? choice?.options[id] : [before[id],usual].find(v => values.includes(v));
      if (value != null) options[id] = value;
    }
    return options;
  }

  function pick(entry,change) {
    choice = entry && {instanceId:entry.instance,model:entry.id,options:{...optionsOf(entry),...change}};
    picked = true;
    if (session) onpick?.(choice);
    else {
      if (choice) {
        prefs.tools[tool.id] = choice;
        prefs.options[keyOf(choice)] = choice.options;
      } else delete prefs.tools[tool.id];
      try { localStorage.setItem(storageKey,JSON.stringify(prefs)); } catch {}
    }
    draw();
  }

  function draw() {
    const entry = entryOf(choice);
    chip.hidden = !choice && (session || !!tool.models) && !tool.catalog.size;
    const level = choice && levelOf(choice), speedy = !!choice && isFast(choice);
    const name = choice ? short(entry?.label || choice.model) : session ? "Current model" : "Default model";
    const shown = level && level !== "t3:default" ? readable(level) : "";
    chip.innerHTML = logo(choice?.model || "") + "<span></span>" + (speedy ? BOLT : "");
    chip.querySelector("span").textContent = [name,shown].filter(Boolean).join(" ");
    chip.title = [name,shown && shown + " reasoning",speedy && "Fast"].filter(Boolean).join(", ") + " · Choose model";
    chip.setAttribute("aria-label",chip.title);
    if (visible()) drawSettings(entry);
    for (const row of list.querySelectorAll("button")) {
      row.setAttribute("aria-pressed",row.dataset.model === (choice ? keyOf(choice) : ""));
    }
  }

  function drawSettings(entry) {
    const reasoning = entry?.options.find(o => isLevel(o.id));
    const speed = entry?.options.find(o => o.id === "serviceTier" && !(o.fixed && session) &&
      o.values.includes("priority") && o.values.includes("default"));
    settings.hidden = !reasoning && !speed;
    $("#reasoning").hidden = !reasoning;
    const focused = document.activeElement?.dataset.level;
    levels.replaceChildren(...(reasoning?.values || []).map(value => {
      const button = document.createElement("button");
      button.type = "button";
      button.dataset.level = value;
      button.textContent = value === "xhigh" ? "X-High" : readable(value);
      button.title = readable(value);
      button.setAttribute("aria-pressed",choice.options[reasoning.id] === value);
      button.onclick = () => pick(entry,{[reasoning.id]:value});
      return button;
    }));
    if (focused) [...levels.children].find(b => b.dataset.level === focused)?.focus();
    fast.hidden = !speed;
    fast.setAttribute("aria-checked",isFast(choice || {options:{}}));
    fast.onclick = () => pick(entry,{serviceTier:isFast(choice) ? "default" : "priority"});
  }

  function note(text) {
    const item = document.createElement("div");
    item.className = "group";
    item.textContent = text;
    list.append(item);
  }
  function add(id,html,text,entry) {
    const row = document.createElement("button"), label = document.createElement("span");
    row.type = "button";
    row.dataset.model = id;
    label.textContent = text;
    row.innerHTML = html;
    row.append(label);
    row.insertAdjacentHTML("beforeend",TICK);
    row.onclick = () => pick(entry);
    list.append(row);
  }
  // Favourites come first, and then each provider's models.
  function render(models,message) {
    const top = list.scrollTop, focused = document.activeElement?.dataset.model;
    list.replaceChildren();
    if (message) note(message);
    if (!search.value.trim() && !session) add("",LOGOS.other,"Default model",null);
    if (!models.length && !message) note("No matching models");
    const groups = new Map();
    for (const model of models) {
      const title = model.favorite ? "Favourites" : model.provider;
      groups.set(title,[...groups.get(title) || [],model]);
    }
    for (const [title,items] of [...groups].sort(([a],[b]) => (b === "Favourites") - (a === "Favourites"))) {
      if (!tool.models) note(title);
      for (const model of items) add(key(model),logo(model.id),short(model.label),model);
    }
    list.scrollTop = top;
    if (focused !== undefined) [...list.querySelectorAll("button")].find(b => b.dataset.model === focused)?.focus({preventScroll:true});
    resetScroll();
    draw();
  }

  async function load() {
    const target = tool;
    const models = await invoke("models",{search:""});
    const has = c => models.some(m => key(m) === keyOf(c));
    const wanted = choice;
    if (wanted && !has(wanted)) {
      const extra = await invoke("models",{search:wanted.model});
      models.push(...extra.filter(m => key(m) === keyOf(wanted)));
    }
    target.catalog = new Map(models.map(m => [key(m),m]));
    if (target !== tool) return;
    // A model that is gone would fail every question.
    if (!session && choice && !has(choice)) choice = null;
    draw();
  }
  function start() {
    started = true;
    if (!tool.models) tool.initial = load().then(() => true,() => false);
  }

  // Shows what goes with a question to this tool, or to one of its threads.
  function use(next,thread) {
    if (visible()) close();
    tool = next;
    tool.catalog ||= new Map((tool.models || []).map(m => [key(m),m]));
    if (tool.models) tool.initial = Promise.resolve(true);
    session = !!thread;
    picked = false;
    choice = thread ? null : prefs.tools[tool.id] || null;
    if (choice && tool.models) {
      const entry = entryOf(choice);
      choice = entry ? {...choice,options:optionsOf(entry)} : null;
    }
    const use = ++uses;
    if (thread) invoke("thread_model",{tool:tool.id,thread:thread.id}).then(model => {
      if (use !== uses || picked) return;
      choice = model;
      draw();
    },() => {});
    draw();
    if (started && !tool.initial) start();
  }

  // Shows the model of the session in a chat, which hears about a new one through `change`.
  function follow(model,change) {
    onpick = change;
    session = true;
    choice = model;
    tool ||= {id:"",catalog:new Map()};
    draw();
    if (!started) start();
  }

  const matching = q => [...tool.catalog.values()].filter(m =>
    (m.provider + " " + m.label + " " + m.id + " " + short(m.label)).toLowerCase().includes(q.toLowerCase()));
  async function populate() {
    const id = ++revision, q = search.value.trim();
    const loaded = await tool.initial;
    const stale = () => !visible() || id !== revision;
    if (stale()) return;
    if (q && !tool.models) {
      try {
        const found = await invoke("models",{search:q});
        if (stale()) return;
        for (const m of found) if (!tool.catalog.has(key(m))) tool.catalog.set(key(m),m);
      } catch {}
      if (stale()) return;
    }
    render(matching(q),loaded ? "" : "Couldn’t load models. Reopen to retry.");
    if (q) return;
    list.scrollTop = 0;
    list.querySelector("[aria-pressed=true]")?.scrollIntoView({block:"nearest"});
  }
  async function open() {
    panel.hidden = false;
    chip.setAttribute("aria-expanded","true");
    search.value = "";
    render([...tool.catalog.values()],tool.catalog.size ? "" : "Loading models…");
    search.focus();
    if (!tool.initial || !await tool.initial) start();
    populate();
  }
  function close() {
    clearTimeout(timer);
    ++revision;
    panel.hidden = true;
    chip.setAttribute("aria-expanded","false");
    $("textarea").focus();
  }

  function handle(e) {
    if (e.key === "Escape") {
      e.preventDefault();
      if (!e.repeat) close();
    } else if (e.key === "Tab") {
      const items = [...panel.querySelectorAll("input,button")].filter(i => i.offsetWidth);
      const edge = e.shiftKey ? items[0] : items.at(-1);
      if (e.target !== edge) return;
      e.preventDefault();
      (e.shiftKey ? items.at(-1) : items[0]).focus();
    } else if (e.target === search && e.key === "Enter") {
      e.preventDefault();
      if (!e.repeat && search.value.trim()) list.querySelector("button")?.click();
    } else if ((e.target === search || list.contains(e.target)) && ["ArrowDown","ArrowUp"].includes(e.key)) {
      e.preventDefault();
      const items = [search,...list.querySelectorAll("button")];
      items[(items.indexOf(e.target) + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length].focus();
    }
  }
  search.oninput = () => {
    clearTimeout(timer);
    ++revision;
    const q = search.value.trim();
    if (!q) return populate();
    const matches = matching(q);
    render(matches,matches.length ? "" : "Searching…");
    list.scrollTop = 0;
    timer = setTimeout(populate,180);
  };
  chip.onclick = () => visible() ? close() : open();
  $("#closeModels").onclick = close;
  document.addEventListener("pointerdown",e => {
    if (visible() && !panel.contains(e.target) && !chip.contains(e.target) && !$("main")?.contains(e.target)) close();
  });
  // What to send with a question. Null leaves it to the tool or the session.
  return {start,use,follow,close,visible,handle,selection:() => session && !picked ? null : choice};
})();
