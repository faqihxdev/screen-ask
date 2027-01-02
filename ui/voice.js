"use strict";

function createVoice({
  textarea,
  micButton,
  meter,
  sendWrap,
  errorEl,
  onTextChange,
  onAutoSend,
  isAutoSendMode = () => false,
  canStart = () => true,
}) {
  const listen = window.__TAURI__?.event?.listen;
  const bars = meter ? [...meter.querySelectorAll("i")] : [];
  const ring = sendWrap?.querySelector(".send-ring") || null;
  const WEIGHTS = [0.36, 0.52, 0.7, 0.86, 0.96, 1, 1, 0.96, 0.86, 0.7, 0.52, 0.36];
  const SILENCE_RMS = 0.03;
  const SILENCE_WAIT_MS = 1200;
  const AUTO_SEND_MS = 1200;

  let listening = false;
  let activeGen = 0;
  let acceptTranscriptGen = 0;
  let sessionId = 0;
  let minSessionId = 0;
  let prefix = "";
  let heardSpeech = false;
  let silenceTimer = null;
  let countdownTimer = null;
  let countdownActive = false;
  let tick = 0;

  function setError(message) {
    if (!errorEl) return;
    errorEl.textContent = message || "";
    errorEl.hidden = !message;
    onTextChange?.();
  }

  function resetMeter() {
    for (const bar of bars) bar.style.transform = "scaleY(0.16)";
  }

  function drawLevel(rms) {
    const amp = Math.min(1, Math.sqrt(Math.max(0, rms)) * 2.6);
    tick++;
    for (let i = 0; i < bars.length; i++) {
      const wave = 0.82 + 0.18 * Math.sin(tick * 0.55 + i * 0.85);
      const scale = Math.max(0.16, Math.min(1, amp * WEIGHTS[i] * wave));
      bars[i].style.transform = "scaleY(" + scale.toFixed(3) + ")";
    }
  }

  function clearCountdown() {
    clearTimeout(silenceTimer);
    clearTimeout(countdownTimer);
    silenceTimer = null;
    countdownTimer = null;
    countdownActive = false;
    if (sendWrap) sendWrap.classList.remove("countdown");
    if (ring) ring.hidden = true;
  }

  function startCountdown() {
    if (!listening || !isAutoSendMode() || !heardSpeech || !textarea.value.trim()) return;
    clearCountdown();
    countdownActive = true;
    if (ring && sendWrap) {
      ring.hidden = false;
      sendWrap.classList.remove("countdown");
      void ring.getBoundingClientRect();
      sendWrap.classList.add("countdown");
    }
    const gen = activeGen;
    countdownTimer = setTimeout(() => {
      if (!countdownActive || gen !== activeGen) return;
      clearCountdown();
      stopVisuals();
      acceptTranscriptGen = 0;
      invoke("voice_cancel").catch(() => {});
      onAutoSend?.();
    }, AUTO_SEND_MS);
  }

  function scheduleSilence() {
    clearCountdown();
    if (!listening || !isAutoSendMode() || !heardSpeech) return;
    const gen = activeGen;
    silenceTimer = setTimeout(() => {
      if (gen !== activeGen || !listening) return;
      startCountdown();
    }, SILENCE_WAIT_MS);
  }

  function stopVisuals() {
    listening = false;
    if (micButton) {
      micButton.setAttribute("aria-pressed", "false");
      micButton.title = "Voice input";
      micButton.setAttribute("aria-label", "Voice input");
    }
    if (meter) meter.hidden = true;
    resetMeter();
  }

  function combine(base, spoken) {
    const clean = spoken.trim();
    if (!base) return clean;
    if (!clean) return base;
    return /\s$/.test(base) ? base + clean : base + " " + clean;
  }

  function applyTranscript(text) {
    const next = combine(prefix, text);
    if (textarea.value !== next) {
      textarea.value = next;
      textarea.selectionStart = textarea.selectionEnd = next.length;
      onTextChange?.();
    }
  }

  function handleEvent(ev) {
    if (!ev || typeof ev !== "object") return;
    if (typeof ev.session === "number" && ev.session > 0) {
      if (ev.session <= minSessionId) return;
      if (sessionId > 0 && ev.session !== sessionId) return;
      if (sessionId === 0 && (listening || acceptTranscriptGen === activeGen)) {
        sessionId = ev.session;
      } else if (sessionId === 0) {
        return;
      }
    }
    if (ev.type === "level") {
      if (!listening) return;
      drawLevel(ev.rms);
      if (isAutoSendMode() && heardSpeech && ev.rms >= SILENCE_RMS) {
        scheduleSilence();
      }
      return;
    }
    if (ev.type === "transcript") {
      if (!listening && acceptTranscriptGen !== activeGen) return;
      const text = typeof ev.text === "string" ? ev.text : "";
      if (text.trim()) {
        heardSpeech = true;
        setError("");
        applyTranscript(text);
        if (listening && isAutoSendMode()) scheduleSilence();
      }
      return;
    }
    if (ev.type === "error") {
      clearCountdown();
      stopVisuals();
      acceptTranscriptGen = 0;
      sessionId = 0;
      setError(ev.message || "Voice input unavailable.");
      return;
    }
    if (ev.type === "stopped") {
      clearCountdown();
      stopVisuals();
      acceptTranscriptGen = 0;
      sessionId = 0;
    }
  }

  const ready = listen
    ? listen("voice", event => handleEvent(event.payload)).catch(() => () => {})
    : Promise.resolve(() => {});

  async function start() {
    if (listening || !canStart()) return false;
    await ready;
    clearCountdown();
    setError("");
    const gen = ++activeGen;
    acceptTranscriptGen = gen;
    if (sessionId > minSessionId) minSessionId = sessionId;
    sessionId = 0;
    prefix = textarea.value;
    heardSpeech = false;
    listening = true;
    if (micButton) {
      micButton.setAttribute("aria-pressed", "true");
      micButton.title = "Stop voice input";
      micButton.setAttribute("aria-label", "Stop voice input");
    }
    if (meter) meter.hidden = false;
    resetMeter();
    try {
      const id = await invoke("voice_start");
      if (gen !== activeGen) {
        if (typeof id === "number" && id > minSessionId) minSessionId = id;
        invoke("voice_cancel").catch(() => {});
        return false;
      }
      if (typeof id === "number") sessionId = id;
      return true;
    } catch (err) {
      if (gen === activeGen) {
        clearCountdown();
        stopVisuals();
        acceptTranscriptGen = 0;
        sessionId = 0;
        setError(String(err));
      }
      return false;
    }
  }

  function stop() {
    clearCountdown();
    if (!listening) return;
    stopVisuals();
    invoke("voice_stop").catch(() => {});
  }

  function cancel() {
    const wasActive = listening || countdownActive || acceptTranscriptGen === activeGen;
    if (sessionId > minSessionId) minSessionId = sessionId;
    sessionId = 0;
    activeGen++;
    acceptTranscriptGen = 0;
    heardSpeech = false;
    clearCountdown();
    stopVisuals();
    if (wasActive) invoke("voice_cancel").catch(() => {});
  }

  function toggle() {
    if (listening) stop();
    else start();
  }

  function handleEscape() {
    if (countdownActive) {
      cancel();
      textarea.focus();
      return true;
    }
    if (listening && (!isAutoSendMode() || heardSpeech)) {
      cancel();
      textarea.focus();
      return true;
    }
    return false;
  }

  // Typing any printable key, Backspace, or pasting cancels the mic silently with zero delay.
  textarea.addEventListener("keydown", e => {
    if (e.isComposing || e.keyCode === 229 || e.key === "Escape") return;
    const printable = e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey;
    if ((listening || countdownActive) && (printable || e.key === "Backspace")) {
      cancel();
      return;
    }
    if (countdownActive && e.key !== "Enter" && !["Shift", "Control", "Meta", "Alt"].includes(e.key)) {
      cancel();
    }
  });

  textarea.addEventListener("paste", () => {
    if (listening || countdownActive) cancel();
  });

  document.addEventListener("keydown", e => {
    if (!countdownActive || e.target === textarea) return;
    if (e.key === "Escape" || e.key === "Enter") return;
    if (!["Shift", "Control", "Meta", "Alt"].includes(e.key)) cancel();
  });

  if (micButton) {
    micButton.onclick = () => {
      toggle();
      textarea.focus();
    };
  }

  return {
    ready,
    start,
    stop,
    cancel,
    toggle,
    handleEscape,
    isListening: () => listening,
    isCountingDown: () => countdownActive,
  };
}
