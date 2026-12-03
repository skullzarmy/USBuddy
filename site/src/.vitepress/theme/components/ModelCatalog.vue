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
      <div class="tab-group">
        <button
          type="button"
          class="cat-tab"
          :class="{ active: activeTab === 'llm' }"
          @click="activeTab = 'llm'"
        >
          Language Models ({{ llms.length }})
        </button>
        <button
          type="button"
          class="cat-tab"
          :class="{ active: activeTab === 'voice' }"
          @click="activeTab = 'voice'"
        >
          Voice &amp; Tool Packs ({{ voices.length }})
        </button>
      </div>

      <input
        v-model="search"
        type="search"
        class="cat-search"
        placeholder="Filter by model name, capability, or license..."
      />
    </div>

    <div v-if="activeTab === 'llm'">
      <div class="chip-row">
        <button
          v-for="f in llmFilters"
          :key="f.id"
          type="button"
          class="filter-chip"
          :class="{ active: llmFilter === f.id }"
          @click="llmFilter = f.id"
        >
          {{ f.label }}
        </button>
        <span class="count-label">Showing {{ filteredLlms.length }} of {{ llms.length }}</span>
      </div>

      <div class="table-scroll">
        <table class="cat-table">
          <thead>
            <tr>
              <th>Model</th>
              <th>Capabilities</th>
              <th>Total Size</th>
              <th>License</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="m in filteredLlms" :key="m.id">
              <td>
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
              </td>
              <td>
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
                </div>
              </td>
              <td class="num-col">{{ formatBytes(m.total_size_bytes) }}</td>
              <td>
                <span class="license-txt">{{ m.license_spdx }}</span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <div v-else>
      <div class="chip-row">
        <button
          v-for="f in voiceFilters"
          :key="f.id"
          type="button"
          class="filter-chip"
          :class="{ active: voiceFilter === f.id }"
          @click="voiceFilter = f.id"
        >
          {{ f.label }}
        </button>
        <span class="count-label">Showing {{ filteredVoices.length }} of {{ voices.length }}</span>
      </div>

      <div class="table-scroll">
        <table class="cat-table">
          <thead>
            <tr>
              <th>Pack</th>
              <th>Role</th>
              <th>Engine</th>
              <th>Size</th>
              <th>License</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="v in filteredVoices" :key="v.id">
              <td>
                <div class="model-name">
                  <a v-if="v.url" :href="v.url" target="_blank" rel="noopener">
                    {{ v.display_name }}
                  </a>
                  <span v-else>{{ v.display_name }}</span>
                </div>
                <div class="voice-summary">{{ v.summary }}</div>
              </td>
              <td>
                <span class="usb-pill" :class="rolePillClass(v.role)">{{ v.role }}</span>
              </td>
              <td class="engine-col">
                <code>{{ v.engine }}</code>
              </td>
              <td class="num-col">{{ formatBytes(v.size_bytes) }}</td>
              <td>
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
  margin-bottom: 12px;
}

.tab-group {
  display: inline-flex;
  gap: 6px;
}

.cat-tab {
  padding: 8px 14px;
  border-radius: 8px;
  border: 1px solid var(--vp-c-border);
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-2);
  font-size: 0.88rem;
  font-weight: 600;
  cursor: pointer;
}

.cat-tab.active {
  background: rgba(91, 140, 255, 0.14);
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-text-1);
}

.cat-search {
  min-width: 260px;
  flex: 1 1 260px;
  max-width: 360px;
  padding: 8px 12px;
  border-radius: 8px;
  border: 1px solid var(--vp-c-border);
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-1);
  font-size: 0.88rem;
}

.cat-search:focus {
  outline: none;
  border-color: var(--vp-c-brand-1);
}

.chip-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 7px;
  margin-bottom: 14px;
}

.filter-chip {
  padding: 4px 11px;
  border-radius: 999px;
  border: 1px solid var(--vp-c-border);
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-2);
  font-size: 0.8rem;
  font-weight: 500;
  cursor: pointer;
}

.filter-chip.active {
  background: rgba(91, 140, 255, 0.14);
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-brand-1);
}

.count-label {
  margin-left: auto;
  font-size: 0.8rem;
  color: var(--vp-c-text-3);
}

.table-scroll {
  overflow-x: auto;
}

.cat-table {
  width: 100%;
  border-collapse: collapse;
  display: table;
  margin: 0;
}

.cat-table th,
.cat-table td {
  padding: 12px 10px;
  border-bottom: 1px solid var(--vp-c-border);
  vertical-align: top;
  text-align: left;
}

.cat-table th {
  font-size: 0.78rem;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--vp-c-text-3);
  background: var(--vp-c-bg-soft);
}

.model-name {
  font-weight: 600;
  font-size: 0.92rem;
}

.model-name a {
  color: var(--vp-c-text-1);
  text-decoration: none;
}

.model-name a:hover {
  color: var(--vp-c-brand-2);
  text-decoration: underline;
}

.model-id {
  margin-top: 3px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  font-size: 0.78rem;
  color: var(--vp-c-text-3);
}

.sidecar-note {
  color: var(--vp-c-text-2);
}

.gated-tag {
  font-size: 0.7rem;
  padding: 1px 6px;
}

.voice-summary {
  margin-top: 3px;
  font-size: 0.82rem;
  color: var(--vp-c-text-2);
  max-width: 52ch;
  line-height: 1.45;
}

.cap-list {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
}

.engine-col code {
  white-space: nowrap;
}

.num-col {
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
  font-size: 0.86rem;
  color: var(--vp-c-text-1);
}

.license-txt {
  font-size: 0.82rem;
  color: var(--vp-c-text-2);
  white-space: nowrap;
}
</style>
