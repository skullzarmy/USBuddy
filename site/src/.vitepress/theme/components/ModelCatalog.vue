<script setup lang="ts">
import { ref, computed } from 'vue';
import modelsData from '../../../.generated/models.json';
import voiceData from '../../../.generated/voice.json';
import siteMeta from '../../../.generated/site-meta.json';

interface LlmModel {
  id: string;
  display_name: string;
  size_bytes: number;
  mmproj_size_bytes: number;
  total_size_bytes: number;
  has_mmproj: boolean;
  profile: string;
  capabilities: string[];
  license_spdx: string;
  gated: boolean;
  source_url: string;
}

interface VoiceModel {
  id: string;
  display_name: string;
  engine: string;
  role: string;
  languages: string[];
  license: string;
  size_bytes: number;
  summary: string;
  url: string;
}

const llms = modelsData as LlmModel[];
const voices = voiceData as VoiceModel[];

const activeTab = ref<'llm' | 'voice'>('llm');
const search = ref('');
const llmFilter = ref<string>('all');
const voiceFilter = ref<string>('all');

const llmFilters = [
  { id: 'all', label: 'All' },
  { id: 'compact', label: 'Under 2 GiB' },
  { id: 'vision', label: 'Vision' },
  { id: 'code', label: 'Coding' },
  { id: 'moe', label: 'MoE' },
  { id: 'uncensored', label: 'Uncensored' },
  { id: 'systemone', label: 'System-1' },
];

const voiceFilters = [
  { id: 'all', label: 'All' },
  { id: 'STT', label: 'Speech-to-Text' },
  { id: 'TTS', label: 'Text-to-Speech' },
  { id: 'Tool Router', label: 'Tool Router' },
];

function formatBytes(bytes: number): string {
  const gib = 1024 ** 3;
  const mib = 1024 ** 2;
  if (bytes >= gib) return `${(bytes / gib).toFixed(2)} GiB`;
  return `${(bytes / mib).toFixed(1)} MiB`;
}

const filteredLlms = computed(() => {
  const q = search.value.trim().toLowerCase();
  return llms.filter((m) => {
    if (llmFilter.value === 'compact' && m.total_size_bytes > 2_000_000_000) return false;
    if (llmFilter.value === 'vision' && !m.has_mmproj && !m.capabilities.includes('vision'))
      return false;
    if (llmFilter.value === 'code' && m.profile !== 'code' && !m.capabilities.includes('code'))
      return false;
    if (
      llmFilter.value === 'moe' &&
      !(m.id.includes('a2b') || m.id.includes('a3b') || m.id.includes('a4b'))
    )
      return false;
    if (
      llmFilter.value === 'uncensored' &&
      m.profile !== 'uncensored' &&
      m.profile !== 'minimally-aligned'
    )
      return false;
    if (llmFilter.value === 'systemone' && !m.capabilities.includes('systemone')) return false;

    if (!q) return true;
    return (
      m.display_name.toLowerCase().includes(q) ||
      m.id.toLowerCase().includes(q) ||
      m.license_spdx.toLowerCase().includes(q) ||
      m.capabilities.some((c) => c.toLowerCase().includes(q))
    );
  });
});

const filteredVoices = computed(() => {
  const q = search.value.trim().toLowerCase();
  return voices.filter((v) => {
    if (voiceFilter.value !== 'all' && v.role !== voiceFilter.value) return false;
    if (!q) return true;
    return (
      v.display_name.toLowerCase().includes(q) ||
      v.id.toLowerCase().includes(q) ||
      v.engine.toLowerCase().includes(q) ||
      v.summary.toLowerCase().includes(q)
    );
  });
});

function rolePillClass(role: string): string {
  if (role === 'STT') return 'usb-pill-blue';
  if (role === 'TTS') return 'usb-pill-green';
  return 'usb-pill-purple';
}
</script>

