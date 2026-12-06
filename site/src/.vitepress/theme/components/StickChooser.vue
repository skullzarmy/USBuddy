<script setup lang="ts">
import { ref, computed } from 'vue';
import { withBase } from 'vitepress';

interface StickProfile {
  id: string;
  label: string;
  badge?: string;
  headline: string;
  hardware: string;
  driveSize: string;
  required: string[];
  optional: string[];
  launchCmd: string;
  docPath: string;
  docLabel: string;
}

const profiles: StickProfile[] = [
  {
    id: 'chat',
    label: 'Chat on the Go',
    headline: 'Private browser chat on any borrowed or air-gapped computer.',
    hardware: '16 GB laptop (8 GB works with 4B models; Metal, CUDA, Vulkan, or CPU)',
    driveSize: '16 GB+ exFAT USB 3.2 stick',
    required: [
      'llama.cpp engine + portable usbuddy-runtime binary',
      'Primary chat LLM (Qwen 3.5 9B with vision, Gemma 4 12B, or Qwen 3.5 4B)',
    ],
    optional: [
      'Whistle STT (16.9 MB) for local browser microphone dictation',
      'Argon2id + XChaCha20 encrypted vault for saved chats',
      'Offline Kiwix .zim knowledge packs (Wikipedia, WikiMed, DevDocs)',
      'Any custom or uncensored .gguf dropped into models/',
    ],
    launchCmd: 'Double-click USBuddy.command (macOS), USBuddy.bat (Windows), or ./USBuddy.sh (Linux)',
    docPath: '/docs/chat-on-the-go',
    docLabel: 'Read the Chat on the Go guide',
  },
  {
    id: 'ha',
    label: 'Home Assistant',
    badge: 'Experimental',
    headline: 'Two local options: lightweight Wyoming STT/TTS voice host on any box, or full GPU LLM + voice over LAN.',
    hardware: 'Voice-Only (STT + TTS): any HAOS box (Pi 4/5, HA Green, Mini PC) or old LAN PC. Full LLM + Voice: discrete GPU (8+ GB VRAM) or Apple Silicon Mac (16+ GB).',
    driveSize: 'Local folder (/opt/usbuddy, no USB stick required) or 32 GB+ USB-C drive',
    required: [
      'usbuddy-runtime + Wyoming STT (Whistle 16 MiB, Whisper, or Moonshine) and TTS (Piper or Kokoro) for Voice-Only mode with HA built-in 50 ms Assist',
      'For local LLM Assist: discrete GPU (CUDA / ROCm / discrete Vulkan) or Apple Silicon Mac + 7B-12B tool-calling model (CPU LLMs are warned against, never blocked)',
    ],
    optional: [
      'Keep "Prefer handling commands locally" ON in HA Voice Assistants so standard commands stay at 50 ms while your GPU LLM handles complex fallback turns',
      'System-1 decision models (Laya text or Liquid d1-omni camera/audio) via companion integration',
      'Optional opt-in Needle 3 tool router (34 MiB, disabled by default)',
    ],
    launchCmd: 'sudo bash contrib/linux-lan/install-ha-service.sh',
    docPath: '/docs/home-assistant',
    docLabel: 'Read the Home Assistant guide',
  },
  {
    id: 'editor',
    label: 'Editor & Local MCP',
    headline: 'Local coding assistant backend and zero-leak privacy tools for cloud agents.',
    hardware: '16 to 32+ GB workstation (enable Q8_0 KV cache for 16k to 32k context)',
    driveSize: '32 to 64 GB+ USB-C NVMe thumb drive',
    required: [
      'llama.cpp engine + usbuddy-runtime with Developer bridge toggled on',
      'Coding model (Qwen 3 Coder 30B-A3B MoE, Devstral Small 2 24B, or Qwen 2.5 Coder 7B)',
    ],
    optional: [
      'OpenAI /v1 and Anthropic /v1/messages bearer-token loopback endpoints on 127.0.0.1:8765',
      'Stdio MCP server (summarize_locally, redact_locally, classify_locally) for Claude Code or Copilot',
      'Unpacked Manifest V3 browser side panel extension (activeTab only)',
    ],
    launchCmd: 'usbuddy-runtime mcp --drive /Volumes/USBUDDY',
    docPath: '/docs/editor-integration',
    docLabel: 'Read the Editor & MCP guide',
  },
  {
    id: 'mimir',
    label: 'Mimir Meetings',
    headline: 'Native Mimir MCP integration inside USBuddy Chat for cloud-free meeting capture and summaries.',
    hardware: '8 to 16 GB+ laptop',
    driveSize: '16 GB+ exFAT stick',
    required: [
      'llama.cpp engine + usbuddy-runtime with built-in Mimir MCP client in USBuddy Chat',
      'Long-context summarizer (Qwen 3.5 9B, Gemma 4 12B, or Qwen 3.5 4B)',
      'Local Mimir (`mimir start --tail --serve` on 127.0.0.1:7331 or `mimir mcp` on PATH)',
    ],
    optional: [
      'Start/stop recording, FTS5 search, live transcript tail, and 1-click Summarize right in USBuddy Chat',
      'Save summaries back into Mimir sessions via `save_summary` over local MCP',
      'On-drive encrypted vault to protect saved meeting notes across sessions',
    ],
    launchCmd: 'mimir start --tail --serve   # then open Mimir Meetings in USBuddy Chat',
    docPath: '/docs/mimir-meetings',
    docLabel: 'Read the Mimir Meetings guide',
  },
];

