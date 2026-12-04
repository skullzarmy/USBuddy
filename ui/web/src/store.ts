import { create } from "zustand";
import {
    type BridgeInfo,
    type ChatMessage,
    type ChatSummary,
    type KvCacheType,
    type PromptPreset,
    type RuntimeStatus,
    type SessionDocSummary,
    clearSessionFilesApi,
    deleteChatApi,
    deleteSessionFileApi,
    enableVaultApi,
    fetchBridge,
    fetchChat,
    fetchChats,
    fetchPrefs,
    fetchPrompts,
    fetchSessionFiles,
    fetchStatus,
    fetchVault,
    generateChatTitle,
    launchModel,
    lockVaultApi,
    newUuid,
    putBridge,
    putChat,
    putPrefs,
    rotateBridgeToken,
    shutdown,
    stopModel,
    streamChatCompletion,
    toModelMessages,
    unlockVaultApi,
    uploadSessionFileApi,
} from "./lib/api";
import type { ArchMeta } from "./lib/api";
import {
    type MimirStatus,
    attachMimirLiveApi,
    attachMimirSessionApi,
    fetchMimirStatus,
} from "./lib/mimir";

export interface ActiveMimirSession {
    id: string;
    title: string;
    docId: string;
    isLive?: boolean;
}

export interface UiModel {
    id: string;
    label: string;
    profile: string;
    sizeBytes: number;
    arch: ArchMeta | null;
}

export interface UiMessage extends ChatMessage {
    /// Local-only render key; not sent to the model or persisted.
    key: string;
    /// Set on the assistant bubble while its tokens are still arriving.
    streaming?: boolean;
    /// Display-only text shown when content is empty (e.g. "(stopped)").
    /// Never sent to the model or persisted.
    placeholder?: string;
    /// Non-fatal stream error to render under the partial content.
    error?: string;
}

interface AppStore {
    // --- runtime status ---
    status: RuntimeStatus | null;
    statusLine: string;
    models: UiModel[];
    selectedModelId: string | null;
    contextTokens: number;
    llamaRunning: boolean;
    launching: boolean;
    launchStatus: string;
    /// RAM band of the most recent successful launch, for the status dot.
    launchBand: "green" | "yellow" | "red" | null;
    sidebarOpen: boolean;
    shutdownMessage: string | null;

    // --- chat ---
    messages: UiMessage[];
    streaming: boolean;

    // --- persistence ---
    saveChats: boolean;
    savedChats: ChatSummary[];
    currentChatId: string | null;

    // --- editor bridge ---
    /// null until /api/bridge has answered (or if it never does).
    bridge: BridgeInfo | null;
    bridgePanelOpen: boolean;

    // --- native Mimir MCP integration ---
    mimirStatus: MimirStatus | null;
    mimirPanelOpen: boolean;
    activeMimirSession: ActiveMimirSession | null;

    // --- vault, diagnostics, presets, session RAG, offline knowledge ---
    kvCacheType: KvCacheType;
    speculativeDecoding: boolean;
    vaultEnabled: boolean;
    vaultUnlocked: boolean;
    prompts: PromptPreset[];
    selectedPromptId: string;
    sessionFiles: SessionDocSummary[];
    useKnowledge: boolean;
    tokensPerSec: number | null;
    prefsChangedSinceLaunch: boolean;

