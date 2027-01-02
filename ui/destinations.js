"use strict";

const routes = (() => {
  const button = $("#project"), resume = $("#resume"), picker = $("#picker");
  const list = $("#projects"), search = $("#picker .search input"), back = $("#back");
  const resetScrollbar = overlayScrollbar(list);
  const scratch = {id:null,title:"Scratch"};
  let tool, directory, pending, scope, previous, options = [], active = 0;
  let project = scratch, thread = null;
  let rendered, threadText;
  let noun, place;

  function icon(id) {
    const copy = $(id).cloneNode(true);
    copy.removeAttribute("hidden");
    copy.removeAttribute("id");
    return copy;
  }

  function summary(t) {
    if (["preparing","queued","starting","running"].includes(t.status)) return "Running";
    if (t.status === "waiting") return "Waiting";
    const minutes = Math.floor((Date.now() - (Number(t.updated) || Date.parse(t.updated)))/60000);
    if (!Number.isFinite(minutes)) return "";
    if (minutes < 1) return "Now";
    if (minutes < 60) return minutes + " min";
    if (minutes < 1440) return Math.floor(minutes/60) + " hr";
    return Math.floor(minutes/1440) + " d";
  }

  function lastThread() {
    return directory.threads.find(t => t.id === directory.history.thread);
  }

  function resumeLast() {
    const last = lastThread();
    if (last) choose(last.project || scratch,last);
    else if (picker.hidden) {
      const alert = $("form [role=alert]");
      alert.textContent = "No recent ScreenAsk " + noun + " available. Choose a destination.";
      alert.hidden = false;
      layout();
    }
  }

  function display() {
    const last = lastThread();
    resume.hidden = !last || !!thread || project !== scratch;
    if (last) {
      $("#resume span").textContent = "Resume";
      resume.title = "Last used in ScreenAsk · " + (last.project || scratch).title + " / " + last.title + " (Ctrl or ⌘ R)";
    }
    $("#folder").toggleAttribute("hidden",!!thread);
    $("#chat").toggleAttribute("hidden",!thread);
    button.classList.toggle("reply",!!thread);
    $("#project span").textContent = (thread || project).title;
    const label = thread ? "Reply in " + project.title + " / " + thread.title : "New " + noun + " in " + project.title;
    button.title = label + " · Choose destination (Ctrl or ⌘ K)";
    button.setAttribute("aria-label",button.title);
    $("#send").title = label + " (Enter)";
    $("#route").hidden = !thread;
    if (thread) $("#route").textContent = "Reply in " + project.title +
      (["Running","Waiting"].includes(summary(thread)) ? " · " + summary(thread) : "");
  }

  function use(next) {
    if (!picker.hidden) close();
    tool = next;
    [noun,place] = tool.models ? ["session","folder"] : ["thread","project"];
    project = scratch;
    thread = null;
    search.setAttribute("aria-label",searchAll());
    $("#picker > p").textContent = "No matching " + noun + "s or " + place + "s";
    update(tool.directory);
  }

  const searchAll = () => "Search " + noun + "s and " + place + "s";

  function update(data,target = tool) {
    if (target !== tool) {
      target.directory = data;
      return;
    }
    // Keep the row under the pointer stable while the user is choosing.
    if (!picker.hidden && (directory.projects.length || directory.threads.length)) {
      pending = data;
      return;
    }
    directory = tool.directory = data;
    threadText = null;
    rendered = null;
    display();
    modelPicker.redraw();
    if (!picker.hidden) populate();
  }

  async function refresh(target) {
    try {
      for (let i=0; i<12; i++) {
        const result = await invoke("destinations");
        if (result) return update(result,target);
        await new Promise(resolve => setTimeout(resolve,250));
      }
    } catch {}
    update({...target.directory,unavailable:true},target);
  }

  function close() {
    rendered = null;
    picker.hidden = true;
    button.setAttribute("aria-expanded","false");
    if (pending) { update(pending); pending = null; }
    window.onPickerToggle?.();
    $("textarea").focus();
  }

  function choose(p,t) {
    project = p;
    thread = t;
    close();
    display();
    modelPicker.use(tool,t,p.id);
    $("form [role=alert]").hidden = true;
    layout();
  }

  function highlight(index,scroll = true) {
    if (!options.length) return;
    options[active]?.row.classList.remove("active");
    active = (index + options.length) % options.length;
    const {row} = options[active];
    row.classList.add("active");
    search.setAttribute("aria-activedescendant",row.id);
    if (scroll) row.scrollIntoView({block:"nearest"});
  }

  function group(title,items) {
    if (!items.length) return;
    const heading = document.createElement("div");
    heading.className = "group";
    heading.textContent = title;
    const block = document.createElement("div");
    block.setAttribute("role","group");
    block.setAttribute("aria-label",title);
    block.append(heading);
    for (const {p,t=null,badge=""} of items) {
      const index = options.length;
      const selected = project.id === p.id && thread?.id === t?.id;
      const row = document.createElement("div");
      row.id = "option-" + index;
      row.setAttribute("role","option");
      row.setAttribute("aria-selected",selected);
      const name = document.createElement("span");
      name.className = "name";
      name.textContent = t ? t.title : scope ? "New " + noun + " in " + p.title : p.title;
      row.append(icon(t ? "#chat" : "#folder"),name);
      if (t) {
        const meta = document.createElement("span");
        meta.className = "meta";
        meta.textContent = [scope ? "" : p.title, badge || summary(t)].filter(Boolean).join(" · ");
        row.title = p.title + " / " + t.title;
        row.append(meta);
      } else if (directory.history.project === p.id && p.id && !scope) {
        const recent = document.createElement("span");
        recent.className = "meta";
        recent.textContent = "Last used";
        row.append(recent);
      }
      if (selected) row.insertAdjacentHTML("beforeend", '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m4 12 5 5L20 6"/></svg>');
      if (!t && p.id && tool.models) row.title = p.id;
      const canBrowse = !t && !scope;
      if (canBrowse) {
        const more = document.createElement("span");
        more.className = "browse";
        more.title = "Browse " + noun + "s in " + p.title;
        more.append(icon(".chevron"));
        row.append(more);
        row.setAttribute("aria-description","Right arrow to browse " + noun + "s");
      }
      row.onclick = e => {
        if (canBrowse && e.target.closest(".browse")) {
          highlight(index,false);
          browse(p);
        }
        else choose(p,t);
      };
      row.onpointermove = () => highlight(index,false);
      block.append(row);
      options.push({row,p,canBrowse});
    }
    list.append(block);
  }

  function populate() {
    const q = search.value.trim().toLowerCase();
    const terms = q.split(/\s+/);
    const includesTerms = text => terms.every(term => text.includes(term));
    const matches = s => includesTerms(s.toLowerCase());
    if (q && !scope) {
      threadText ??= directory.threads.map(t => (t.title+" "+(t.project || scratch).title).toLowerCase());
    }
    const threads = directory.threads.filter((t,i) => {
      if (scope) return (t.project || scratch).id === scope.id && matches(t.title);
      return q ? includesTerms(threadText[i]) : !t.quiet;
    });
    const last = directory.history.project;
    const projects = scope ? [] : directory.projects.filter(p => matches(p.title));
    projects.sort((a,b) => Number(b.id === last) - Number(a.id === last));
    if (!scope && matches(scratch.title)) projects.unshift(scratch);
    const same = (a,b) => a.length === b.length && a.every((item,i) => item === b[i]);
    // Limit reuse to a typing burst so relative timestamps refresh on the next search.
    if (q && rendered && rendered.scope === scope && same(threads,rendered.threads) &&
        same(projects,rendered.projects) && Date.now() - rendered.time < 1000) {
      resetResults();
      return;
    }
    rendered = q ? {threads,projects,scope,time:Date.now()} : null;
    list.replaceChildren();
    search.removeAttribute("aria-activedescendant");
    options = [];
    active = 0;
    if (scope && !q) group(scope.title,[{p:scope}]);
    const newThreads = () => group("New " + noun + " in",projects.map(p => ({p})));
    if (q && !scope) newThreads();
    const currentThread = !q && !scope && directory.current
      ? directory.threads.find(t => t.id === directory.current)
      : null;
    if (currentThread) {
      group("Current in T3", [{p:currentThread.project || scratch, t:currentThread, badge:"Open in T3"}]);
    }
    const count = parseFloat(picker.style.maxHeight) < 370 ? 2 : 3;
    const recent = currentThread ? threads.filter(t => t.id !== currentThread.id) : threads;
    group(scope ? noun[0].toUpperCase() + noun.slice(1) + "s in " + scope.title : (q ? "Matching " : "Recent ") + noun + "s",
      (q || scope ? recent : recent.slice(0,count)).map(t => ({p:t.project || scratch,t})));
    if (!q && !scope) newThreads();
    $("#picker > p").hidden = !!options.length;
    $("#dismiss").title = q ? "Clear search" : "Close (Esc)";
    $("#dismiss").setAttribute("aria-label",q ? "Clear search" : "Close picker");
    $("#pickerHint").textContent = directory.unavailable ? "Couldn’t refresh threads. Try Refresh projects." :
      scope ? "← All destinations · Enter Choose" : "↑ ↓ Navigate · Enter Choose · → Browse " + place;
    resetResults();
  }

  function resetResults() {
    list.scrollTop = 0;
    resetScrollbar();
    highlight(0,false);
    scrollHint();
  }

  function scrollHint() {
    list.classList.toggle("more", list.scrollHeight-list.scrollTop > list.clientHeight+1);
  }

  function browse(p) {
    if (p && !scope) previous = {query:search.value, index:active, top:list.scrollTop};
    const restore = !p && scope && previous;
    scope = p;
    back.hidden = !p;
    $("#glass").toggleAttribute("hidden",!!p);
    search.placeholder = p ? "Search in " + p.title : searchAll();
    search.value = restore ? previous.query : "";
    populate();
    if (restore) {
      list.scrollTop = previous.top;
      resetScrollbar();
      highlight(previous.index,false);
    }
    search.focus();
  }

  function open() {
    openPicker()?.close();
    if (!picker.hidden) return close();
    picker.hidden = false;
    button.setAttribute("aria-expanded","true");
    previous = null;
    browse(null);
    window.onPickerToggle?.();
  }

  function key(e) {
    if (e.key === "Enter" && e.target !== search) return;
    if (e.key === "ArrowRight" && options[active]?.canBrowse && search.selectionStart === search.value.length) {
      e.preventDefault();
      return browse(options[active].p);
    }
    if (scope && (e.key === "Escape" || (e.key === "ArrowLeft" && !search.value))) {
      e.preventDefault();
      return browse(null);
    }
    if (!["ArrowDown","ArrowUp","Enter","Escape","Tab"].includes(e.key)) return;
    e.preventDefault();
    if (e.key === "Enter") {
      const option = options[active]?.row;
      if (!option || e.repeat) return;
      const row = option.getBoundingClientRect(), viewport = list.getBoundingClientRect();
      if (row.bottom <= viewport.top || row.top >= viewport.bottom) highlight(active);
      else option.click();
    } else if (e.key.startsWith("Arrow")) highlight(active + (e.key==="ArrowDown" ? 1 : -1));
    else close();
  }

  resume.onclick = resumeLast;
  back.onclick = () => browse(null);
  $("#dismiss").onclick = () => search.value ? browse(scope) : close();
  button.onclick = open;
  search.oninput = populate;
  list.onscroll = scrollHint;
  document.addEventListener("pointerdown",e => {
    if (!picker.hidden && !picker.contains(e.target) && !button.contains(e.target) && !$("main")?.contains(e.target)) close();
  });
  return {open,close,key,use,update,refresh,resumeLast,selection:()=>({tool:tool.id,project:project.id,thread:thread?.id ?? null})};
})();