const selectedId = ref<string>('chat');
const active = computed(() => profiles.find((p) => p.id === selectedId.value) ?? profiles[0]);

function onTabKeydown(event: KeyboardEvent, index: number) {
  let next = index;
  if (event.key === 'ArrowRight' || event.key === 'ArrowDown') {
    next = (index + 1) % profiles.length;
  } else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') {
    next = (index - 1 + profiles.length) % profiles.length;
  } else if (event.key === 'Home') {
    next = 0;
  } else if (event.key === 'End') {
    next = profiles.length - 1;
  } else {
    return;
  }
  event.preventDefault();
  selectedId.value = profiles[next].id;
  const tabEl = document.getElementById(`chooser-tab-${profiles[next].id}`);
  tabEl?.focus();
}
</script>

<template>
  <div class="chooser-wrap">
    <div class="chooser-tabs" role="tablist" aria-label="Choose your USBuddy setup">
      <button
        v-for="(p, idx) in profiles"
        :id="`chooser-tab-${p.id}`"
        :key="p.id"
        type="button"
        role="tab"
        :aria-selected="selectedId === p.id"
        :aria-controls="`chooser-panel-${p.id}`"
        :tabindex="selectedId === p.id ? 0 : -1"
        class="chooser-tab"
        :class="{ active: selectedId === p.id }"
        @click="selectedId = p.id"
        @keydown="onTabKeydown($event, idx)"
      >
        <span>{{ p.label }}</span>
        <span v-if="p.badge" class="usb-pill usb-pill-amber tab-badge">{{ p.badge }}</span>
      </button>
    </div>

    <div
      :id="`chooser-panel-${active.id}`"
      class="chooser-panel"
      role="tabpanel"
      :aria-labelledby="`chooser-tab-${active.id}`"
    >
      <div class="panel-top">
        <div class="panel-heading">
          <h3>{{ active.label }}</h3>
          <p class="panel-headline">{{ active.headline }}</p>
        </div>
        <a class="panel-link" :href="withBase(active.docPath)">{{ active.docLabel }} →</a>
      </div>

      <div class="meta-strip">
        <div>
          <span class="meta-key">Target hardware</span>
          <span class="meta-val">{{ active.hardware }}</span>
        </div>
        <div>
          <span class="meta-key">Recommended storage</span>
          <span class="meta-val">{{ active.driveSize }}</span>
        </div>
      </div>

      <div class="recipe-cols">
        <div class="recipe-box">
          <div class="recipe-head">
            <span class="usb-pill usb-pill-blue">Required</span>
            <span>Core parts</span>
          </div>
          <ul>
            <li v-for="item in active.required" :key="item">{{ item }}</li>
          </ul>
        </div>
        <div class="recipe-box">
          <div class="recipe-head">
            <span class="usb-pill usb-pill-muted">Optional</span>
            <span>Add-ons you can toggle in Guided Mode</span>
          </div>
          <ul>
            <li v-for="item in active.optional" :key="item">{{ item }}</li>
          </ul>
        </div>
      </div>

      <div class="launch-bar">
        <span class="meta-key">Launch</span>
        <code>{{ active.launchCmd }}</code>
        <a
          v-if="active.id === 'ha'"
          class="ha-my-btn"
          href="https://my.home-assistant.io/redirect/supervisor_add_addon_repository/?repository_url=https%3A%2F%2Fgithub.com%2Fskullzarmy%2FUSBuddy"
          target="_blank"
          rel="noopener"
        >
          <img
            src="https://my.home-assistant.io/badges/supervisor_add_addon_repository.svg"
            alt="Add USBuddy Add-on Repository to Home Assistant"
          />
        </a>
      </div>
    </div>
  </div>
