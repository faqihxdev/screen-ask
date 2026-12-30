"use strict";
const quickPicker = (() => {
  const panel = $("#modelPicker"), toggle = $("#chooseModel"), send = $("#askOnce");
  const search = $("#findModel"), list = $("#models"), settings = $("#settings");
  const effort = $("#effort"), fast = $("#fast");
  const resetScroll = overlayScrollbar(list);
  const visible = () => !panel.hidden;
  const key = m => JSON.stringify([m.instance,m.id]);
  const storageKey = "screenask.quick.v1";
  const defaults = {instance:"claudeAgent",id:"claude-opus-5-5"};
  let prefs = {selected:defaults,options:{}};
  try {
    const saved = JSON.parse(localStorage.getItem(storageKey));
    if (saved?.selected?.id && saved.options) prefs = saved;
  } catch {}
  let tool, current, timer, started = false, revision = 0;
  // T3 Code's models have to be asked for. Every other tool lists its own.
  const selected = () => tool.models ? prefs.tools?.[tool.id] : prefs.selected;
  const name = m => m.label.replace(/^Claude (Opus|Sonnet|Haiku)/,"$1");
  const readable = value => ({"xhigh":"Extra High","t3:default":"Default"}[value] ||
    value.slice(0,1).toUpperCase() + value.slice(1));
  function config(model) {
    const saved = prefs.options[key(model)] || {};
    const opus = key(model) === key(defaults);
    const neon = model.instance === "antigravity" && model.id === "gemini-4-neon";
    const reasoning = model.options.find(o => ["effort","reasoningEffort","thought_level","variant"].includes(o.id));
    const speed = model.options.find(o => (o.id === "fastMode" && o.values.includes(true) &&
      o.values.includes(false)) || (o.id === "serviceTier" &&
      o.values.includes("priority") && o.values.includes("default")));
    const options = {};
    let detail = "";
    if (reasoning) {
      const {id,values} = reasoning;
      options[id] = [saved[id],opus ? "high" : neon ? "xhigh" : null,reasoning.default,values[0]].find(v => values.includes(v));
      detail = readable(options[id]);
    }
    let on = false;
    if (speed) {
      const tier = speed.id === "serviceTier";
      const {id,values} = speed;
      options[id] = [saved[id],opus ? true : speed.default,tier ? "default" : false].find(v => values.includes(v));
      on = options[id] === (tier ? "priority" : true);
      if (on) detail += (detail ? " · " : "") + (tier ? "Priority" : "Fast");
    }
    return {reasoning,speed,options,on,detail};
  }
  function selectModel(model,persist = true) {
    current = model;
    settings.hidden = !model;
    const shortcut = " (Ctrl or ⌘ Enter)";
    if (!model) {
      send.title = "Choose a Quick answer model" + shortcut;
      send.setAttribute("aria-label",send.title);
      return;
    }
    const {reasoning,speed,options,on,detail} = config(model);
    if (persist) {
      const choice = {instance:model.instance,id:model.id};
      if (tool.models) prefs.tools = {...prefs.tools,[tool.id]:choice};
      else prefs.selected = choice;
      prefs.options[key(model)] = options;
      try { localStorage.setItem(storageKey,JSON.stringify(prefs)); }
      catch { report("Couldn’t save model preferences for the next capture."); }
    }
    const summary = [name(model),model.provider,detail].filter(Boolean).join(" · ");
    send.title = "Quick answer in Scratch · " + summary + shortcut;
    send.setAttribute("aria-label",send.title);
    $("#currentModel").textContent = "Quick answer · " + name(model);
    effort.parentElement.hidden = !reasoning;
    if (reasoning) {
      effort.replaceChildren(...reasoning.values.map(value => new Option(readable(value),value)));
      effort.value = options[reasoning.id];
    }
    fast.hidden = !speed;
    $("#fast span").textContent = speed?.id === "serviceTier" ? "Priority" : "Fast mode";
    fast.setAttribute("aria-checked",on);
  }
  function report(message) {
    const alert = $("form [role=alert]");
    alert.textContent = message;
    alert.hidden = false;
    layout();
  }
  function updateOption(option,value) {
    prefs.options[key(current)] = {...config(current).options,[option.id]:value};
    selectModel(current);
    const selected = list.querySelector('[aria-pressed=true] small');
    if (selected) selected.textContent = subtitle(current);
  }
  effort.onchange = () => updateOption(config(current).reasoning,effort.value);
  fast.onclick = () => {
    const {speed,on} = config(current);
    updateOption(speed,speed.id === "serviceTier" ? (on ? "default" : "priority") : !on);
  };
  const subtitle = model => [model.provider,config(model).detail].filter(Boolean).join(" · ");
  function note(text) {
    const item = document.createElement("div");
    item.className = "group";
    item.textContent = text;
    list.append(item);
  }
  function render(models,message) {
    list.replaceChildren();
    if (message) note(message);
    if (!models.length && !message) note("No matching models");
    let group;
    for (const model of models) {
      const title = model.favorite ? "Favourites" : "Models";
      if (title !== group) note(group = title);
      const row = document.createElement("button");
      row.type = "button";
      row.dataset.model = key(model);
      const selected = model === current;
      row.setAttribute("aria-pressed",selected);
      const label = document.createElement("span"), sub = document.createElement("small");
      label.textContent = name(model);
      sub.textContent = subtitle(model);
      label.append(sub);
      row.append(label);
      if (selected) row.insertAdjacentHTML("beforeend",'<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m4 12 5 5L20 6"/></svg>');
      row.onclick = () => {
        selectModel(model);
        $("form [role=alert]").hidden = true;
        const top = list.scrollTop;
        render(models);
        list.scrollTop = top;
        list.querySelector('[aria-pressed=true]').focus({preventScroll:true});
        layout();
      };
      list.append(row);
    }
    resetScroll();
  }
  async function load() {
    const target = tool, wanted = selected();
    const models = await invoke("models",{search:""});
    if (!models.some(m => key(m) === key(wanted))) {
      const extra = await invoke("models",{search:wanted.id});
      models.push(...extra.filter(m => key(m) === key(wanted)));
    }
    target.catalog = new Map(models.map(m => [key(m),m]));
    if (target === tool) selectModel(tool.catalog.get(key(selected())),false);
  }
  function start() {
    started = true;
    if (!tool.models) tool.initial = load().then(() => true, () => false);
  }
  function use(next) {
    if (visible()) close();
    tool = next;
    tool.catalog ||= new Map((tool.models || []).map(m => [key(m),m]));
    const wanted = selected();
    selectModel((wanted && tool.catalog.get(key(wanted))) || tool.models?.[0],false);
    toggle.hidden = $("#quick .divider").hidden = tool.models?.length === 1;
    if (tool.models) tool.initial = Promise.resolve(true);
    else if (started && !tool.initial) start();
  }
  const favouritesFirst = (a,b) => Number(!!b.favorite)-Number(!!a.favorite);
  function cachedMatches(q) {
    const term = q.toLowerCase();
    return [...tool.catalog.values()].filter(m =>
      (m.provider+" "+m.label+" "+m.id).toLowerCase().includes(term));
  }
  async function populate() {
    const id = ++revision;
    const q = search.value.trim();
    const loaded = await tool.initial;
    if (!visible() || id !== revision) return;
    if (q) {
      const results = cachedMatches(q);
      const seen = new Set(results.map(key));
      try {
        const extra = tool.models ? [] : await invoke("models",{search:q});
        if (!visible() || id !== revision) return;
        for (const m of extra) {
          const k = key(m);
          if (!tool.catalog.has(k)) tool.catalog.set(k,m);
          if (!seen.has(k)) results.push(tool.catalog.get(k));
          seen.add(k);
        }
      } catch {}
      if (!visible() || id !== revision) return;
      results.sort(favouritesFirst);
      const buttons = [...list.querySelectorAll("button")];
      if (buttons.length && buttons.length === results.length &&
          buttons.every((b,i) => b.dataset.model === key(results[i]))) return;
      const focused = document.activeElement?.dataset.model, top = list.scrollTop;
      render(results);
      list.scrollTop = top;
      if (focused) [...list.querySelectorAll("button")].find(b => b.dataset.model === focused)?.focus({preventScroll:true});
      return;
    }
    const results = [...tool.catalog.values()];
    results.sort(favouritesFirst);
    render(results,!current ? loaded ? "Choose an available model for Quick answer." : "Couldn’t load models. Reopen to retry." : "");
    list.scrollTop = 0;
    list.querySelector('[aria-pressed=true]')?.scrollIntoView({block:"nearest"});
  }
  async function open() {
    if (!$("#picker").hidden) routes.close();
    panel.hidden = false;
    toggle.setAttribute("aria-expanded","true");
    search.value = "";
    search.focus();
    settings.hidden = !current;
    render([],"Loading models…");
    if (!tool.initial || !await tool.initial) start();
    populate();
  }
  function close() {
    clearTimeout(timer);
    ++revision;
    panel.hidden = true;
    toggle.setAttribute("aria-expanded","false");
    $("textarea").focus();
  }
  function selection() {
    if (!current) { open(); return null; }
    return {instanceId:current.instance,model:current.id,options:config(current).options};
  }
  function handle(e) {
    if (e.key === "Escape") {
      e.preventDefault();
      if (!e.repeat) close();
    } else if (e.key === "Tab") {
      const items = [...panel.querySelectorAll("input,button,select")].filter(i=>i.offsetWidth);
      if ((e.shiftKey && e.target === items[0]) || (!e.shiftKey && e.target === items.at(-1))) {
        e.preventDefault();
        (e.shiftKey ? items.at(-1) : items[0]).focus();
      }
    } else if (e.target === search && e.key === "Enter") {
      e.preventDefault();
      if (!e.repeat) list.querySelector("button")?.click();
    } else if ((e.target === search || list.contains(e.target)) && ["ArrowDown","ArrowUp"].includes(e.key)) {
      e.preventDefault();
      const items = [search,...list.querySelectorAll("button")];
      items[(items.indexOf(e.target)+(e.key === "ArrowDown" ? 1 : -1)+items.length)%items.length].focus();
    }
  }
  search.oninput = () => {
    clearTimeout(timer);
    ++revision;
    const q = search.value.trim();
    if (!q) return populate();
    const matches = cachedMatches(q).sort(favouritesFirst);
    render(matches,matches.length ? "" : "Searching…");
    list.scrollTop = 0;
    timer = setTimeout(populate,180);
  };
  toggle.onclick = () => visible() ? close() : open();
  $("#closeModels").onclick = close;
  document.addEventListener("pointerdown",e => {
    if (visible() && !panel.contains(e.target) && !toggle.contains(e.target) && !$("main").contains(e.target)) close();
  });
  return {start,use,selection,close,visible,handle};
})();
