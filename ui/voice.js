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
  hasOpenPicker = () => false,
  canStart = () => true,
}) {
  const listen = window.__TAURI__?.event?.listen;
  const bars = meter ? [...meter.querySelectorAll("i")] : [];
  const ring = sendWrap?.querySelector(".send-ring") || null;
  const WEIGHTS = [0.36, 0.52, 0.7, 0.86, 0.96, 1, 1, 0.96, 0.86, 0.7, 0.52, 0.36];
  const SILENCE_RMS = 0.03;
  const SILENCE_WAIT_MS = 1200;
  const AUTO_SEND_MS = 1200;

  let readyDone = false;
  let listening = false;
  let finalizing = false;
  let autoSendAfterFinalize = false;
  let activeGen = 0;
  let acceptTranscriptGen = 0;
  let activeSessionId = 0;
  let minSessionId = 0;
  let prefix = "";
  let heardSpeech = false;
  let silenceTimer = null;
  let countdownTimer = null;
  let countdownActive = false;
  let applyingTranscript = false;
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
    if (!isAutoSendMode() || hasOpenPicker() || !textarea.value.trim()) return;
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
      if (!countdownActive || gen !== activeGen || hasOpenPicker()) return;
      clearCountdown();
      onAutoSend?.();
    }, AUTO_SEND_MS);
  }

  function finishForAutoSend() {
    if (!listening || !isAutoSendMode() || !heardSpeech || hasOpenPicker() || !textarea.value.trim()) return;
    clearCountdown();
    finalizing = true;
    autoSendAfterFinalize = true;
    stopVisuals();
    const sid = activeSessionId || null;
    invoke("voice_stop", sid ? { sessionId: sid } : {}).catch(() => {});
  }

  function scheduleSilence() {
    clearCountdown();
    if (!listening || !isAutoSendMode() || !heardSpeech || hasOpenPicker()) return;
    const gen = activeGen;
    silenceTimer = setTimeout(() => {
      if (gen !== activeGen || !listening || hasOpenPicker()) return;
      finishForAutoSend();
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
      applyingTranscript = true;
      try {
        textarea.value = next;
        textarea.selectionStart = textarea.selectionEnd = next.length;
        onTextChange?.();
      } finally {
        applyingTranscript = false;
      }
    }
  }

  function handleEvent(ev) {
    if (!ev || typeof ev !== "object") return;
    if (typeof ev.session === "number" && ev.session > 0) {
      if (ev.session <= minSessionId) return;
      if (activeSessionId > 0 && ev.session !== activeSessionId) return;
      if (activeSessionId === 0 && (listening || finalizing || acceptTranscriptGen === activeGen)) {
        activeSessionId = ev.session;
      } else if (activeSessionId === 0) {
        return;
      }
    }
    if (ev.type === "level") {
      if (!listening) return;
      drawLevel(ev.rms);
      if (isAutoSendMode() && heardSpeech && !hasOpenPicker() && ev.rms >= SILENCE_RMS) {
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
        if (listening && isAutoSendMode() && !hasOpenPicker()) scheduleSilence();
      }
      return;
    }
    if (ev.type === "error") {
      if (activeSessionId > minSessionId) minSessionId = activeSessionId;
      activeSessionId = 0;
      finalizing = false;
      autoSendAfterFinalize = false;
      acceptTranscriptGen = 0;
      clearCountdown();
      stopVisuals();
      setError(ev.message || "Voice input unavailable.");
      return;
    }
    if (ev.type === "stopped") {
      const shouldAutoSend = autoSendAfterFinalize && acceptTranscriptGen === activeGen;
      if (activeSessionId > minSessionId) minSessionId = activeSessionId;
      activeSessionId = 0;
      finalizing = false;
      autoSendAfterFinalize = false;
      acceptTranscriptGen = 0;
      clearCountdown();
      stopVisuals();
      if (shouldAutoSend && isAutoSendMode() && !hasOpenPicker() && textarea.value.trim()) {
        startCountdown();
      }
    }
  }

  const ready = (listen
    ? listen("voice", event => handleEvent(event.payload)).catch(() => () => {})
    : Promise.resolve(() => {})
  ).then(unlisten => {
    readyDone = true;
    return unlisten;
  });

  async function start() {
    if (listening || !canStart()) return false;
    if (!readyDone) await ready;
    clearCountdown();
    setError("");
    const gen = ++activeGen;
    acceptTranscriptGen = gen;
    if (activeSessionId > minSessionId) minSessionId = activeSessionId;
    activeSessionId = 0;
    finalizing = false;
    autoSendAfterFinalize = false;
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
        if (typeof id === "number") invoke("voice_cancel", { sessionId: id }).catch(() => {});
        return false;
      }
      if (typeof id === "number") activeSessionId = id;
      return true;
    } catch (err) {
      if (gen === activeGen) {
        clearCountdown();
        stopVisuals();
        finalizing = false;
        autoSendAfterFinalize = false;
        acceptTranscriptGen = 0;
        activeSessionId = 0;
        setError(String(err));
      }
      return false;
    }
  }

  function stop() {
    clearCountdown();
    autoSendAfterFinalize = false;
    if (!listening) return;
    finalizing = true;
    stopVisuals();
    const sid = activeSessionId || null;
    invoke("voice_stop", sid ? { sessionId: sid } : {}).catch(() => {});
  }

  function cancel() {
    const cancelId = activeSessionId;
    const wasActive = listening || finalizing || countdownActive || acceptTranscriptGen === activeGen;
    if (activeSessionId > minSessionId) minSessionId = activeSessionId;
    activeSessionId = 0;
    activeGen++;
    acceptTranscriptGen = 0;
    finalizing = false;
    autoSendAfterFinalize = false;
    heardSpeech = false;
    clearCountdown();
    stopVisuals();
    if (wasActive && cancelId > 0) {
      invoke("voice_cancel", { sessionId: cancelId }).catch(() => {});
    }
  }

  function toggle() {
    if (listening) stop();
    else start();
  }

  function onPickerChange() {
    if (hasOpenPicker()) {
      autoSendAfterFinalize = false;
      clearCountdown();
    }
  }

  function handleEscape() {
    if (countdownActive || finalizing) {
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

  // Any native user edit (typing, Backspace, Delete, Ctrl+A+Delete, Shift+Enter, paste)
  // immediately cancels voice and drops any pending final transcript.
  textarea.addEventListener("input", () => {
    if (applyingTranscript) return;
    if (listening || finalizing || countdownActive || acceptTranscriptGen === activeGen) {
      cancel();
    }
  });

  textarea.addEventListener("keydown", e => {
    if (e.isComposing || e.keyCode === 229 || e.key === "Escape") return;
    const printable = e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey;
    const editKey = printable || e.key === "Backspace" || e.key === "Delete" || (e.key === "Enter" && e.shiftKey);
    if ((listening || finalizing || countdownActive || acceptTranscriptGen === activeGen) && editKey) {
      cancel();
      return;
    }
    if (countdownActive && e.key !== "Enter" && !["Shift", "Control", "Meta", "Alt"].includes(e.key)) {
      cancel();
    }
  });

  textarea.addEventListener("paste", () => {
    if (listening || finalizing || countdownActive || acceptTranscriptGen === activeGen) cancel();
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
    onPickerChange,
    handleEscape,
    isListening: () => listening,
    isCountingDown: () => countdownActive,
  };
}
