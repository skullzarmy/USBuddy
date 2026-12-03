import { FileAudio, Play, Plug, Power, Square, Trash2, Usb } from "lucide-react";
import { useAppStore, selectedModel } from "../store";
import { gib } from "../lib/utils";
import { Button } from "./ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "./ui/select";
import { Slider } from "./ui/slider";
import { Switch } from "./ui/switch";
import { confirmDialog } from "./ui/confirm-dialog";
import { RamBadge } from "./RamBadge";

const CONTEXT_STEP = 512;

function SectionLabel({ children }: { children: React.ReactNode }) {
    return <div className="text-[10px] font-semibold uppercase tracking-wider text-mute">{children}</div>;
}

export function Sidebar() {
    const status = useAppStore((s) => s.status);
    const models = useAppStore((s) => s.models);
    const selectedModelId = useAppStore((s) => s.selectedModelId);
    const contextTokens = useAppStore((s) => s.contextTokens);
    const llamaRunning = useAppStore((s) => s.llamaRunning);
    const launching = useAppStore((s) => s.launching);
    const launchStatus = useAppStore((s) => s.launchStatus);
    const launchBand = useAppStore((s) => s.launchBand);
    const savedChats = useAppStore((s) => s.savedChats);
    const currentChatId = useAppStore((s) => s.currentChatId);
    const selectModel = useAppStore((s) => s.selectModel);
    const setContextTokens = useAppStore((s) => s.setContextTokens);
    const launch = useAppStore((s) => s.launch);
    const stop = useAppStore((s) => s.stop);
    const loadChat = useAppStore((s) => s.loadChat);
    const deleteChat = useAppStore((s) => s.deleteChat);
    const quit = useAppStore((s) => s.quit);
    const bridge = useAppStore((s) => s.bridge);
    const setBridgeEnabled = useAppStore((s) => s.setBridgeEnabled);
    const setBridgePanelOpen = useAppStore((s) => s.setBridgePanelOpen);
    const mimirStatus = useAppStore((s) => s.mimirStatus);
    const setMimirPanelOpen = useAppStore((s) => s.setMimirPanelOpen);
    const kvCacheType = useAppStore((s) => s.kvCacheType);
    const setKvCacheType = useAppStore((s) => s.setKvCacheType);
    const speculativeDecoding = useAppStore((s) => s.speculativeDecoding);
    const setSpeculativeDecoding = useAppStore((s) => s.setSpeculativeDecoding);
    const prefsChangedSinceLaunch = useAppStore((s) => s.prefsChangedSinceLaunch);
    const model = useAppStore(selectedModel);

    // Cap the slider to the model's trained context length when known;
    // fall back to 32K so the user can still push an unknown arch.
    const cap = model?.arch?.context_length || 32_768;
    const snappedCap = Math.max(CONTEXT_STEP, Math.floor(cap / CONTEXT_STEP) * CONTEXT_STEP);

    const onDeleteChat = async (id: string, title: string) => {
        const ok = await confirmDialog({
            title: "Delete chat",
            description: `Delete "${title || "Untitled"}"? This cannot be undone.`,
            confirmLabel: "Delete",
            confirmVariant: "danger",
        });
        if (ok) await deleteChat(id);
    };

    const onToggleBridge = async (next: boolean) => {
        if (next) {
            const ok = await confirmDialog({
                title: "Expose USBuddy to other programs on this computer?",
                description: (
                    <>
                        Any program running on this machine that has the bridge token can use this model. The endpoint
                        stays on <code className="font-mono">127.0.0.1</code> — nothing is reachable from the network
                        and nothing is sent anywhere. Turn it off when you are done.
                    </>
                ),
                confirmLabel: "Enable bridge",
            });
            if (!ok) return;
        }
        await setBridgeEnabled(next);
        if (next) setBridgePanelOpen(true);
    };

    const onQuit = async () => {
        const ok = await confirmDialog({
            title: "Quit USBuddy?",
            description: "This stops the runtime entirely.",
            confirmLabel: "Quit",
            confirmVariant: "danger",
        });
        if (ok) await quit(false);
    };

    const onEject = async () => {
        const ok = await confirmDialog({
            title: "Quit & eject drive?",
            description:
                "The runtime stops and the OS ejects the drive a moment later. " +
                "Wait for the drive to disappear before unplugging it.",
            confirmLabel: "Quit & eject",
            confirmVariant: "danger",
        });
        if (ok) await quit(true);
    };

    return (
        <aside className="flex h-full w-75 shrink-0 flex-col gap-5 overflow-y-auto border-r border-line bg-linear-to-b from-bg-2 to-[#12161d] p-4">
            {/* brand */}
            <div className="flex items-center gap-3">
                <img src="/assets/icon.png" alt="" className="h-10 w-10 shrink-0 drop-shadow" />
                <div className="min-w-0 leading-tight">
                    <h1 className="bg-linear-135 from-usb-blue to-[#7eb6ff] bg-clip-text text-lg font-bold text-transparent">
                        USBuddy
                    </h1>
                    <span className="text-[10px] font-semibold uppercase tracking-widest text-mute">
                        ride or die · offline · no narcs
                    </span>
                </div>
            </div>

            {/* model picker */}
            <div className="flex flex-col gap-2">
                <SectionLabel>Model</SectionLabel>
                {models.length === 0 ? (
                    <p className="text-xs text-dim">
                        No models on this drive. Drop a <code className="font-mono">.gguf</code> into{" "}
                        <code className="font-mono">models/</code>.
                    </p>
                ) : (
                    <Select value={selectedModelId ?? undefined} onValueChange={selectModel}>
                        <SelectTrigger>
                            <SelectValue placeholder="Select a model" />
                        </SelectTrigger>
                        <SelectContent>
                            {models.map((m) => (
                                <SelectItem key={m.id} value={m.id}>
                                    {m.label} ({m.profile}
                                    {m.sizeBytes ? ` · ${gib(m.sizeBytes)} GiB` : ""})
                                </SelectItem>
                            ))}
                        </SelectContent>
                    </Select>
                )}
            </div>

            {/* context length */}
            <div className="flex flex-col gap-2.5">
                <SectionLabel>Context length</SectionLabel>
                <div className="flex items-center gap-3">
                    <Slider
                        min={CONTEXT_STEP}
                        max={snappedCap}
                        step={CONTEXT_STEP}
                        value={[Math.min(contextTokens, snappedCap)]}
                        onValueChange={([v]) => setContextTokens(v)}
                        disabled={models.length === 0}
                    />
                    <span className="w-14 shrink-0 text-right font-mono text-xs text-dim">
                        {Math.min(contextTokens, snappedCap).toLocaleString()}
                    </span>
                </div>
                <RamBadge />
                <details className="pt-1">
                    <summary className="cursor-pointer select-none text-[11px] font-medium text-mute hover:text-fg">
                        Advanced tuning
                    </summary>
                    <div className="mt-2 flex flex-col gap-2.5 rounded-lg border border-line-soft bg-bg/60 p-2.5">
                        <div className="flex flex-col gap-1 text-xs text-dim">
                            <span title="Controls how tightly conversation memory is compressed in RAM">
                                Context memory
                            </span>
                            <div className="grid grid-cols-3 rounded-md border border-line-soft bg-bg p-0.5 text-[11px]">
                                {(
                                    [
                                        {
                                            id: "f16",
                                            label: "Full",
                                            tip: "Full precision (F16). Best fidelity, uses the most RAM.",
                                        },
                                        {
                                            id: "q8_0",
                                            label: "Balanced",
                                            tip: "Compressed context (Q8_0). Uses ~45% less context RAM — great for 16 GB laptops.",
                                        },
                                        {
                                            id: "q4_0",
                                            label: "Max fit",
                                            tip: "Heavy compression (Q4_0). Uses ~70% less context RAM for very long chats.",
                                        },
                                    ] as const
                                ).map((opt) => (
                                    <button
                                        key={opt.id}
                                        type="button"
                                        onClick={() => void setKvCacheType(opt.id)}
                                        className={`rounded px-1.5 py-1 transition-colors ${
                                            kvCacheType === opt.id
                                                ? "bg-accent font-semibold text-bg"
                                                : "text-mute hover:text-fg"
                                        }`}
                                        title={opt.tip}
                                    >
                                        {opt.label}
                                    </button>
                                ))}
                            </div>
                        </div>
                        <label className="flex cursor-pointer items-center justify-between gap-2 text-xs text-dim">
                            <span title="Pairs a tiny helper model on the stick to speed up replies when extra RAM is free (speculative decoding)">
                                Speed boost (draft helper)
                            </span>
                            <Switch
                                checked={speculativeDecoding}
                                onCheckedChange={(v) => void setSpeculativeDecoding(v)}
                            />
                        </label>
                        {prefsChangedSinceLaunch && llamaRunning && (
                            <p className="text-[11px] text-warn">Stop &amp; relaunch model to apply changes.</p>
                        )}
                    </div>
                </details>
            </div>

            {/* launch / stop */}
            <div className="flex flex-col gap-2">
                {llamaRunning ? (
                    <Button variant="danger" onClick={stop}>
                        <Square className="h-4 w-4" /> Stop model
                    </Button>
                ) : (
                    <Button
                        variant="primary"
                        onClick={launch}
                        disabled={!selectedModelId || launching || models.length === 0}
                    >
                        <Play className="h-4 w-4" /> {launching ? "Starting…" : "Launch model"}
                    </Button>
                )}
                {launchStatus && (
                    <p className="flex items-center gap-1.5 text-xs text-dim">
                        {launchBand && (
                            <span
                                aria-hidden
                                className={`inline-block h-2 w-2 rounded-full ${
                                    launchBand === "green"
                                        ? "bg-ok"
                                        : launchBand === "yellow"
                                          ? "bg-warn"
                                          : "bg-danger"
                                }`}
                            />
                        )}
                        <span>
                            {launchStatus}
                            {launchBand === "green" && " — comfortable RAM headroom"}
                            {launchBand === "yellow" && " — tight RAM fit"}
                            {launchBand === "red" && " — RAM critically low"}
                        </span>
                    </p>
                )}
            </div>

            {/* editor bridge */}
            {bridge && (
                <div className="flex flex-col gap-2">
                    <SectionLabel>Developer bridge</SectionLabel>
                    <label
                        htmlFor="bridge-switch"
                        className="flex cursor-pointer items-center gap-2 rounded-lg text-xs text-dim"
                    >
                        <Plug className={`h-4 w-4 shrink-0 ${bridge.enabled ? "text-accent" : ""}`} />
                        <span className="flex-1">{bridge.enabled ? "Serving editors" : "Off"}</span>
                        <Switch
                            id="bridge-switch"
                            checked={bridge.enabled}
                            onCheckedChange={(v) => void onToggleBridge(v)}
                        />
                    </label>
                    {bridge.enabled ? (
                        <Button variant="outline" size="sm" onClick={() => setBridgePanelOpen(true)}>
                            Setup &amp; token
                        </Button>
                    ) : (
                        <p className="text-[11px] text-mute">
                            Use this model from VS Code, Zed, Continue, or Cline over a local OpenAI-compatible
                            endpoint.
                        </p>
                    )}
                </div>
            )}

            {/* Mimir MCP Meetings */}
            <div className="flex flex-col gap-2">
                <SectionLabel>Mimir Meetings (MCP)</SectionLabel>
                <Button
                    variant="outline"
                    size="sm"
                    className="justify-between"
                    onClick={() => setMimirPanelOpen(true)}
                    title="Browse, search, record, and summarize Mimir transcripts directly over local MCP"
                >
                    <span className="inline-flex items-center gap-2">
                        <FileAudio
                            className={`h-3.5 w-3.5 ${
                                mimirStatus?.recording_active
                                    ? "animate-pulse text-danger"
                                    : mimirStatus?.available
                                      ? "text-accent"
                                      : "text-mute"
                            }`}
                        />
                        <span>
                            {mimirStatus?.recording_active
                                ? "Recording live…"
                                : mimirStatus?.available
                                  ? "Open Mimir sessions"
                                  : "Connect Mimir"}
                        </span>
                    </span>
                    <span
                        className={`h-2 w-2 rounded-full ${
                            mimirStatus?.recording_active
                                ? "bg-danger"
                                : mimirStatus?.available
                                  ? "bg-ok"
                                  : "bg-mute/50"
                        }`}
                    />
                </Button>
            </div>

            {/* advisories */}
            {status && status.advisories.length > 0 && (
                <div className="flex flex-col gap-2">
                    <SectionLabel>⚠️ Advisories</SectionLabel>
                    <ul className="flex flex-col gap-1.5">
                        {status.advisories.map((a) => (
                            <li
                                key={a.id}
                                className="rounded-md border border-warn/30 bg-warn/10 px-2.5 py-1.5 text-xs text-dim"
                            >
                                [{a.severity.toUpperCase()}] {a.id}: {a.summary}
                            </li>
                        ))}
                    </ul>
                </div>
            )}

            {/* saved chats */}
            <div className="flex min-h-0 flex-1 flex-col gap-2">
                <SectionLabel>Chats</SectionLabel>
                {savedChats.length === 0 ? (
                    <p className="text-xs text-mute">No saved chats yet.</p>
                ) : (
                    <ul className="flex flex-col gap-0.5 overflow-y-auto">
                        {savedChats.map((c) => (
                            <li
                                key={c.id}
                                className={`group flex items-center gap-1 rounded-lg pr-1 transition-colors ${
                                    c.id === currentChatId ? "bg-accent/15" : "hover:bg-elev"
                                }`}
                            >
                                <button
                                    type="button"
                                    onClick={() => loadChat(c.id)}
                                    className={`min-w-0 flex-1 truncate px-2.5 py-1.5 text-left text-sm ${
                                        c.id === currentChatId ? "text-fg" : "text-dim group-hover:text-fg"
                                    }`}
                                >
                                    {c.title || "Untitled"}
                                </button>
                                <button
                                    type="button"
                                    aria-label="Delete chat"
                                    title="Delete chat"
                                    onClick={() => void onDeleteChat(c.id, c.title)}
                                    className="rounded p-0.5 text-mute opacity-0 transition-opacity hover:text-danger group-hover:opacity-100 focus-visible:opacity-100"
                                >
                                    <Trash2 className="h-3.5 w-3.5" />
                                </button>
                            </li>
                        ))}
                    </ul>
                )}
            </div>

            {/* footer */}
            <div className="flex flex-col gap-1.5 border-t border-line-soft pt-3">
                <div className="font-mono text-[11px] text-mute">
                    {status ? `${gib(status.ram.available_bytes)} / ${gib(status.ram.total_bytes)} GiB RAM` : "—"}
                </div>
                <div className="font-mono text-[11px] text-mute">
                    {status ? `${status.platform.os}/${status.platform.arch}` : "—"}
                </div>
                <div className="font-mono text-[11px] text-mute">v{status?.current?.active ?? "uninitialized"}</div>
                <Button
                    variant="ghost"
                    size="sm"
                    className="justify-start"
                    onClick={onQuit}
                    title="Stop the USBuddy runtime entirely"
                >
                    <Power className="h-3.5 w-3.5" /> Quit USBuddy
                </Button>
                <Button
                    variant="ghost"
                    size="sm"
                    className="justify-start"
                    onClick={onEject}
                    title="Stop the USBuddy runtime and eject the USB drive so it is safe to unplug"
                >
                    <Usb className="h-3.5 w-3.5" /> Quit &amp; eject drive
                </Button>
            </div>
        </aside>
    );
}
