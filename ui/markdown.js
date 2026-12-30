"use strict";

// Only the native Markdown renderer supplies HTML. Blocks that did not change stay as they are,
// so a reply can be read and selected while the rest of it is still being written.
function renderMarkdown(content,html) {
  const next = document.createElement("template");
  next.innerHTML = html;
  const blocks = [...next.content.childNodes];
  const sources = blocks.map(block => block.outerHTML ?? block.data);
  const old = content.sources || [];
  let same = 0;
  while (same < old.length && old[same] === sources[same]) same++;
  while (content.childNodes.length > same) content.lastChild.remove();
  next.content.replaceChildren(...blocks.slice(same));
  for (const link of next.content.querySelectorAll("a")) {
    const url = link.href;
    link.removeAttribute("href");
    link.setAttribute("role","link");
    link.tabIndex = 0;
    link.title = url;
    link.onclick = () => invoke("open_link",{url});
    link.onkeydown = e => { if (e.key === "Enter" && !e.repeat) link.click(); };
  }
  for (const code of next.content.querySelectorAll("pre > code")) {
    const copy = document.createElement("button");
    copy.textContent = "Copy code";
    copyFeedback(copy,() => code.textContent);
    code.before(copy);
  }
  content.append(next.content);
  content.sources = sources;
}