</template>

<style scoped>
.chooser-wrap {
  margin-top: 12px;
  container: chooser / inline-size;
}

.chooser-tabs {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-bottom: 14px;
}

.chooser-tab {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  min-block-size: var(--usb-target-min, 40px);
  padding: 8px 14px;
  border-radius: 9px;
  border: 1px solid var(--vp-c-border);
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-2);
  font-size: 0.9rem;
  font-weight: 600;
  cursor: pointer;
  transition: border-color 0.15s, background 0.15s, color 0.15s;
}

.chooser-tab:hover {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-text-1);
}

.chooser-tab.active {
  background: var(--vp-c-brand-soft);
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-text-1);
}

.tab-badge {
  font-size: 0.7rem;
  padding: 1px 7px;
}

.chooser-panel {
  background: var(--vp-c-bg-soft);
  border: 1px solid var(--vp-c-border);
  border-radius: 14px;
  padding: 24px;
  min-width: 0;
}

.panel-top {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
  margin-bottom: 18px;
}

.panel-heading {
  flex: 1 1 260px;
  min-width: 0;
}

.panel-top h3 {
  margin: 0 0 4px;
  font-size: 1.2rem;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.panel-headline {
  margin: 0;
  color: var(--vp-c-text-2);
  font-size: 0.95rem;
  line-height: 1.5;
}

.panel-link {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-block-size: var(--usb-target-min, 40px);
  padding: 8px 16px;
  border-radius: 8px;
  background: var(--vp-button-brand-bg);
  color: var(--vp-button-brand-text) !important;
  font-size: 0.87rem;
  font-weight: 600;
  text-decoration: none;
  white-space: nowrap;
}

.panel-link:hover {
  background: var(--vp-button-brand-hover-bg);
}

.meta-strip {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(240px, 100%), 1fr));
  gap: 12px;
  padding: 12px 14px;
  border-radius: 9px;
  background: var(--vp-c-bg);
  border: 1px solid var(--vp-c-border);
  margin-bottom: 16px;
}

.meta-key {
  display: block;
  font-size: 0.74rem;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--vp-c-text-3);
  margin-bottom: 2px;
}

.meta-val {
  font-size: 0.88rem;
  color: var(--vp-c-text-1);
  line-height: 1.45;
}

.recipe-cols {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(280px, 100%), 1fr));
  gap: 14px;
  margin-bottom: 16px;
}

.recipe-box {
  background: var(--vp-c-bg);
  border: 1px solid var(--vp-c-border);
  border-radius: 10px;
  padding: 14px 16px;
  min-width: 0;
}

.recipe-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  font-size: 0.86rem;
  font-weight: 600;
  color: var(--vp-c-text-1);
  margin-bottom: 10px;
}

.recipe-box ul {
  margin: 0;
  padding-left: 18px;
  color: var(--vp-c-text-2);
  font-size: 0.88rem;
  line-height: 1.55;
}

.recipe-box li + li {
  margin-top: 6px;
}

.launch-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  padding: 12px 14px;
  border-radius: 9px;
  background: var(--vp-c-bg);
  border: 1px solid var(--vp-c-border);
  min-width: 0;
}

.launch-bar .meta-key {
  margin-bottom: 0;
}

.launch-bar code {
  font-size: 0.84rem;
  color: var(--usb-code-fg);
  background: transparent;
  padding: 0;
  overflow-wrap: anywhere;
  min-width: 0;
  flex: 1 1 200px;
}

.ha-my-btn {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
}

.ha-my-btn img {
  height: 32px;
  max-width: 100%;
  display: block;
}

@container chooser (inline-size < 560px) {
  .chooser-tabs {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .chooser-tab {
    flex-wrap: wrap;
    padding: 10px 10px;
    font-size: 0.84rem;
    text-align: center;
    gap: 4px;
  }

  .chooser-panel {
    padding: 16px;
    border-radius: 12px;
  }

  .panel-link {
    width: 100%;
    white-space: normal;
    text-align: center;
  }

  .ha-my-btn {
    margin-left: 0;
  }
}
</style>
