// USBuddy Browser Side Panel — strictly local (127.0.0.1), activeTab-only,
// bearer-token authenticated against the USBuddy Developer Bridge.

const DEFAULT_BASE_URL = "http://127.0.0.1:8765/v1";
// ~2,000 tokens — fast local prompt evaluation and fits cleanly inside a
// standard 4,096-token chat context without triggering a bridge cold reload.
const MAX_PAGE_CHARS = 8000;

const state = {
  baseUrl: DEFAULT_BASE_URL,
  token: "",
  model: "", // "" = Auto (reuse active chat model immediately)
  activeModel: null,
  models: [],
  pageContext: null, // { title, url, selection, text }
  messages: [], // { role: "user" | "assistant", content: string }
  controller: null,
};

const el = {
  connStatus: document.getElementById("conn-status"),
  settingsPanel: document.getElementById("settings-panel"),
  inputBaseUrl: document.getElementById("input-base-url"),
  inputToken: document.getElementById("input-token"),
  selectModel: document.getElementById("select-model"),
  btnSettings: document.getElementById("btn-settings"),
  btnSaveSettings: document.getElementById("btn-save-settings"),
  btnNewChat: document.getElementById("btn-new-chat"),
  btnReadTab: document.getElementById("btn-read-tab"),
  btnQuickSummarize: document.getElementById("btn-quick-summarize"),
  btnQuickPoints: document.getElementById("btn-quick-points"),
  pageChip: document.getElementById("page-chip"),
  pageChipLabel: document.getElementById("page-chip-label"),
  btnClearPage: document.getElementById("btn-clear-page"),
  messages: document.getElementById("messages"),
  chatForm: document.getElementById("chat-form"),
  chatInput: document.getElementById("chat-input"),
  btnSend: document.getElementById("btn-send"),
  btnStop: document.getElementById("btn-stop"),
  statusNote: document.getElementById("status-note"),
};

function setStatus(text, kind) {
  el.connStatus.textContent = text;
  el.connStatus.className = `status ${kind}`;
}

async function loadSettings() {
  const saved = await chrome.storage.local.get(["baseUrl", "token", "model"]);
  state.baseUrl = (saved.baseUrl || DEFAULT_BASE_URL).replace(/\/+$/, "");
  state.token = saved.token || "";
  state.model = saved.model || "";

  el.inputBaseUrl.value = state.baseUrl;
  el.inputToken.value = state.token;

  if (!state.token) {
    el.settingsPanel.classList.remove("hidden");
    setStatus("Paste bridge token in Setup", "warn");
  } else {
    await refreshModels();
  }
}

async function refreshModels() {
  if (!state.token) {
    setStatus("No bridge token", "warn");
    return false;
  }
  try {
    const r = await fetch(`${state.baseUrl}/models`, {
      headers: { Authorization: `Bearer ${state.token}` },
    });
    if (r.status === 404) {
      setStatus("Turn on Developer bridge in USBuddy", "warn");
      return false;
    }
    if (r.status === 401) {
      setStatus("Invalid bridge token", "disconnected");
      return false;
    }
    if (!r.ok) {
      setStatus(`Bridge error (HTTP ${r.status})`, "disconnected");
      return false;
    }
    const data = await r.json();
    const list = data.data || [];
    const ids = list.map((m) => m.id).filter(Boolean);
    const activeEntry = list.find((m) => m.active === true);
    state.activeModel = activeEntry?.id || null;
    state.models = ids;
    el.selectModel.innerHTML = "";
    if (ids.length === 0) {
      const opt = document.createElement("option");
      opt.value = "";
      opt.textContent = "(no models on stick)";
      el.selectModel.appendChild(opt);
      setStatus("Connected · no models on stick", "warn");
      return true;
    }

    const autoOpt = document.createElement("option");
    autoOpt.value = "";
    autoOpt.textContent = state.activeModel
      ? `Auto (active: ${state.activeModel})`
      : "Auto (use active chat model)";
    el.selectModel.appendChild(autoOpt);

    for (const id of ids) {
      const opt = document.createElement("option");
      opt.value = id;
      opt.textContent = id === state.activeModel ? `${id} (running)` : id;
      el.selectModel.appendChild(opt);
    }
    if (state.model && !ids.includes(state.model)) {
      state.model = "";
      await chrome.storage.local.set({ model: "" });
    }
    el.selectModel.value = state.model;
    if (state.activeModel) {
      setStatus(`Ready · ${state.activeModel} (warm)`, "connected");
    } else {
      setStatus("Connected · standby (starts on send)", "connected");
    }
    return true;
  } catch {
    setStatus("USBuddy stick not connected", "disconnected");
    return false;
  }
}

