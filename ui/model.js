"use strict";
// The chip that shows what a question runs with, and the menu that changes it.
const modelPicker = (() => {
  const svg = (path,name = "") => `<svg class="${name}" viewBox="0 0 24 24" aria-hidden="true">${path}</svg>`;
  const OTHER = svg('<rect x="5" y="5" width="14" height="14" rx="3"/><path d="M10 10h4v4h-4zM9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3"/>');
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

  // What new sessions of each tool start with (per mode), and how each model ran last.
  const storageKey = "screenask.models.v1";
  let prefs = {tools:{},modes:{},options:{}};
  try {
    const saved = JSON.parse(localStorage.getItem(storageKey));
    if (saved?.tools && saved.options) prefs = {tools:saved.tools,modes:saved.modes || {},options:saved.options};
  } catch {}

  // `choice` is null when the tool's default goes. A session keeps its model until another is `picked`.
  let mode = "capture", tool, place, session = false, choice = null, picked = false, onpick;
  let timer, started = false, revision = 0, uses = 0;

  function savedChoice(toolId) {
    const scoped = prefs.modes?.[mode];
    if (scoped && Object.prototype.hasOwnProperty.call(scoped, toolId)) return scoped[toolId];
    return prefs.tools[toolId] || null;
  }

  function setMode(nextMode) {
    mode = nextMode || "capture";
  }

  const key = m => JSON.stringify([m.instance,m.id]);
  const keyOf = c => JSON.stringify([c.instanceId,c.model]);
  const isLevel = id => ["effort","reasoningEffort","thought_level","variant"].includes(id);
  const entryOf = c => c && tool.catalog.get(keyOf(c));
  // What the tool starts a new session with here, when that is known.
  function usual() {
    if (session) return;
    const all = tool.defaults || {}, here = place ?? tool.directory.scratch;
    return (here in all ? all[here] : all["*"]) || undefined;
  }
  const shown = () => choice || usual();
  function short(label) {
    const name = label.split("/").pop().replace(/^(claude|gpt)[- ]/i,"");
    if (name.includes(" ")) return name;
    return name.replace(/\b(\d)-(\d)\b/g,"$1.$2").split("-").map(capital).join(" ");
  }
  const capital = word => word.slice(0,1).toUpperCase() + word.slice(1);
  const readable = level => ({"xhigh":"Extra High","t3:default":"Default"}[level] || capital(level));
  const logo = (c,entry) => LOGOS[entry?.driver || (c?.instanceId === "claude" ? "claudeAgent" : c?.instanceId)] || OTHER;
  const levelOf = c => Object.entries(c.options).find(([id]) => isLevel(id))?.[1];
  const isFast = c => c.options.serviceTier === "priority";

  // How a model would run if it was picked now.
  function optionsOf(entry) {
    const now = shown(), same = now && keyOf(now) === key(entry);
    const before = same ? now.options : prefs.options[key(entry)] || {};
    // A thread can have more options than the menu shows. A command takes only those listed.
    const options = same && !tool.models ? {...before} : {};
    for (const {id,values,default:usual,fixed} of entry.options) {
      const value = fixed && session ? now?.options[id] : [before[id],usual].find(v => values.includes(v));
      if (value != null) options[id] = value;
    }
    return options;
  }

  function pick(entry,change) {
    // The default's own row goes back to following the tool, whatever it changes to.
    const follows = !entry || (!session && !change && usual() && key(entry) === keyOf(usual()));
    choice = follows ? null : {instanceId:entry.instance,model:entry.id,options:{...optionsOf(entry),...change}};
    picked = true;
    if (session) onpick?.(choice);
    else {
      prefs.modes ||= {};
      prefs.modes[mode] ||= {};
      prefs.modes[mode][tool.id] = choice;
      if (choice) {
        if (mode === "capture") prefs.tools[tool.id] = choice;
        prefs.options[keyOf(choice)] = choice.options;
      } else if (mode === "capture") {
        delete prefs.tools[tool.id];
      }
      try { localStorage.setItem(storageKey,JSON.stringify(prefs)); } catch {}
    }
    draw();
  }

  function draw() {
    const now = shown(), entry = entryOf(now);
    chip.hidden = !now && (session || !!tool.models) && !tool.catalog.size;
    const level = now && levelOf(now), speedy = !!now && isFast(now);
    const name = now ? short(entry?.label || now.model) : session ? "Current model" : "Default model";
    const reasoning = level && level !== "t3:default" ? readable(level) : "";
    chip.innerHTML = logo(now,entry) + "<span></span>" + (speedy ? BOLT : "");
    chip.querySelector("span").textContent = [name,reasoning].filter(Boolean).join(" ");
    chip.title = [name,reasoning && reasoning + " reasoning",speedy && "Fast",!choice && usual() && defaultOf()]
      .filter(Boolean).join(", ") + " · Choose model";
    chip.setAttribute("aria-label",chip.title);
    if (visible()) drawSettings(entry);
    for (const row of list.querySelectorAll("button")) {
      row.setAttribute("aria-pressed",row.dataset.model === (now ? keyOf(now) : ""));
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
      button.setAttribute("aria-pressed",shown().options[reasoning.id] === value);
      button.onclick = () => pick(entry,{[reasoning.id]:value});
      return button;
    }));
    if (focused) [...levels.children].find(b => b.dataset.level === focused)?.focus();
    fast.hidden = !speed;
    fast.setAttribute("aria-checked",isFast(shown() || {options:{}}));
    fast.onclick = () => pick(entry,{serviceTier:isFast(shown()) ? "default" : "priority"});
    window.onPickerToggle?.();
  }

  function note(text) {
    const item = document.createElement("div");
    item.className = "group";
    item.textContent = text;
    list.append(item);
  }
  const defaultOf = () => (tool.models ? tool.name : "T3") + " default";
  function add(id,html,text,entry) {
    const row = document.createElement("button"), label = document.createElement("span");
    row.type = "button";
    row.dataset.model = id;
    label.textContent = text;
    row.innerHTML = html;
    row.append(label);
    if (usual() && id === keyOf(usual())) {
      const tag = document.createElement("small");
      tag.textContent = defaultOf();
      row.append(tag);
    }
    row.insertAdjacentHTML("beforeend",TICK);
    row.onclick = () => pick(entry);
    list.append(row);
  }
  // Favourites come first, and then each provider's models.
  function render(models,message) {
    const top = list.scrollTop, focused = document.activeElement?.dataset.model;
    list.replaceChildren();
    if (message) note(message);
    const start = usual(), name = start ? short(start.model) : "Default model";
    const unlisted = !session && !entryOf(start) &&
      (name + " " + (start?.model || "")).toLowerCase().includes(search.value.trim().toLowerCase());
    if (unlisted) add(start ? keyOf(start) : "",logo(start),name,null);
    const used = [shown(),start].filter(Boolean).map(keyOf);
    const pins = models.filter(m => m.pinned && used.includes(key(m)));
    // A pinned version stands in for the latest one while both are the same.
    const rows = models.filter(m => m.pinned ? pins.includes(m) : used.includes(key(m)) || !pins.some(p => p.label === m.label));
    if (!rows.length && !unlisted && !message) note("No matching models");
    const groups = new Map();
    for (const model of rows) {
      const title = model.favorite ? "Favourites" : model.provider;
      groups.set(title,[...groups.get(title) || [],model]);
    }
    for (const [title,items] of [...groups].sort(([a],[b]) => (b === "Favourites") - (a === "Favourites"))) {
      if (!tool.models) note(title);
      for (const model of items) add(key(model),logo(null,model),short(model.label),model);
    }
    list.scrollTop = top;
    if (focused !== undefined) [...list.querySelectorAll("button")].find(b => b.dataset.model === focused)?.focus({preventScroll:true});
    resetScroll();
    draw();
    window.onPickerToggle?.();
  }

  async function load() {
    const target = tool;
    const models = await invoke("models",{search:""});
    const has = c => models.some(m => key(m) === keyOf(c));
    const defaults = target.defaults || {}, gone = target.gone = new Set();
    for (const wanted of [choice,savedChoice(target.id),...Object.values(defaults)]) if (wanted && !has(wanted)) {
      try {
        const extra = await invoke("models",{search:wanted.model});
        models.push(...extra.filter(m => key(m) === keyOf(wanted)));
        if (!has(wanted)) gone.add(keyOf(wanted));
      } catch {}
    }
    // T3 starts with one of its own choosing when its default is turned off.
    for (const [id,model] of Object.entries(defaults)) if (model && gone.has(keyOf(model))) defaults[id] = null;
    target.catalog = new Map(models.map(m => [key(m),m]));
    if (target !== tool) return;
    // A model that is gone would fail every question.
    if (!session && choice && gone.has(keyOf(choice))) choice = null;
    draw();
  }
  function start() {
    started = true;
    if (!tool.models) tool.initial = load().then(() => true,() => false);
  }

  // Shows what goes with a question to this tool, or to one of its threads.
  function use(next,thread,project) {
    if (visible()) close();
    tool = next;
    place = project;
    tool.catalog ||= new Map((tool.models || []).map(m => [key(m),m]));
    if (tool.models) tool.initial = Promise.resolve(true);
    session = !!thread;
    picked = false;
    choice = thread ? null : savedChoice(tool.id);
    if (choice && tool.gone?.has(keyOf(choice))) choice = null;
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
    window.onPickerToggle?.();
    search.focus();
    if (!tool.initial || !await tool.initial) start();
    populate();
  }
  function close() {
    clearTimeout(timer);
    ++revision;
    panel.hidden = true;
    chip.setAttribute("aria-expanded","false");
    window.onPickerToggle?.();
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
  // The project behind Scratch can become known later, with a default of its own.
  function redraw() {
    if (!tool) return;
    if (visible() && tool.catalog.size) render(matching(search.value.trim()));
    else draw();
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
  return {start,use,follow,setMode,redraw,close,visible,handle,selection:() => session && !picked ? null : choice};
})();