<template>
  <div class="catalog-wrap">
    <p class="catalog-source-note">
      Generated automatically at build time from
      <code>fixtures/catalog/official.catalog.json</code> ({{ siteMeta.model_count }} LLMs) and
      <code>crates/usbuddy-core/src/voice.rs</code> ({{ siteMeta.voice_model_count }} voice and tool packs).
    </p>

    <div class="catalog-bar">
      <div class="tab-group" role="tablist" aria-label="Catalog categories">
        <button
          id="cat-tab-llm"
          type="button"
          role="tab"
          :aria-selected="activeTab === 'llm'"
          aria-controls="cat-panel-llm"
          class="cat-tab"
          :class="{ active: activeTab === 'llm' }"
          @click="activeTab = 'llm'"
        >
          Language Models ({{ llms.length }})
        </button>
        <button
          id="cat-tab-voice"
          type="button"
          role="tab"
          :aria-selected="activeTab === 'voice'"
          aria-controls="cat-panel-voice"
          class="cat-tab"
          :class="{ active: activeTab === 'voice' }"
          @click="activeTab = 'voice'"
        >
          Voice &amp; Tool Packs ({{ voices.length }})
        </button>
      </div>

      <div class="search-field">
        <label for="catalog-search" class="usb-sr-only">Filter models by name, capability, or license</label>
        <input
          id="catalog-search"
          v-model="search"
          type="search"
          class="cat-search"
          placeholder="Filter by model name, capability, or license..."
        />
      </div>
    </div>

    <div v-if="activeTab === 'llm'" id="cat-panel-llm" role="tabpanel" aria-labelledby="cat-tab-llm">
      <div class="chip-row" role="group" aria-label="Language model filters">
        <button
          v-for="f in llmFilters"
          :key="f.id"
          type="button"
          class="filter-chip"
          :aria-pressed="llmFilter === f.id"
          :class="{ active: llmFilter === f.id }"
          @click="llmFilter = f.id"
        >
          {{ f.label }}
        </button>
        <span class="count-label" aria-live="polite">Showing {{ filteredLlms.length }} of {{ llms.length }}</span>
      </div>

      <div
        class="table-scroll"
        tabindex="0"
        role="region"
        aria-labelledby="llm-table-caption"
      >
        <table class="cat-table llm-table">
          <caption id="llm-table-caption" class="usb-sr-only">
            USBuddy language model catalog
          </caption>
          <thead>
            <tr>
              <th scope="col">Model</th>
              <th scope="col">Capabilities</th>
              <th scope="col">Total Size</th>
              <th scope="col">License</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="m in filteredLlms" :key="m.id">
              <th scope="row" class="cell-primary">
                <div class="model-name">
                  <a v-if="m.source_url" :href="m.source_url" target="_blank" rel="noopener">
                    {{ m.display_name }}
                  </a>
                  <span v-else>{{ m.display_name }}</span>
                </div>
                <div class="model-id">
                  <code>{{ m.id }}</code>
                  <span v-if="m.has_mmproj" class="sidecar-note">
                    + {{ formatBytes(m.mmproj_size_bytes) }} vision/audio projector
                  </span>
                  <span v-if="m.gated" class="usb-pill usb-pill-amber gated-tag">HF token</span>
                </div>
              </th>
              <td data-label="Capabilities">
                <div class="cap-list">
                  <span
                    v-if="m.profile !== 'aligned' && m.profile !== 'code'"
                    class="usb-pill usb-pill-amber"
                  >
                    {{ m.profile }}
                  </span>
                  <span v-if="m.capabilities.includes('systemone')" class="usb-pill usb-pill-purple">
                    system-1
                  </span>
                  <span
                    v-if="m.has_mmproj || m.capabilities.includes('vision')"
                    class="usb-pill usb-pill-blue"
                  >
                    vision
                  </span>
                  <span v-if="m.capabilities.includes('audio')" class="usb-pill usb-pill-green">
                    audio
                  </span>
                  <span
                    v-if="m.profile === 'code' || m.capabilities.includes('code')"
                    class="usb-pill usb-pill-blue"
                  >
                    code
                  </span>
                  <span v-if="m.capabilities.includes('reasoning')" class="usb-pill usb-pill-muted">
                    reasoning
                  </span>
                  <span
                    v-if="
                      m.profile === 'aligned' &&
                      !m.has_mmproj &&
                      !m.capabilities.some((c) =>
                        ['systemone', 'vision', 'audio', 'code', 'reasoning'].includes(c),
                      )
                    "
                    class="usb-pill usb-pill-muted"
                  >
                    general
                  </span>
                </div>
              </td>
              <td data-label="Total Size" class="num-col">{{ formatBytes(m.total_size_bytes) }}</td>
              <td data-label="License">
                <span class="license-txt">{{ m.license_spdx }}</span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <div v-else id="cat-panel-voice" role="tabpanel" aria-labelledby="cat-tab-voice">
      <div class="chip-row" role="group" aria-label="Voice pack filters">
        <button
          v-for="f in voiceFilters"
          :key="f.id"
          type="button"
          class="filter-chip"
          :aria-pressed="voiceFilter === f.id"
          :class="{ active: voiceFilter === f.id }"
          @click="voiceFilter = f.id"
        >
          {{ f.label }}
        </button>
        <span class="count-label" aria-live="polite">Showing {{ filteredVoices.length }} of {{ voices.length }}</span>
      </div>

      <div
        class="table-scroll"
        tabindex="0"
        role="region"
        aria-labelledby="voice-table-caption"
      >
        <table class="cat-table voice-table">
          <caption id="voice-table-caption" class="usb-sr-only">
            USBuddy voice and tool pack catalog
          </caption>
          <thead>
            <tr>
              <th scope="col">Pack</th>
              <th scope="col">Role</th>
              <th scope="col">Engine</th>
              <th scope="col">Size</th>
              <th scope="col">License</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="v in filteredVoices" :key="v.id">
              <th scope="row" class="cell-primary">
                <div class="model-name">
                  <a v-if="v.url" :href="v.url" target="_blank" rel="noopener">
                    {{ v.display_name }}
                  </a>
                  <span v-else>{{ v.display_name }}</span>
                </div>
                <div class="voice-summary">{{ v.summary }}</div>
              </th>
              <td data-label="Role">
                <span class="usb-pill" :class="rolePillClass(v.role)">{{ v.role }}</span>
              </td>
              <td data-label="Engine" class="engine-col">
                <code>{{ v.engine }}</code>
              </td>
              <td data-label="Size" class="num-col">{{ formatBytes(v.size_bytes) }}</td>
              <td data-label="License">
                <span class="license-txt">{{ v.license }}</span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>
  </div>