// Lightweight, zero-clone, single-pass DOM-to-Markdown extractor built for
// local LLM context (Readability/Defuddle-style main-content targeting +
// clean Markdown output for headings, lists, code blocks, tables, and links).
// Runs inside the active tab ONLY when the user clicks Read current tab.
function extractActiveTabContent(maxChars) {
  const SKIP_TAGS = new Set([
    "SCRIPT",
    "STYLE",
    "NOSCRIPT",
    "SVG",
    "CANVAS",
    "IFRAME",
    "TEMPLATE",
    "NAV",
    "FOOTER",
    "ASIDE",
    "FORM",
    "BUTTON",
    "INPUT",
    "SELECT",
    "TEXTAREA",
    "DIALOG",
  ]);
  const NOISE_RE =
    /\b(cookie|consent|banner|sidebar|breadcrumb|pagination|share|social|comment|footer|navbar|menu|modal|popup|advert|promo|subscribe|newsletter)\b/i;

  function isSkipped(el) {
    if (SKIP_TAGS.has(el.tagName)) return true;
    if (el.hidden || el.getAttribute("aria-hidden") === "true") return true;
    if (el.getAttribute("role") === "navigation" || el.getAttribute("role") === "banner") {
      return true;
    }
    if (el.tagName !== "BODY" && el.tagName !== "MAIN" && el.tagName !== "ARTICLE") {
      const idClass = `${el.id || ""} ${typeof el.className === "string" ? el.className : ""}`;
      if (idClass.length > 1 && NOISE_RE.test(idClass)) return true;
    }
    return false;
  }

  // Pick the highest-signal content container without cloning the DOM.
  function pickRoot() {
    const direct = document.querySelector("article, main, [role='main']");
    if (direct && (direct.textContent || "").trim().length > 200) return direct;
    let best = document.body;
    let bestScore = 0;
    for (const candidate of document.querySelectorAll("section, div")) {
      if (isSkipped(candidate)) continue;
      const pCount = candidate.querySelectorAll(":scope > p, :scope > h2, :scope > pre").length;
      if (pCount < 2) continue;
      const len = (candidate.textContent || "").trim().length;
      const score = pCount * 100 + Math.min(len, 20000);
      if (score > bestScore) {
        bestScore = score;
        best = candidate;
      }
    }
    return best || document.body;
  }

  const chunks = [];
  let charCount = 0;

  function push(str) {
    if (!str || charCount >= maxChars) return;
    const remaining = maxChars - charCount;
    const piece = str.length > remaining ? str.slice(0, remaining) : str;
    chunks.push(piece);
    charCount += piece.length;
  }

  function renderTable(table) {
    const rows = Array.from(table.querySelectorAll("tr")).slice(0, 40);
    if (rows.length === 0) return;
    push("\n\n");
    rows.forEach((tr, rIdx) => {
      const cells = Array.from(tr.querySelectorAll("th, td")).map((c) =>
        (c.textContent || "").replace(/\s+/g, " ").trim().replace(/\|/g, "\\|")
      );
      if (cells.length === 0) return;
      push(`| ${cells.join(" | ")} |\n`);
      if (rIdx === 0) {
        push(`| ${cells.map(() => "---").join(" | ")} |\n`);
      }
    });
    push("\n");
  }

  function walk(node) {
    if (charCount >= maxChars) return;
    if (node.nodeType === Node.TEXT_NODE) {
      const t = (node.nodeValue || "").replace(/\s+/g, " ");
      if (t.trim()) push(t);
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    if (isSkipped(node)) return;

    const tag = node.tagName;
    if (/^H[1-6]$/.test(tag)) {
      const level = Number(tag[1]);
      const heading = (node.textContent || "").replace(/\s+/g, " ").trim();
      if (heading) push(`\n\n${"#".repeat(level)} ${heading}\n\n`);
      return;
    }
    if (tag === "PRE") {
      const code = (node.textContent || "").trim();
      if (code) push(`\n\n\`\`\`\n${code}\n\`\`\`\n\n`);
      return;
    }
    if (tag === "CODE") {
      const code = (node.textContent || "").trim();
      if (code) push(`\`${code}\``);
      return;
    }
    if (tag === "TABLE") {
      renderTable(node);
      return;
    }
    if (tag === "LI") {
      push("\n- ");
      for (const child of node.childNodes) walk(child);
      return;
    }
    if (tag === "BLOCKQUOTE") {
      const quote = (node.textContent || "").replace(/\s+/g, " ").trim();
      if (quote) push(`\n\n> ${quote}\n\n`);
      return;
    }
    if (tag === "A") {
      const label = (node.textContent || "").replace(/\s+/g, " ").trim();
      const href = node.getAttribute("href") || "";
      if (!label) return;
      if (href && /^https?:\/\//i.test(href) && href.length < 160) {
        push(`[${label}](${href})`);
      } else {
        push(label);
      }
      return;
    }
    if (tag === "IMG") {
      const alt = (node.getAttribute("alt") || "").trim();
      if (alt.length > 3) push(` [Image: ${alt}] `);
      return;
    }
    if (tag === "BR") {
      push("\n");
      return;
    }

    const isBlock =
      tag === "P" || tag === "DIV" || tag === "SECTION" || tag === "ARTICLE" || tag === "UL" || tag === "OL";
    if (isBlock) push("\n");
    for (const child of node.childNodes) walk(child);
    if (isBlock) push("\n");
  }

  const title = document.title || "";
  const url = location.href || "";
  const selection = (window.getSelection?.()?.toString() || "").trim();
  const root = pickRoot();
  if (root) walk(root);

  const text = chunks
    .join("")
    .replace(/[ \t]+\n/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();

  return { title, url, selection: selection.slice(0, 4000), text };
}

// Ensures we have host permission for `tab.url` before calling executeScript.
// Chrome's `activeTab` grant only covers the tab active when the toolbar icon
// was clicked — switching tabs while the side panel stays open drops it.
// Using optional_host_permissions lets us request per-site access on click
// without asking for blanket `<all_urls>` access at install time.
async function ensureTabOriginPermission(tab) {
  if (!tab.url) return true;
  let originPattern;
  try {
    const parsed = new URL(tab.url);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
      return false;
    }
    originPattern = `${parsed.origin}/*`;
  } catch {
    return false;
  }
  const has = await chrome.permissions.contains({ origins: [originPattern] });
  if (has) return true;
  return await chrome.permissions.request({ origins: [originPattern] });
}

async function readCurrentTab() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!tab?.id) {
    el.statusNote.textContent = "No active tab found.";
    return null;
  }
  if (
    tab.url &&
    (tab.url.startsWith("chrome://") ||
      tab.url.startsWith("chrome-extension://") ||
      tab.url.startsWith("edge://") ||
      tab.url.startsWith("about:"))
  ) {
    el.statusNote.textContent = "Browser internal pages cannot be read.";
    return null;
  }
  try {
    const granted = await ensureTabOriginPermission(tab);
    if (!granted) {
      el.statusNote.textContent = "Site access denied for this tab.";
      return null;
    }
    const [result] = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: extractActiveTabContent,
      args: [MAX_PAGE_CHARS],
    });
    const ctx = result?.result;
    if (!ctx || (!ctx.text && !ctx.selection)) {
      el.statusNote.textContent = "No readable text found on this tab.";
      return null;
    }
    state.pageContext = ctx;
    const approxTokens = Math.max(
      1,
      Math.round((ctx.text.length + ctx.selection.length) / 4)
    );
    const label = ctx.title || ctx.url || "Current tab";
    el.pageChipLabel.textContent = `${label} (~${approxTokens} tok${ctx.selection ? " + selection" : ""})`;
    el.pageChip.classList.remove("hidden");
    el.statusNote.textContent = "Tab loaded in RAM (local only).";
    return ctx;
  } catch (err) {
    el.statusNote.textContent = `Could not read tab: ${err.message}`;
    return null;
  }
}

