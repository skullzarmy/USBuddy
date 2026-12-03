#!/usr/bin/env node
/**
 * Shared-source bridge for the USBuddy GitHub Pages site.
 *
 * Keeps the website 100% in sync with the repository without committing
 * duplicate Markdown files, model tables, or image assets:
 *   1. Mirrors ../docs/*.md -> site/src/docs/<slug>.md while rewriting
 *      relative doc and repository links so both GitHub and VitePress resolve
 *      cleanly with zero dead links.
 *   2. Extracts live catalog data from ../fixtures/catalog/official.catalog.json
 *      and ../crates/usbuddy-core/src/voice.rs plus workspace version from
 *      ../Cargo.toml into site/src/.generated/*.json.
 *   3. Mirrors ../assets/icon.png -> site/src/public/icon.png.
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const SITE_ROOT = path.resolve(__dirname, '..');
const REPO_ROOT = path.resolve(SITE_ROOT, '..');
const REPO_BLOB = 'https://github.com/skullzarmy/USBuddy/blob/main';

const DOC_MAP = {
  'GETTING-STARTED.md': 'getting-started',
  'CHAT-ON-THE-GO.md': 'chat-on-the-go',
  'HOME-ASSISTANT.md': 'home-assistant',
  'EDITOR-INTEGRATION.md': 'editor-integration',
  'MIMIR-MEETINGS.md': 'mimir-meetings',
  'ARCHITECTURE.md': 'architecture',
  'FOOTPRINT.md': 'footprint',
  'VERIFICATION.md': 'verification',
  'CATALOG-SPEC.md': 'catalog-spec',
};

const ROOT_DOC_MAP = {
  'CONTRIBUTING.md': 'contributing',
  'SECURITY.md': 'security',
};

const ROOT_GITHUB_FILES = new Set(['README.md', 'LICENSE', 'NOTICE', 'CODE_OF_CONDUCT.md']);

function ensureDir(dir) {
  fs.mkdirSync(dir, { recursive: true });
}

function rewriteDocLinks(markdown, { isRootDoc = false } = {}) {
  // Rewrite markdown links so both GitHub and VitePress resolve cleanly with zero dead links:
  // - Doc references (`VERIFICATION.md#section`, `docs/ARCHITECTURE.md`) -> `/docs/<slug>#section`
  // - Root community doc references (`CONTRIBUTING.md`, `SECURITY.md`) -> `/docs/<slug>`
  // - Repo links (`../schemas/...`, `LICENSE`, `CODE_OF_CONDUCT.md`) -> GitHub blob URL
  return markdown.replace(/\]\(([^)]+)\)/g, (full, target) => {
    if (
      target.startsWith('http://') ||
      target.startsWith('https://') ||
      target.startsWith('#') ||
      target.startsWith('mailto:')
    ) {
      return full;
    }

    const [rawPath, hash = ''] = target.split('#');
    const suffix = hash ? `#${hash}` : '';

    // Check canonical doc references (`FOOTPRINT.md`, `./ARCHITECTURE.md`, `docs/VERIFICATION.md`)
    const baseName = path.basename(rawPath);
    if (DOC_MAP[baseName] && !rawPath.includes('extensions/')) {
      return `](/docs/${DOC_MAP[baseName]}${suffix})`;
    }
    if (ROOT_DOC_MAP[baseName]) {
      return `](/docs/${ROOT_DOC_MAP[baseName]}${suffix})`;
    }

    // Rewrite relative parent repo paths (`../schemas/...`, `../integrations/...`) to GitHub
    if (rawPath.startsWith('../')) {
      const repoRel = rawPath.replace(/^\.\.\//, '');
      return `](${REPO_BLOB}/${repoRel}${suffix})`;
    }

    // Rewrite root-doc links to repo root files (`README.md`, `LICENSE`, `CODE_OF_CONDUCT.md`)
    if (isRootDoc && ROOT_GITHUB_FILES.has(rawPath)) {
      return `](${REPO_BLOB}/${rawPath}${suffix})`;
    }

    return full;
  });
}

function syncDocs() {
  const srcDocsDir = path.join(REPO_ROOT, 'docs');
  const outDocsDir = path.join(SITE_ROOT, 'src', 'docs');
  fs.rmSync(outDocsDir, { recursive: true, force: true });
  ensureDir(outDocsDir);

  let count = 0;
  for (const [fileName, slug] of Object.entries(DOC_MAP)) {
    const srcPath = path.join(srcDocsDir, fileName);
    if (!fs.existsSync(srcPath)) {
      throw new Error(`Expected canonical doc missing: ${srcPath}`);
    }
    const raw = fs.readFileSync(srcPath, 'utf8');
    const transformed = rewriteDocLinks(raw);
    fs.writeFileSync(path.join(outDocsDir, `${slug}.md`), transformed, 'utf8');
    count += 1;
  }

  for (const [fileName, slug] of Object.entries(ROOT_DOC_MAP)) {
    const srcPath = path.join(REPO_ROOT, fileName);
    if (!fs.existsSync(srcPath)) {
      throw new Error(`Expected canonical root doc missing: ${srcPath}`);
    }
    const raw = fs.readFileSync(srcPath, 'utf8');
    const transformed = rewriteDocLinks(raw, { isRootDoc: true });
    fs.writeFileSync(path.join(outDocsDir, `${slug}.md`), transformed, 'utf8');
    count += 1;
  }

  return count;
}

function parseWorkspaceVersion() {
  const cargoToml = fs.readFileSync(path.join(REPO_ROOT, 'Cargo.toml'), 'utf8');
  const match = cargoToml.match(/\[workspace\.package\][\s\S]*?version\s*=\s*"([^"]+)"/);
  if (!match) {
    throw new Error('Could not parse workspace version from Cargo.toml');
  }
  return match[1];
}

function parseVoiceModels() {
  const voiceRs = fs.readFileSync(
    path.join(REPO_ROOT, 'crates', 'usbuddy-core', 'src', 'voice.rs'),
    'utf8',
  );
  const blocks = voiceRs.split('VoiceModelSpec {').slice(1);
  const models = [];

  for (const block of blocks) {
    const end = block.indexOf('},');
    if (end === -1) continue;
    const body = block.slice(0, end);

    const strField = (name) => {
      const m = body.match(new RegExp(`${name}:\\s*"([^"]*)"`));
      return m ? m[1] : '';
    };
    const id = strField('id');
    if (!id) continue;

    const engineMatch = body.match(/engine:\s*VoiceEngineKind::(\w+)/);
    const roleMatch = body.match(/role:\s*VoiceRole::(\w+)/);
    const sizeMatch = body.match(/size_bytes:\s*([0-9_]+)/);
    const langsMatch = body.match(/languages:\s*&\[([^\]]*)\]/);

    const engineMap = {
      Whistle: 'whistle (libcactus)',
      WhisperCpp: 'whisper.cpp',
      Piper: 'piper',
      SherpaOnnx: 'sherpa-onnx',
    };
    const roleMap = {
      Stt: 'STT',
      Tts: 'TTS',
      ToolRouter: 'Tool Router',
    };

    const languages = langsMatch
      ? [...langsMatch[1].matchAll(/"([^"]+)"/g)].map((m) => m[1])
      : [];

    models.push({
      id,
      display_name: strField('display_name'),
      engine: engineMap[engineMatch?.[1]] || engineMatch?.[1] || 'unknown',
      role: roleMap[roleMatch?.[1]] || roleMatch?.[1] || 'unknown',
      languages,
      license: strField('license'),
      size_bytes: sizeMatch ? Number(sizeMatch[1].replaceAll('_', '')) : 0,
      summary: strField('summary'),
      url: strField('url'),
    });
  }

  if (models.length < 10) {
    throw new Error(`Expected >= 10 voice models parsed from voice.rs, found ${models.length}`);
  }
  return models;
}

function generateData() {
  const outDir = path.join(SITE_ROOT, 'src', '.generated');
  ensureDir(outDir);

  const version = parseWorkspaceVersion();
  const catalogRaw = JSON.parse(
    fs.readFileSync(path.join(REPO_ROOT, 'fixtures', 'catalog', 'official.catalog.json'), 'utf8'),
  );

  const models = catalogRaw.models.map((m) => ({
    id: m.id,
    display_name: m.display_name,
    size_bytes: m.size_bytes,
    mmproj_size_bytes: m.mmproj?.size_bytes ?? 0,
    total_size_bytes: m.size_bytes + (m.mmproj?.size_bytes ?? 0),
    has_mmproj: Boolean(m.mmproj),
    profile: m.profile,
    capabilities: m.capabilities ?? [],
    license_spdx: m.license?.spdx ?? 'Unknown',
    gated: Boolean(m.auth),
    source_url: m.source?.url ?? '',
  }));

  const voiceModels = parseVoiceModels();

  fs.writeFileSync(
    path.join(outDir, 'site-meta.json'),
    JSON.stringify(
      {
        version,
        catalog_generated_at: catalogRaw.generated_at ?? null,
        model_count: models.length,
        voice_model_count: voiceModels.length,
      },
      null,
      2,
    ),
    'utf8',
  );
  fs.writeFileSync(path.join(outDir, 'models.json'), JSON.stringify(models, null, 2), 'utf8');
  fs.writeFileSync(path.join(outDir, 'voice.json'), JSON.stringify(voiceModels, null, 2), 'utf8');

  return { version, modelCount: models.length, voiceCount: voiceModels.length };
}

function syncAssets() {
  const pubDir = path.join(SITE_ROOT, 'src', 'public');
  ensureDir(pubDir);
  fs.copyFileSync(path.join(REPO_ROOT, 'assets', 'icon.png'), path.join(pubDir, 'icon.png'));
}

const docCount = syncDocs();
const { version, modelCount, voiceCount } = generateData();
syncAssets();
console.log(
  `[prepare-content] synced ${docCount} docs, ${modelCount} LLMs, ${voiceCount} voice packs (v${version})`,
);
