// Draws the README pictures that show the app: overlay-states.png from the real pages in ui/,
// and screenask-still.png from screenask-demo.svg. A picture whose pixels did not change is left alone.
// Setup once: npm ci --prefix docs/images && npx --prefix docs/images playwright-core install chromium
// Run: node docs/images/render.mjs
import { chromium } from "playwright-core";
import { readFileSync, writeFileSync } from "node:fs";

const here = new URL(".", import.meta.url);
const ui = (name) => new URL(`../../ui/${name}`, here).href;
const W = 1016, H = 680;

// The same mountains, moon and skyline behind every window, so the glass has something to blur.
const scene = `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}">
<defs><linearGradient id="s" x2="0" y2="1"><stop stop-color="#1b2027"/><stop offset=".62" stop-color="#69737f"/><stop offset="1" stop-color="#8b929a"/></linearGradient></defs>
<rect width="${W}" height="${H}" fill="url(#s)"/>
<circle cx="558" cy="236" r="168" fill="#e8e5dc"/>
<path d="M150 560Q430 470 520 372L604 372Q700 470 1016 560V680H150" fill="#4a525d"/>
<path d="M454 434Q496 402 520 372H604L668 438 622 414 630 428 596 412 572 440 578 416 540 432 548 414Z" fill="#dfe2e6"/>
<g transform="translate(0 452) scale(1.06 1.1)"><path d="M0 49H21V23H45V40H65V56H155V39H184V28H202V44H233V36H262V50H293V31H315V18H338V42H378V36H391V25H409V57H426V26H442V34H458V16H472V51H500V37H515V47H550V21H563V32H585V61H664V19H693V2H716V28H737V11H770V44H800V30H830V52H870V20H900V38H960V320H0Z" fill="#1d2127"/></g></svg>`;
const wall = `url("data:image/svg+xml;base64,${Buffer.from(scene).toString("base64")}")`;

// What the overlay's own frozen frame would show. It is hidden behind the wallpaper, but drawn the same way every run.
function frame(w, h) {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  const ctx = c.getContext("2d");
  const s = devicePixelRatio;
  const rand = ((seed) => () => (seed = (seed * 16807) % 2147483647) / 2147483647)(7);
  ctx.fillStyle = "#1e1e1e";
  ctx.fillRect(0, 0, w, h);
  ctx.fillStyle = "#181818";
  ctx.fillRect(0, 0, 250 * s, h);
  const colors = ["#569cd6", "#ce9178", "#9cdcfe", "#c586c0", "#6a9955", "#d4d4d4", "#dcdcaa"];
  ctx.font = `${14 * s}px Consolas`;
  for (let y = 30; y < h / s; y += 21) {
    let x = 280 + Math.floor(rand() * 4) * 22;
    for (let k = 0; k < 7; k++) {
      const word = "const window = builder.transparent(true)".split(" ")[Math.floor(rand() * 4)];
      ctx.fillStyle = colors[Math.floor(rand() * colors.length)];
      ctx.fillText(word, x * s, y * s);
      x += word.length * 7.8 + 9;
    }
    ctx.fillStyle = "#bbb";
    ctx.fillText("main.rs capture".slice(0, 5 + rand() * 9), 24 * s, y * s);
  }
  return ctx.getImageData(0, 0, w, h).data.buffer;
}