// Human-in-the-loop insert: writes the drafted reply into the currently
// focused input/textarea/contenteditable on the active tab so the user can
// review and click Send themselves.
function insertTextIntoFocusedElement(text) {
  const active = document.activeElement;
  if (!active) return false;
  if (active.tagName === "TEXTAREA" || active.tagName === "INPUT") {
    const start = active.selectionStart ?? active.value.length;
    const end = active.selectionEnd ?? active.value.length;
    active.value = active.value.slice(0, start) + text + active.value.slice(end);
    active.dispatchEvent(new Event("input", { bubbles: true }));
    active.focus();
    return true;
  }
  if (active.isContentEditable) {
    document.execCommand("insertText", false, text);
    return true;
  }
  return false;
}

async function insertIntoActiveTab(text) {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!tab?.id) return false;
  try {
    const granted = await ensureTabOriginPermission(tab);
    if (!granted) return false;
    const [res] = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: insertTextIntoFocusedElement,
      args: [text],
    });
    return Boolean(res?.result);
  } catch {
    return false;
  }
}

function splitThinking(raw) {
  const start = raw.indexOf("<think>");
  if (start === -1) return { thinking: null, answer: raw, open: false };
  const after = start + "<think>".length;
  const end = raw.indexOf("</think>", after);
  if (end === -1) {
    return {
      thinking: raw.slice(after).trim(),
      answer: raw.slice(0, start).trim(),
      open: true,
    };
  }
  return {
    thinking: raw.slice(after, end).trim(),
    answer: (raw.slice(0, start) + raw.slice(end + "</think>".length)).trim(),
    open: false,
  };
}