</template>

<style scoped>
.catalog-wrap {
  margin-top: 16px;
  container: catalog / inline-size;
}

.catalog-source-note {
  color: var(--vp-c-text-2);
  font-size: 0.9rem;
  margin: 0 0 18px;
}

.catalog-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 14px;
}

.tab-group {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

.cat-tab {
  min-block-size: var(--usb-target-min, 40px);
  padding: 8px 14px;
  border-radius: 8px;
  border: 1px solid var(--vp-c-border);
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-2);
  font-size: 0.88rem;
  font-weight: 600;
  cursor: pointer;
}

.cat-tab:hover {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-text-1);
}

.cat-tab.active {
  background: var(--vp-c-brand-soft);
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-text-1);
}

.search-field {
  flex: 1 1 240px;
  max-width: 360px;
  min-width: 0;
}

.cat-search {
  width: 100%;
  min-block-size: var(--usb-target-min, 40px);
  padding: 8px 12px;
  border-radius: 8px;
  border: 1px solid var(--vp-c-border);
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-1);
  font-size: 0.9rem;
}

.cat-search::placeholder {
  color: var(--vp-c-text-3);
}

.cat-search:focus-visible {
  outline: 2px solid var(--vp-c-brand-1);
  outline-offset: 2px;
  border-color: var(--vp-c-brand-1);
}

.chip-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-bottom: 16px;
}

.filter-chip {
  min-block-size: var(--usb-target-min, 36px);
  padding: 6px 12px;
  border-radius: 999px;
  border: 1px solid var(--vp-c-border);
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-2);
  font-size: 0.82rem;
  font-weight: 600;
  cursor: pointer;
}

.filter-chip:hover {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-text-1);
}