    // --- actions ---
    boot: () => Promise<void>;
    selectModel: (id: string) => void;
    setContextTokens: (n: number) => void;
    toggleSidebar: () => void;
    launch: () => Promise<void>;
    stop: () => Promise<void>;
    send: (text: string) => Promise<void>;
    editAndResend: (key: string, newText: string) => Promise<void>;
    regenerate: (key: string) => Promise<void>;
    stopGeneration: () => void;
    newChat: () => Promise<void>;
    loadChat: (id: string) => Promise<void>;
    deleteChat: (id: string) => Promise<void>;
    setSaveChats: (save: boolean) => Promise<void>;
    setKvCacheType: (kv: KvCacheType) => Promise<void>;
    setSpeculativeDecoding: (enabled: boolean) => Promise<void>;
    enableVault: (passphrase: string) => Promise<void>;
    unlockVault: (passphrase: string) => Promise<void>;
    lockVault: () => Promise<void>;
    selectPrompt: (id: string) => void;
    attachFile: (file: File) => Promise<void>;
    removeSessionFile: (id: string) => Promise<void>;
    clearSessionFiles: () => Promise<void>;
    setUseKnowledge: (use: boolean) => void;
    setBridgeEnabled: (enabled: boolean) => Promise<void>;
    setHaEnabled: (enabled: boolean) => Promise<void>;
    setBridgeCtxTokens: (tokens: number) => Promise<void>;
    rotateBridgeKey: () => Promise<void>;
    setBridgePanelOpen: (open: boolean) => void;
    refreshMimirStatus: () => Promise<MimirStatus>;
    setMimirPanelOpen: (open: boolean) => void;
    attachMimirSession: (sessionId: string, title?: string) => Promise<void>;
    attachMimirLive: () => Promise<void>;
    summarizeMimirSession: (sessionId: string, title?: string) => Promise<void>;
    clearActiveMimirSession: () => Promise<void>;
    quit: (eject: boolean) => Promise<void>;
}

// Streaming internals kept outside the store: an AbortController and the
// in-flight promise aren't state the UI renders, and mutating them must
// never trigger re-renders.
let inflight: AbortController | null = null;
let activeStream: Promise<void> | null = null;
let currentChatCreatedAt = 0;
let currentChatAiTitled = false;

function buildModels(status: RuntimeStatus): UiModel[] {
    const catalog = status.models.map((m, i) => ({
        id: m.id,
        label: m.display_name,
        profile: m.profile,
        sizeBytes: m.size_bytes,
        arch: status.catalog_arch_meta?.[i] ?? null,
    }));
    const dropIns = status.drop_in_models.map((d) => ({
        id: (d.path.split(/[\\/]/).pop() ?? d.display_name).replace(/\.gguf$/i, ""),
        label: d.display_name,
        profile: d.profile,
        sizeBytes: d.size_bytes || 0,
        arch: d.arch_meta ?? null,
    }));
    return [...catalog, ...dropIns];
}

async function abortActiveStream() {
    if (inflight) {
        inflight.abort();
        try {
            await activeStream;
        } catch {
            /* handled inside the stream runner */
        }
    }
}