function renderMessageElement(msg, isStreaming = false) {
  const div = document.createElement("div");
  div.className = `msg ${msg.role}${msg.error ? " error" : ""}`;

  if (msg.role === "assistant" && !msg.error) {
    const { thinking, answer, open } = splitThinking(msg.content);
    if (thinking !== null) {
      const details = document.createElement("details");
      details.className = "think";
      if (open) details.open = true;
      const summary = document.createElement("summary");
      summary.textContent = open ? "Reasoning…" : "Reasoning";
      const body = document.createElement("div");
      body.textContent = thinking;
      details.appendChild(summary);
      details.appendChild(body);
      div.appendChild(details);
    }
    const textNode = document.createElement("div");
    textNode.textContent = answer || (isStreaming ? "…" : "(empty)");
    div.appendChild(textNode);

    if (!isStreaming && answer.trim()) {
      const actions = document.createElement("div");
      actions.className = "msg-actions";

      const copyBtn = document.createElement("button");
      copyBtn.type = "button";
      copyBtn.className = "btn-mini";
      copyBtn.textContent = "Copy";
      copyBtn.addEventListener("click", async () => {
        await navigator.clipboard.writeText(answer);
        copyBtn.textContent = "Copied";
        setTimeout(() => {
          copyBtn.textContent = "Copy";
        }, 1200);
      });

      const insertBtn = document.createElement("button");
      insertBtn.type = "button";
      insertBtn.className = "btn-mini";
      insertBtn.textContent = "Insert into focused box";
      insertBtn.title = "Inserts this text into whichever input box you clicked on the page";
      insertBtn.addEventListener("click", async () => {
        const ok = await insertIntoActiveTab(answer);
        insertBtn.textContent = ok ? "Inserted" : "Focus a text box first";
        setTimeout(() => {
          insertBtn.textContent = "Insert into focused box";
        }, 1800);
      });

      actions.appendChild(copyBtn);
      actions.appendChild(insertBtn);
      div.appendChild(actions);
    }
  } else {
    div.textContent = msg.content;
  }

  return div;
}

function renderAll(streamingIndex = -1) {
  el.messages.innerHTML = "";
  if (state.messages.length === 0) {
    const empty = document.createElement("div");
    empty.className = "empty-state";
    const p1 = document.createElement("p");
    const strong = document.createElement("strong");
    strong.textContent = "Local browser companion.";
    p1.appendChild(strong);
    const p2 = document.createElement("p");
    p2.textContent =
      "Click Read current tab to share the page you're looking at with the offline model on your USBuddy stick — zero cloud, zero background tracking.";
    empty.appendChild(p1);
    empty.appendChild(p2);
    el.messages.appendChild(empty);
    return;
  }
  state.messages.forEach((m, idx) => {
    el.messages.appendChild(renderMessageElement(m, idx === streamingIndex));
  });
  el.messages.scrollTop = el.messages.scrollHeight;
}

function buildPayloadMessages() {
  const payload = [];
  if (state.pageContext) {
    const ctx = state.pageContext;
    let sys =
      "You are USBuddy, a private offline assistant helping the user with their active browser tab. Answer accurately using the page content below.\n\n" +
      `Page title: ${ctx.title}\nURL: ${ctx.url}\n`;
    if (ctx.selection) {
      sys += `\nUser's highlighted selection:\n"""\n${ctx.selection}\n"""\n`;
    }
    sys += `\nPage text:\n"""\n${ctx.text}\n"""`;
    payload.push({ role: "system", content: sys });
  }
  for (const m of state.messages) {
    if (!m.error && m.content) {
      payload.push({ role: m.role, content: m.content });
    }
  }
  return payload;
}