.filter-chip.active {
  background: var(--vp-c-brand-soft);
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-brand-1);
}

.count-label {
  margin-left: auto;
  font-size: 0.82rem;
  color: var(--vp-c-text-3);
}

.table-scroll {
  overflow-x: auto;
  container: cat-table / inline-size;
}

.catalog-wrap .cat-table {
  width: 100%;
  border-collapse: collapse;
  display: table;
  margin: 0;
  border: 0;
}

.catalog-wrap .cat-table tr,
.catalog-wrap .cat-table tr:nth-child(2n) {
  background-color: transparent;
  border-top: 0;
}

.catalog-wrap .cat-table th,
.catalog-wrap .cat-table td {
  padding: 12px 10px;
  border: 0;
  border-bottom: 1px solid var(--vp-c-border);
  vertical-align: top;
  text-align: left;
  background-color: transparent;
}

.catalog-wrap .cat-table thead th {
  font-size: 0.78rem;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--vp-c-text-2);
  background-color: var(--vp-c-bg-soft);
}

.cell-primary {
  font-weight: 400;
  background: transparent;
}

.model-name {
  font-weight: 600;
  font-size: 0.94rem;
}

.model-name a {
  color: var(--vp-c-text-1);
  text-decoration: underline;
  text-decoration-color: var(--vp-c-border);
  text-underline-offset: 2px;
}

.model-name a:hover {
  color: var(--vp-c-brand-1);
  text-decoration-color: var(--vp-c-brand-1);
}

.model-id {
  margin-top: 4px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  font-size: 0.78rem;
  color: var(--vp-c-text-3);
}

.model-id code {
  overflow-wrap: anywhere;
}

.sidecar-note {
  color: var(--vp-c-text-2);
}

.gated-tag {
  font-size: 0.7rem;
  padding: 1px 6px;
}

.voice-summary {
  margin-top: 4px;
  font-size: 0.84rem;
  color: var(--vp-c-text-2);
  max-width: 52ch;
  line-height: 1.45;
}

.cap-list {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.engine-col code {
  white-space: nowrap;
}

.num-col {
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
  font-size: 0.88rem;
  color: var(--vp-c-text-1);
}

.license-txt {
  font-size: 0.84rem;
  color: var(--vp-c-text-2);
  white-space: nowrap;
}

@container catalog (inline-size < 640px) {
  .tab-group {
    width: 100%;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .cat-tab {
    font-size: 0.82rem;
    padding: 8px 8px;
    text-align: center;
  }

  .search-field {
    flex: 1 1 100%;
    max-width: none;
  }

  .count-label {
    width: 100%;
    margin-left: 0;
  }
}

/* Stacked card table on narrow screens — zero horizontal scrolling */
@container cat-table (inline-size < 640px) {
  .catalog-wrap .cat-table,
  .catalog-wrap .cat-table thead,
  .catalog-wrap .cat-table tbody,
  .catalog-wrap .cat-table tr,
  .catalog-wrap .cat-table th,
  .catalog-wrap .cat-table td {
    display: block;
    width: 100%;
  }

  .catalog-wrap .cat-table thead {
    display: none;
  }

  .catalog-wrap .cat-table tr,
  .catalog-wrap .cat-table tr:nth-child(2n) {
    margin-bottom: 12px;
    padding: 14px;
    border: 1px solid var(--vp-c-border);
    border-radius: 10px;
    background-color: var(--vp-c-bg-soft);
  }

  .catalog-wrap .cat-table th.cell-primary {
    padding: 0 0 10px;
    border: 0;
    border-bottom: 1px solid var(--vp-c-divider);
    margin-bottom: 10px;
    background-color: transparent;
  }

  .catalog-wrap .cat-table td {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 5px 0;
    border: 0;
    background-color: transparent;
  }

  .catalog-wrap .cat-table td::before {
    content: attr(data-label);
    font-size: 0.74rem;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--vp-c-text-3);
    flex: 0 0 auto;
    padding-top: 2px;
  }

  .cap-list {
    justify-content: flex-end;
  }

  .license-txt {
    white-space: normal;
    text-align: right;
  }
}
</style>