// The capture overlay with made-up projects, threads and models in place of T3.
async function overlay(browser) {
  const page = await browser.newPage({ viewport: { width: W, height: H }, deviceScaleFactor: 2 });
  await page.addInitScript(`window.frame = ${frame.toString()};`);
  await page.addInitScript(() => {
    const project = (id, title) => ({ id, title });
    const [trips, brief, dictate] = [project("1", "Trips"), project("2", "Brief"), project("3", "Dictate")];
    const ago = (m) => new Date(Date.now() - m * 60000).toISOString();
    const thread = (id, title, project, minutes, status = "completed") => ({ id, title, project, status, updated: ago(minutes) });
    const threads = [
      thread("a", "Fix keyboard navigation", project("4", "ScreenAsk"), 0, "running"),
      thread("b", "Voice shortcuts", dictate, 8),
      thread("c", "Tokyo itinerary", trips, 12),
      thread("d", "Weekly brief", brief, 90),
    ];
    const effort = { id: "effort", values: ["low", "medium", "high", "xhigh"], default: "high" };
    const fast = { id: "fastMode", values: [true, false], default: false };
    const model = (instance, provider, id, label, favorite, options) => ({ instance, provider, id, label, favorite, options });
    const models = [
      model("claudeAgent", "Claude", "claude-opus-5-5", "Claude Opus 5.5", true, [effort, fast]),
      model("antigravity", "Antigravity", "gemini-4-neon", "Gemini 4 Neon", true, [effort]),
      model("codex", "Codex", "gpt-6.3-astra", "GPT-6.3 Astra", false, [effort]),
      model("claudeAgent", "Claude", "claude-haiku-5-5", "Claude Haiku 5.5", false, [effort, fast]),
      model("claudeAgent", "Claude", "claude-sonnet-5-5", "Claude Sonnet 5.5", false, [effort, fast]),
    ];
    const w = Math.round(innerWidth * devicePixelRatio), h = Math.round(innerHeight * devicePixelRatio);
    window.__TAURI__ = { core: { invoke: async (cmd, args) => {
      if (cmd === "metadata") return { width: w, height: h, destinations: { projects: [trips, brief, dictate], threads, history: { thread: "c", project: "1" } }, refresh: false, previous: null };
      if (cmd === "pixels") return window.frame(w, h);
      if (cmd === "models") return models.filter((m) => (m.label + m.provider).toLowerCase().includes((args.search || "").toLowerCase()));
      if (cmd === "reveal") window.loaded = args.loaded;
    } } };
  });
  await page.goto(ui("index.html"));
  await page.waitForFunction(() => window.loaded);
  return page;
}

async function drag(page, x, y, u, v) {
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(u, v, { steps: 8 });
  await page.mouse.up();
}

// One notification window, sized the way the native window would size it.
async function notice(browser, content) {
  const page = await browser.newPage({ viewport: { width: 412, height: 176 }, deviceScaleFactor: 2 });
  await page.addInitScript((content) => {
    window.calls = [];
    window.__TAURI__ = {
      window: { getCurrentWindow: () => ({ startDragging() {}, startResizeDragging() {} }) },
      core: { invoke: async (cmd, args) => {
        window.calls.push({ cmd, args });
        if (cmd === "content") return content;
        if (cmd === "reveal") window.ready = true;
      } },
    };
  }, content);
  await page.goto(ui("notice.html"));
  await page.waitForFunction(() => window.ready);
  const height = await page.evaluate(() => [...window.calls].reverse().find((c) => c.cmd === "resize")?.args.height);
  if (height) await page.setViewportSize({ width: 412, height: Math.min(600, Math.max(80, height)) });
  await page.waitForTimeout(120);
  return [page, height || 176];
}