async function sendPrompt(promptText) {
  const text = promptText.trim();
  if (!text) return;
  if (!state.token) {
    el.settingsPanel.classList.remove("hidden");
    setStatus("Paste bridge token in Setup", "warn");
    return;
  }

  if (state.controller) {
    state.controller.abort();
  }

  state.messages.push({ role: "user", content: text });
  const assistantIdx = state.messages.length;
  state.messages.push({ role: "assistant", content: "" });
  renderAll(assistantIdx);

  const controller = new AbortController();
  state.controller = controller;
  el.btnSend.classList.add("hidden");
  el.btnStop.classList.remove("hidden");
  el.statusNote.textContent = state.activeModel
    ? "Generating locally…"
    : "Loading model on stick (first load takes 10–30s)…";

  try {
    const resp = await fetch(`${state.baseUrl}/chat/completions`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${state.token}`,
      },
      body: JSON.stringify({
        model: state.model || "auto",
        messages: buildPayloadMessages(),
        stream: true,
      }),
      signal: controller.signal,
    });

    if (!resp.ok || !resp.body) {
      const errData = await resp.json().catch(() => ({}));
      const errMsg =
        errData?.error?.message || errData?.error || `HTTP ${resp.status}`;
      throw new Error(errMsg);
    }

    const reader = resp.body.getReader();
    const decoder = new TextDecoder();
    let buf = "";
    let accum = "";

    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      buf += decoder.decode(value, { stream: true });
      for (let idx = buf.indexOf("\n"); idx !== -1; idx = buf.indexOf("\n")) {
        const line = buf.slice(0, idx).trim();
        buf = buf.slice(idx + 1);
        if (!line.startsWith("data:")) continue;
        const data = line.slice(5).trim();
        if (data === "[DONE]") continue;
        try {
          const parsed = JSON.parse(data);
          const delta = parsed.choices?.[0]?.delta?.content;
          if (delta) {
            accum += delta;
            state.messages[assistantIdx].content = accum;
            renderAll(assistantIdx);
          }
        } catch {
          // ignore non-JSON keepalive
        }
      }
    }
    el.statusNote.textContent = "Local only · no cloud";
    if (!state.activeModel) {
      void refreshModels();
    }
  } catch (err) {
    if (err.name === "AbortError") {
      el.statusNote.textContent = "Stopped.";
    } else {
      state.messages[assistantIdx] = {
        role: "assistant",
        content: `Error: ${err.message}`,
        error: true,
      };
      el.statusNote.textContent = "Request failed.";
    }
  } finally {
    state.controller = null;
    el.btnStop.classList.add("hidden");
    el.btnSend.classList.remove("hidden");
    renderAll(-1);
  }
}

// --- Event wiring ---

el.btnSettings.addEventListener("click", () => {
  el.settingsPanel.classList.toggle("hidden");
});

el.btnSaveSettings.addEventListener("click", async () => {
  state.baseUrl = (el.inputBaseUrl.value.trim() || DEFAULT_BASE_URL).replace(
    /\/+$/,
    ""
  );
  state.token = el.inputToken.value.trim();
  state.model = el.selectModel.value;
  await chrome.storage.local.set({
    baseUrl: state.baseUrl,
    token: state.token,
    model: state.model,
  });
  const ok = await refreshModels();
  if (ok) el.settingsPanel.classList.add("hidden");
});

el.selectModel.addEventListener("change", async () => {
  state.model = el.selectModel.value;
  await chrome.storage.local.set({ model: state.model });
  if (state.model) setStatus(`Connected · ${state.model}`, "connected");
});

el.btnNewChat.addEventListener("click", () => {
  state.controller?.abort();
  state.messages = [];
  renderAll(-1);
});

el.btnReadTab.addEventListener("click", async () => {
  await readCurrentTab();
});

el.btnQuickSummarize.addEventListener("click", async () => {
  const ctx = state.pageContext || (await readCurrentTab());
  if (ctx) {
    await sendPrompt("Summarize this page clearly and concisely.");
  }
});

el.btnQuickPoints.addEventListener("click", async () => {
  const ctx = state.pageContext || (await readCurrentTab());
  if (ctx) {
    await sendPrompt("Extract the key points and takeaways from this page as bullet points.");
  }
});

el.btnClearPage.addEventListener("click", () => {
  state.pageContext = null;
  el.pageChip.classList.add("hidden");
  el.statusNote.textContent = "Page detached.";
});

el.btnStop.addEventListener("click", () => {
  state.controller?.abort();
});

el.chatForm.addEventListener("submit", async (e) => {
  e.preventDefault();
  const val = el.chatInput.value;
  el.chatInput.value = "";
  await sendPrompt(val);
});

el.chatInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey) {
    e.preventDefault();
    el.chatForm.requestSubmit();
  }
});

loadSettings();