export const useAppStore = create<AppStore>((set, get) => {
    async function persistCurrentChat(): Promise<void> {
        const { saveChats, messages, selectedModelId, currentChatId, llamaRunning } = get();
        if (!saveChats) return;
        const history = messages.filter((m) => !m.streaming);
        if (history.length === 0) return;

        const now = Math.floor(Date.now() / 1000);
        let chatId = currentChatId;
        if (!chatId) {
            chatId = newUuid();
            currentChatCreatedAt = now;
            set({ currentChatId: chatId });
        }
        const firstUser = history.find((m) => m.role === "user");
        // Initial title is a naive slice — gives the sidebar something to show
        // immediately while the AI title call (below) runs out of band.
        const fallbackTitle = (firstUser?.content || "Untitled").slice(0, 80).replace(/\s+/g, " ").trim();

        const record = (title: string) => ({
            id: chatId as string,
            title,
            model_id: selectedModelId,
            created_epoch_secs: currentChatCreatedAt,
            updated_epoch_secs: now,
            messages: history.map((m) => ({ role: m.role, content: m.content })),
        });

        const bumpSidebar = (title: string) => {
            const filtered = get().savedChats.filter((c) => c.id !== chatId);
            set({
                savedChats: [
                    { id: chatId as string, title, model_id: selectedModelId, updated_epoch_secs: now },
                    ...filtered,
                ],
            });
        };

        if (await putChat(record(fallbackTitle))) bumpSidebar(fallbackTitle);

        // Upgrade the placeholder title asynchronously with a small model call —
        // once per chat, only when llama is up and there's something to summarize.
        if (!currentChatAiTitled && llamaRunning && firstUser?.content) {
            currentChatAiTitled = true;
            const aiTitle = await generateChatTitle(selectedModelId, firstUser.content);
            if (aiTitle && get().currentChatId === chatId && get().saveChats) {
                if (await putChat(record(aiTitle))) bumpSidebar(aiTitle);
            }
        }
    }

    async function runStream(): Promise<void> {
        const { selectedModelId } = get();
        const key = newUuid();
        set((s) => ({
            streaming: true,
            messages: [...s.messages, { key, role: "assistant", content: "", streaming: true }],
        }));

        const controller = new AbortController();
        inflight = controller;

        const patchBubble = (patch: Partial<UiMessage>) =>
            set((s) => ({
                messages: s.messages.map((m) => (m.key === key ? { ...m, ...patch } : m)),
            }));

        let accum = "";
        try {
            const { prompts, selectedPromptId, useKnowledge } = get();
            const preset = prompts.find((p) => p.id === selectedPromptId);
            const history = get().messages.filter((m) => !m.streaming);
            const payload = toModelMessages(history.map((m) => ({ role: m.role, content: m.content })));
            if (preset?.system_prompt.trim()) {
                payload.unshift({ role: "system", content: preset.system_prompt.trim() });
            }
            accum = await streamChatCompletion(
                selectedModelId,
                payload,
                controller.signal,
                (acc) => {
                    accum = acc;
                    patchBubble({ content: acc });
                },
                {
                    useKnowledge,
                    onTokPerSec: (tps) => set({ tokensPerSec: tps }),
                },
            );
            patchBubble({ content: accum, placeholder: "(empty response)", streaming: false });
        } catch (err) {
            const e = err as Error;
            if (e.name === "AbortError") {
                patchBubble({ content: accum, placeholder: "_(stopped)_", streaming: false });
            } else {
                patchBubble({ content: accum, streaming: false, error: e.message || String(e) });
            }
        } finally {
            inflight = null;
            set({ streaming: false });
            // The bubble keeps whatever the assistant produced so the next turn
            // keeps its context — even if the user hit Stop or the stream errored.
            await persistCurrentChat();
        }
    }

    return {
        status: null,
        statusLine: "Loading…",
        models: [],
        selectedModelId: null,
        contextTokens: 4096,
        llamaRunning: false,
        launching: false,
        launchStatus: "",
        launchBand: null,
        sidebarOpen: true,
        shutdownMessage: null,
        messages: [],
        streaming: false,
        saveChats: false,
        savedChats: [],
        currentChatId: null,
        bridge: null,
        bridgePanelOpen: false,
        mimirStatus: null,
        mimirPanelOpen: false,
        activeMimirSession: null,
        kvCacheType: "f16",
        speculativeDecoding: false,
        vaultEnabled: false,
        vaultUnlocked: false,
        prompts: [],
        selectedPromptId: "default",
        sessionFiles: [],
        useKnowledge: false,
        tokensPerSec: null,
        prefsChangedSinceLaunch: false,

        boot: async () => {
            try {
                const [status, prefs, chats, bridge, prompts, vault, sessionFiles, mimirStatus] = await Promise.all([
                    fetchStatus(),
                    fetchPrefs(),
                    fetchChats(),
                    fetchBridge(),
                    fetchPrompts(),
                    fetchVault(),
                    fetchSessionFiles(),
                    fetchMimirStatus(),
                ]);
                const models = buildModels(status);
                const { selectedModelId } = get();
                const selected =
                    selectedModelId && models.some((m) => m.id === selectedModelId)
                        ? selectedModelId
                        : (models[0]?.id ?? null);
                set({
                    status,
                    statusLine: status.message || "Ready",
                    models,
                    selectedModelId: selected,
                    llamaRunning: status.llama_running,
                    saveChats: !!prefs.save_chats,
                    kvCacheType: prefs.kv_cache_type ?? "f16",
                    speculativeDecoding: !!prefs.speculative_decoding,
                    savedChats: chats,
                    bridge,
                    mimirStatus,
                    prompts,
                    vaultEnabled: vault.enabled,
                    vaultUnlocked: vault.unlocked,
                    sessionFiles,
                });
            } catch (err) {
                set({ statusLine: `Runtime API unavailable: ${(err as Error).message}` });
            }
        },

        selectModel: (id) => {
            const { models, contextTokens } = get();
            const model = models.find((m) => m.id === id);
            // Cap context to the model's trained length when we know it.
            const cap = model?.arch?.context_length || 32_768;
            set({ selectedModelId: id, contextTokens: Math.min(contextTokens, cap) });
        },

        setContextTokens: (n) => set({ contextTokens: n }),

        toggleSidebar: () => set((s) => ({ sidebarOpen: !s.sidebarOpen })),

        launch: async () => {
            const { selectedModelId, models, contextTokens } = get();
            if (!selectedModelId) return;
            const model = models.find((m) => m.id === selectedModelId);
            set({ launching: true, launchStatus: "Starting model…", launchBand: null });
            const result = await launchModel({
                model_id: selectedModelId,
                model_size_bytes: model?.sizeBytes || undefined,
                context_tokens: contextTokens,
            }).catch((err: Error) => ({ ok: false, error: err.message }) as const);
            if (result.ok) {
                const band = "ram_band" in result ? (result.ram_band ?? null) : null;
                // Re-fetch status immediately so the detected GPU backend
                // (Metal/CUDA/Vulkan/ROCm/CPU) and vision capability appear in
                // the header without requiring a manual page reload.
                const freshStatus = await fetchStatus().catch(() => null);
                set((s) => ({
                    status: freshStatus ?? s.status,
                    launching: false,
                    launchStatus: "Model running",
                    launchBand: band === "green" || band === "yellow" || band === "red" ? band : null,
                    llamaRunning: true,
                    prefsChangedSinceLaunch: false,
                }));
            } else {
                set({ launching: false, launchStatus: `Error: ${result.error}`, launchBand: null });
            }
        },

        stop: async () => {
            if (inflight) inflight.abort();
            await stopModel();
            set({
                llamaRunning: false,
                launchStatus: "Model stopped.",
                launchBand: null,
                tokensPerSec: null,
                prefsChangedSinceLaunch: false,
            });
        },

        send: async (text) => {
            const trimmed = text.trim();
            const { llamaRunning } = get();
            if (!trimmed || !llamaRunning) return;

            // If a reply is still streaming, cancel it AND wait for the stream
            // runner to finalize the partial assistant bubble. Without the await,
            // the next user message would land before the partial reply,
            // scrambling conversation order.
            await abortActiveStream();

            set((s) => ({
                messages: [...s.messages, { key: newUuid(), role: "user", content: trimmed }],
            }));
            activeStream = runStream();
            try {
                await activeStream;
            } finally {
                activeStream = null;
            }
        },

        editAndResend: async (key, newText) => {
            const trimmed = newText.trim();
            const { llamaRunning, messages } = get();
            if (!trimmed || !llamaRunning) return;
            const idx = messages.findIndex((m) => m.key === key && m.role === "user");
            if (idx === -1) return;
            await abortActiveStream();
            const next = messages.slice(0, idx);
            next.push({ key: newUuid(), role: "user", content: trimmed });
            set({ messages: next });
            activeStream = runStream();
            try {
                await activeStream;
            } finally {
                activeStream = null;
            }
        },

        regenerate: async (key) => {
            const { llamaRunning, messages } = get();
            if (!llamaRunning) return;
            const idx = messages.findIndex((m) => m.key === key && m.role === "assistant");
            if (idx === -1) return;
            await abortActiveStream();
            set({ messages: messages.slice(0, idx) });
            activeStream = runStream();
            try {
                await activeStream;
            } finally {
                activeStream = null;
            }
        },

        setKvCacheType: async (kv) => {
            set((s) => ({
                kvCacheType: kv,
                prefsChangedSinceLaunch: s.llamaRunning || s.prefsChangedSinceLaunch,
            }));
            await putPrefs({ kv_cache_type: kv });
        },

        setSpeculativeDecoding: async (enabled) => {
            set((s) => ({
                speculativeDecoding: enabled,
                prefsChangedSinceLaunch: s.llamaRunning || s.prefsChangedSinceLaunch,
            }));
            await putPrefs({ speculative_decoding: enabled });
        },

        enableVault: async (passphrase) => {
            const res = await enableVaultApi(passphrase);
            const [chats, freshStatus] = await Promise.all([fetchChats(), fetchStatus().catch(() => null)]);
            set((s) => ({
                status: freshStatus ?? s.status,
                vaultEnabled: res.enabled,
                vaultUnlocked: res.unlocked,
                savedChats: chats,
                statusLine: `Vault enabled (${res.migrated_chats ?? 0} chats encrypted).`,
            }));
        },

        unlockVault: async (passphrase) => {
            const res = await unlockVaultApi(passphrase);
            const [chats, bridge, freshStatus] = await Promise.all([
                fetchChats(),
                fetchBridge(),
                fetchStatus().catch(() => null),
            ]);
            set((s) => ({
                status: freshStatus ?? s.status,
                vaultEnabled: res.enabled,
                vaultUnlocked: res.unlocked,
                savedChats: chats,
                bridge,
                statusLine: "Vault unlocked in RAM.",
            }));
        },

        lockVault: async () => {
            const res = await lockVaultApi();
            const freshStatus = await fetchStatus().catch(() => null);
            set((s) => ({
                status: freshStatus ?? s.status,
                vaultEnabled: res.enabled,
                vaultUnlocked: res.unlocked,
                savedChats: [],
                statusLine: "Vault locked (key zeroized).",
            }));
        },

        selectPrompt: (id) => set({ selectedPromptId: id }),

        attachFile: async (file) => {
            const doc = await uploadSessionFileApi(file);
            set((s) => ({
                sessionFiles: [...s.sessionFiles, doc],
                statusLine: `Attached ${doc.name} in RAM (~${doc.estimated_tokens} tokens).`,
            }));
        },

        removeSessionFile: async (id) => {
            await deleteSessionFileApi(id);
            set((s) => ({
                sessionFiles: s.sessionFiles.filter((f) => f.id !== id),
                activeMimirSession: s.activeMimirSession?.docId === id ? null : s.activeMimirSession,
            }));
        },

        clearSessionFiles: async () => {
            await clearSessionFilesApi();
            set({ sessionFiles: [], activeMimirSession: null });
        },

        setUseKnowledge: (use) => set({ useKnowledge: use }),

        stopGeneration: () => {
            if (inflight) inflight.abort();
        },

        newChat: async () => {
            await abortActiveStream();
            currentChatCreatedAt = 0;
            currentChatAiTitled = false;
            set({ messages: [], currentChatId: null });
        },

        loadChat: async (id) => {
            await abortActiveStream();
            let chat: Awaited<ReturnType<typeof fetchChat>>;
            try {
                chat = await fetchChat(id);
            } catch (err) {
                set({ statusLine: `Failed to load chat: ${(err as Error).message}` });
                return;
            }
            currentChatCreatedAt = chat.created_epoch_secs || Math.floor(Date.now() / 1000);
            currentChatAiTitled = true; // existing chat already has its title
            set({
                messages: (chat.messages || []).map((m) => ({ ...m, key: newUuid() })),
                currentChatId: chat.id,
            });
        },

        deleteChat: async (id) => {
            await deleteChatApi(id);
            const { currentChatId, savedChats } = get();
            set({ savedChats: savedChats.filter((c) => c.id !== id) });
            if (currentChatId === id) {
                currentChatCreatedAt = 0;
                currentChatAiTitled = false;
                set({ messages: [], currentChatId: null });
            }
        },

        setSaveChats: async (save) => {
            set({ saveChats: save });
            await putPrefs({ save_chats: save });
            // If the user just enabled saving mid-conversation, persist what's there.
            if (save && get().messages.length > 0) {
                await persistCurrentChat();
                set({ savedChats: await fetchChats() });
            }
        },

        setBridgeEnabled: async (enabled) => {
            // Optimistic so the switch doesn't lag behind the click; the
            // server's answer (which carries the freshly minted token) wins.
            const current = get().bridge;
            if (current) set({ bridge: { ...current, enabled } });
            const updated = await putBridge({ bridge_enabled: enabled });
            if (updated) set({ bridge: updated });
        },

        setHaEnabled: async (enabled) => {
            const current = get().bridge;
            if (current) set({ bridge: { ...current, ha_enabled: enabled } });
            const updated = await putBridge({ ha_enabled: enabled });
            if (updated) set({ bridge: updated });
        },

        setBridgeCtxTokens: async (tokens) => {
            const current = get().bridge;
            if (current) set({ bridge: { ...current, ctx_tokens: tokens } });
            const updated = await putBridge({ bridge_ctx_tokens: tokens });
            if (updated) set({ bridge: updated });
        },

        rotateBridgeKey: async () => {
            const updated = await rotateBridgeToken();
            if (updated) set({ bridge: updated });
        },

        setBridgePanelOpen: (open) => set({ bridgePanelOpen: open }),

        refreshMimirStatus: async () => {
            const mimirStatus = await fetchMimirStatus();
            set({ mimirStatus });
            return mimirStatus;
        },

        setMimirPanelOpen: (open) => set({ mimirPanelOpen: open }),

        attachMimirSession: async (sessionId, title) => {
            const res = await attachMimirSessionApi(sessionId, { title });
            const sessionFiles = await fetchSessionFiles();
            const label = title?.trim() || `Session ${sessionId.slice(0, 8)}`;
            set({
                sessionFiles,
                activeMimirSession: { id: sessionId, title: label, docId: res.doc.id, isLive: false },
                statusLine: `Loaded Mimir transcript "${label}" via MCP (${res.doc.estimated_tokens} tokens in RAM).`,
            });
        },

        attachMimirLive: async () => {
            const res = await attachMimirLiveApi(80);
            const sessionFiles = await fetchSessionFiles();
            set({
                sessionFiles,
                activeMimirSession: { id: "latest", title: "Live transcript", docId: res.doc.id, isLive: true },
                statusLine: `Loaded live Mimir transcript via MCP (${res.doc.estimated_tokens} tokens in RAM).`,
            });
        },

        summarizeMimirSession: async (sessionId, title) => {
            await get().attachMimirSession(sessionId, title);
            const { prompts, llamaRunning } = get();
            if (prompts.some((p) => p.id === "mimir-meeting-notes")) {
                set({ selectedPromptId: "mimir-meeting-notes" });
            }
            if (llamaRunning) {
                const label = title?.trim() || `session ${sessionId.slice(0, 8)}`;
                await get().send(
                    `Summarize the attached Mimir meeting transcript ("${label}") with an executive summary, key decisions, owner-tagged action items, and open questions.`,
                );
            }
        },

        clearActiveMimirSession: async () => {
            const active = get().activeMimirSession;
            if (active) {
                await deleteSessionFileApi(active.docId).catch(() => {});
                const sessionFiles = await fetchSessionFiles().catch(() => []);
                set({ activeMimirSession: null, sessionFiles });
            }
        },

        quit: async (eject) => {
            if (inflight) inflight.abort();
            await shutdown(eject ? "/api/shutdown-eject" : "/api/shutdown");
            set({
                shutdownMessage: eject
                    ? "USBuddy stopped — ejecting the drive. Wait a few seconds for it to disappear, then unplug."
                    : "USBuddy stopped. You can close this tab.",
            });
            // Close the tab once the farewell has been visible for a beat.
            // Browsers only honor window.close() for tabs without navigation
            // history — which is exactly how the launcher opens us.
            setTimeout(() => window.close(), 1500);
        },
    };
});

export function selectedModel(s: { models: UiModel[]; selectedModelId: string | null }): UiModel | null {
    return s.models.find((m) => m.id === s.selectedModelId) ?? null;
}