async function states(browser) {
  const page = await overlay(browser);
  await drag(page, 30, 90, 900, 300);
  await page.fill("textarea", "How long do I have before my 7 pm dinner?");
  await page.click("#pen");
  await drag(page, 500, 180, 560, 200);
  await page.click("#project");
  await page.waitForTimeout(100);
  await page.addStyleTag({ content: `
    main { background:${wall} !important } main > * { display:none !important }
    nav { left:36px !important; top:76px !important; transform:none !important }
    form { left:36px !important; top:154px !important } #picker { top:calc(100% + 8px) !important; bottom:auto !important; max-height:421px !important }
    h2 { position:fixed; margin:0; top:32px; font:600 18px/1.3 system-ui; color:white }` });
  await page.evaluate(() => {
    for (const [x, text] of [[36, "Capture and destination"], [592, "Notifications"]]) {
      const h = document.createElement("h2");
      h.textContent = text;
      h.style.left = x + "px";
      document.body.append(h);
    }
  });
  await page.mouse.move(5, 5);
  await page.waitForTimeout(150);
  const layers = [[await page.screenshot(), 0, 0]];
  await page.close();
  const cards = [
    { title: "Started in Scratch", body: "How long do I have before my 7 pm dinner?", label: "Open", html: null },
    { title: "T3 replied", body: "x\ny", label: "Open", html: "<p>You have <strong>90 minutes</strong> from landing to dinner. Allow time for immigration, baggage and travel from Haneda to the restaurant.</p>" },
    { title: "Sent to Tokyo itinerary", body: "What time should I leave Haneda?", label: "Open", html: null },
  ];
  let y = 76;
  const x = 580;
  for (const card of cards) {
    const [card_, height] = await notice(browser, { sticky: false, ...card });
    // The window's own margin is 12 px, so its panel lines up with the overlay's column.
    await card_.addStyleTag({ content: `html { background:${wall} ${-x}px ${-(y - 12)}px / ${W}px ${H}px !important } .panel::before { backdrop-filter:var(--blur) }` });
    await card_.waitForTimeout(150);
    layers.push([await card_.screenshot(), x * 2, (y - 12) * 2]);
    y += height - 24 + 36;
    await card_.close();
  }
  return compose(browser, W * 2, H * 2, layers);
}

async function still(browser) {
  const svg = readFileSync(new URL("screenask-demo.svg", here));
  const page = await browser.newPage({ viewport: { width: 960, height: 504 }, deviceScaleFactor: 2, reducedMotion: "reduce" });
  await page.setContent(`<style>html,body{margin:0;background:transparent}img{display:block}</style><img src="data:image/svg+xml;base64,${svg.toString("base64")}">`);
  await page.waitForTimeout(200);
  const png = await page.screenshot({ omitBackground: true });
  await page.close();
  return png;
}

// Pastes the layers onto one canvas, in the browser, so no image library is needed.
async function compose(browser, width, height, layers) {
  const page = await browser.newPage();
  const url = await page.evaluate(async ({ width, height, layers }) => {
    const canvas = Object.assign(document.createElement("canvas"), { width, height });
    const ctx = canvas.getContext("2d");
    for (const [src, x, y] of layers) {
      const image = new Image();
      image.src = src;
      await image.decode();
      ctx.drawImage(image, x, y);
    }
    return canvas.toDataURL("image/png");
  }, { width, height, layers: layers.map(([png, x, y]) => [`data:image/png;base64,${png.toString("base64")}`, x, y]) });
  await page.close();
  return Buffer.from(url.split(",")[1], "base64");
}

// Pixels with straight alpha, so a re-encoded file that looks the same counts as unchanged.
async function same(browser, a, b) {
  const page = await browser.newPage();
  const result = await page.evaluate(async (sources) => {
    const pixels = [];
    for (const src of sources) {
      const image = new Image();
      image.src = src;
      await image.decode();
      const canvas = Object.assign(document.createElement("canvas"), { width: image.width, height: image.height });
      const ctx = canvas.getContext("2d", { colorSpace: "srgb" });
      ctx.drawImage(image, 0, 0);
      pixels.push([image.width, image.height, ctx.getImageData(0, 0, image.width, image.height).data]);
    }
    const [[w1, h1, p1], [w2, h2, p2]] = pixels;
    return w1 === w2 && h1 === h2 && p1.every((v, i) => v === p2[i]);
  }, [a, b].map((png) => `data:image/png;base64,${png.toString("base64")}`));
  await page.close();
  return result;
}

// Full Chromium in new headless mode composites glass with the GPU the way WebView2 does.
const browser = await chromium.launch({
  channel: "chromium",
  headless: true,
  args: ["--ignore-gpu-blocklist", "--enable-gpu", ...(process.platform === "win32" ? ["--use-angle=d3d11"] : [])],
});
try {
  for (const [name, draw] of [["overlay-states.png", states], ["screenask-still.png", still]]) {
    const file = new URL(name, here);
    const png = await draw(browser);
    if (await same(browser, png, readFileSync(file))) console.log(name, "unchanged");
    else {
      writeFileSync(file, png);
      console.log(name, "updated");
    }
  }
} finally {
  await browser.close();
}
