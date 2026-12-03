import * as React from "react";
import * as AlertDialogPrimitive from "@radix-ui/react-alert-dialog";
import {
    Check,
    CircleDot,
    FileAudio,
    Loader2,
    Radio,
    RefreshCw,
    Search,
    Sparkles,
    Square,
    X,
} from "lucide-react";
import { useAppStore } from "../store";
import {
    type MimirSearchHit,
    type MimirSession,
    fetchMimirSessions,
    searchMimirTranscriptsApi,
    startMimirRecordingApi,
    stopMimirRecordingApi,
} from "../lib/mimir";
import { Button } from "./ui/button";

function formatSessionDate(raw?: string | null): string {
    if (!raw) return "";
    const d = new Date(raw);
    if (Number.isNaN(d.getTime())) return raw;
    return d.toLocaleString(undefined, {
        month: "short",
        day: "numeric",
        hour: "numeric",
        minute: "2-digit",
    });
}

export function MimirPanel() {
    const open = useAppStore((s) => s.mimirPanelOpen);
    const setOpen = useAppStore((s) => s.setMimirPanelOpen);
    const mimirStatus = useAppStore((s) => s.mimirStatus);
    const refreshMimirStatus = useAppStore((s) => s.refreshMimirStatus);
    const attachMimirSession = useAppStore((s) => s.attachMimirSession);
    const attachMimirLive = useAppStore((s) => s.attachMimirLive);
    const summarizeMimirSession = useAppStore((s) => s.summarizeMimirSession);
    const activeMimirSession = useAppStore((s) => s.activeMimirSession);
    const llamaRunning = useAppStore((s) => s.llamaRunning);

    const [sessions, setSessions] = React.useState<MimirSession[]>([]);
    const [loading, setLoading] = React.useState(false);
    const [busyId, setBusyId] = React.useState<string | null>(null);
    const [error, setError] = React.useState<string | null>(null);

    const [recordTitle, setRecordTitle] = React.useState("");
    const [diarizeMic, setDiarizeMic] = React.useState(false);
    const [recordBusy, setRecordBusy] = React.useState(false);

    const [searchQuery, setSearchQuery] = React.useState("");
    const [searchHits, setSearchHits] = React.useState<MimirSearchHit[] | null>(null);
    const [searching, setSearching] = React.useState(false);

    const loadAll = React.useCallback(async () => {
        setLoading(true);
        setError(null);
        try {
            const status = await refreshMimirStatus();
            if (status.available) {
                const res = await fetchMimirSessions();
                setSessions(res.sessions);
            } else {
                setSessions([]);
            }
        } catch (err) {
            setError((err as Error).message);
        } finally {
            setLoading(false);
        }
    }, [refreshMimirStatus]);

    React.useEffect(() => {
        if (open) {
            setSearchHits(null);
            void loadAll();
        }
    }, [open, loadAll]);

    const onSearch = async (e: React.FormEvent) => {
        e.preventDefault();
        const q = searchQuery.trim();
        if (!q) {
            setSearchHits(null);
            return;
        }
        setSearching(true);
        setError(null);
        try {
            const res = await searchMimirTranscriptsApi(q, 15);
            setSearchHits(res.hits);
        } catch (err) {
            setError((err as Error).message);
        } finally {
            setSearching(false);
        }
    };

    const onStartRecording = async () => {
        setRecordBusy(true);
        setError(null);
        try {
            await startMimirRecordingApi({ title: recordTitle, diarizeMic });
            setRecordTitle("");
            await loadAll();
        } catch (err) {
            setError((err as Error).message);
        } finally {
            setRecordBusy(false);
        }
    };

    const onStopRecording = async () => {
        setRecordBusy(true);
        setError(null);
        try {
            await stopMimirRecordingApi();
            await loadAll();
        } catch (err) {
            setError((err as Error).message);
        } finally {
            setRecordBusy(false);
        }
    };

    const onAttach = async (session: MimirSession) => {
        setBusyId(session.id);
        setError(null);
        try {
            await attachMimirSession(session.id, session.title ?? undefined);
            setOpen(false);
        } catch (err) {
            setError((err as Error).message);
        } finally {
            setBusyId(null);
        }
    };

    const onSummarize = async (session: MimirSession) => {
        setBusyId(`sum:${session.id}`);
        setError(null);
        try {
            await summarizeMimirSession(session.id, session.title ?? undefined);
            setOpen(false);
        } catch (err) {
            setError((err as Error).message);
        } finally {
            setBusyId(null);
        }
    };

    const onAttachLive = async () => {
        setBusyId("live");
        setError(null);
        try {
            await attachMimirLive();
            setOpen(false);
        } catch (err) {
            setError((err as Error).message);
        } finally {
            setBusyId(null);
        }
    };

    const transportBadge =
        mimirStatus?.transport === "http"
            ? `MCP · HTTP (${mimirStatus.http_url?.replace("http://", "") ?? "127.0.0.1:7331"})`
            : mimirStatus?.transport === "stdio"
              ? "MCP · stdio (mimir mcp)"
              : "Not connected";

    return (
        <AlertDialogPrimitive.Root open={open} onOpenChange={setOpen}>
            <AlertDialogPrimitive.Portal>
                <AlertDialogPrimitive.Overlay className="fixed inset-0 z-50 bg-black/60 backdrop-blur-[2px]" />
                <AlertDialogPrimitive.Content className="fixed left-1/2 top-1/2 z-50 flex max-h-[86vh] w-[min(94vw,680px)] -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-xl border border-line bg-bg-2 shadow-2xl">
                    {/* Header */}
                    <div className="flex items-center justify-between gap-3 border-b border-line-soft px-5 py-3.5">
                        <div className="flex items-center gap-2.5">
                            <FileAudio className="h-5 w-5 text-accent" />
                            <div>
                                <AlertDialogPrimitive.Title className="text-sm font-semibold text-fg">
                                    Mimir Meetings (Local MCP)
                                </AlertDialogPrimitive.Title>
                                <AlertDialogPrimitive.Description className="text-[11px] text-dim">
                                    Pull live or recorded dual-channel transcripts directly into USBuddy Chat and save
                                    summaries back to Mimir.
                                </AlertDialogPrimitive.Description>
                            </div>
                        </div>
                        <div className="flex items-center gap-2">
                            <span
                                className={`inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 font-mono text-[10px] ${
                                    mimirStatus?.available
                                        ? "border-ok/35 bg-ok/10 text-ok"
                                        : "border-line bg-bg-3 text-mute"
                                }`}
                            >
                                <span
                                    className={`h-1.5 w-1.5 rounded-full ${
                                        mimirStatus?.available ? "bg-ok" : "bg-mute"
                                    }`}
                                />
                                {transportBadge}
                            </span>
                            <Button
                                variant="ghost"
                                size="icon"
                                onClick={() => void loadAll()}
                                disabled={loading}
                                title="Refresh Mimir status and sessions"
                            >
                                <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
                            </Button>
                            <Button variant="ghost" size="icon" onClick={() => setOpen(false)} aria-label="Close">
                                <X className="h-4 w-4" />
                            </Button>
                        </div>
                    </div>

                    {/* Body */}
                    <div className="flex flex-1 flex-col gap-4 overflow-y-auto px-5 py-4">
                        {error && (
                            <div className="rounded-lg border border-danger/40 bg-danger/10 px-3 py-2 text-xs text-danger">
                                {error}
                            </div>
                        )}

                        {!mimirStatus?.available ? (
                            <div className="flex flex-col gap-3 rounded-lg border border-line bg-bg-3 p-4 text-xs text-dim">
                                <p className="font-semibold text-fg">Mimir was not detected on this host.</p>
                                <p>
                                    USBuddy talks directly to Mimir over local MCP (HTTP{" "}
                                    <code className="font-mono text-fg">127.0.0.1:7331/mcp</code> or{" "}
                                    <code className="font-mono text-fg">mimir mcp</code> stdio). Install Mimir from{" "}
                                    <code className="font-mono text-fg">github.com/skullzarmy/Mimir</code>, then start
                                    it locally:
                                </p>
                                <pre className="overflow-x-auto rounded-md border border-line bg-bg p-2.5 font-mono text-[11px] text-fg">
                                    {`mimir fetch\nmimir start --tail --serve`}
                                </pre>
                                <div className="flex items-center gap-2">
                                    <Button variant="primary" size="sm" onClick={() => void loadAll()} disabled={loading}>
                                        <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} /> Retry
                                        connection
                                    </Button>
                                </div>
                            </div>
                        ) : (
                            <>
                                {/* Live recording controls */}
                                <div className="flex flex-col gap-2.5 rounded-lg border border-line bg-bg-3/70 p-3">
                                    <div className="flex flex-wrap items-center justify-between gap-2">
                                        <div className="flex items-center gap-2 text-xs font-medium text-fg">
                                            <Radio
                                                className={`h-4 w-4 ${
                                                    mimirStatus.recording_active
                                                        ? "animate-pulse text-danger"
                                                        : "text-mute"
                                                }`}
                                            />
                                            <span>
                                                {mimirStatus.recording_active
                                                    ? "Mimir is recording right now"
                                                    : "Start a local Mimir recording"}
                                            </span>
                                        </div>
                                        <div className="flex items-center gap-2">
                                            {mimirStatus.recording_active && (
                                                <>
                                                    <Button
                                                        variant="outline"
                                                        size="sm"
                                                        onClick={() => void onAttachLive()}
                                                        disabled={busyId === "live"}
                                                    >
                                                        {busyId === "live" ? (
                                                            <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                                        ) : (
                                                            <CircleDot className="h-3.5 w-3.5 text-accent" />
                                                        )}
                                                        Pull live transcript
                                                    </Button>
                                                    <Button
                                                        variant="danger"
                                                        size="sm"
                                                        onClick={() => void onStopRecording()}
                                                        disabled={recordBusy}
                                                    >
                                                        <Square className="h-3 w-3" /> Stop
                                                    </Button>
                                                </>
                                            )}
                                        </div>
                                    </div>

                                    {!mimirStatus.recording_active && (
                                        <div className="flex flex-wrap items-center gap-2">
                                            <input
                                                type="text"
                                                value={recordTitle}
                                                onChange={(e) => setRecordTitle(e.target.value)}
                                                placeholder="Optional meeting title (e.g. Architecture Sync)"
                                                className="min-w-[200px] flex-1 rounded-md border border-line bg-bg px-2.5 py-1.5 text-xs text-fg placeholder:text-mute focus:border-accent focus:outline-none"
                                            />
                                            <label className="flex cursor-pointer items-center gap-1.5 text-[11px] text-dim">
                                                <input
                                                    type="checkbox"
                                                    checked={diarizeMic}
                                                    onChange={(e) => setDiarizeMic(e.target.checked)}
                                                    className="accent-accent"
                                                />
                                                Room diarization
                                            </label>
                                            <Button
                                                variant="primary"
                                                size="sm"
                                                onClick={() => void onStartRecording()}
                                                disabled={recordBusy}
                                            >
                                                {recordBusy ? (
                                                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                                ) : (
                                                    <CircleDot className="h-3.5 w-3.5" />
                                                )}
                                                Start recording
                                            </Button>
                                        </div>
                                    )}
                                </div>

                                {/* Full-text search across Mimir transcripts */}
                                <form onSubmit={(e) => void onSearch(e)} className="flex items-center gap-2">
                                    <div className="relative flex-1">
                                        <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-mute" />
                                        <input
                                            type="search"
                                            value={searchQuery}
                                            onChange={(e) => {
                                                setSearchQuery(e.target.value);
                                                if (!e.target.value.trim()) setSearchHits(null);
                                            }}
                                            placeholder="Search across all Mimir transcripts (FTS5)…"
                                            className="w-full rounded-md border border-line bg-bg py-1.5 pl-8 pr-3 text-xs text-fg placeholder:text-mute focus:border-accent focus:outline-none"
                                        />
                                    </div>
                                    <Button type="submit" variant="outline" size="sm" disabled={searching}>
                                        {searching ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : "Search"}
                                    </Button>
                                </form>

                                {searchHits !== null && (
                                    <div className="flex flex-col gap-1.5 rounded-lg border border-line bg-bg p-3">
                                        <div className="flex items-center justify-between text-[11px] font-semibold uppercase tracking-wider text-mute">
                                            <span>Search matches ({searchHits.length})</span>
                                            <button
                                                type="button"
                                                onClick={() => {
                                                    setSearchQuery("");
                                                    setSearchHits(null);
                                                }}
                                                className="text-dim hover:text-fg"
                                            >
                                                Clear
                                            </button>
                                        </div>
                                        {searchHits.length === 0 ? (
                                            <p className="text-xs text-mute">No matching transcript excerpts.</p>
                                        ) : (
                                            <ul className="flex max-h-44 flex-col gap-1.5 overflow-y-auto">
                                                {searchHits.map((hit, idx) => (
                                                    <li
                                                        key={`${hit.session_id ?? idx}-${idx}`}
                                                        className="flex items-start justify-between gap-2 rounded-md border border-line-soft bg-bg-2 px-2.5 py-2 text-xs"
                                                    >
                                                        <div className="min-w-0 flex-1">
                                                            <div className="font-medium text-fg">
                                                                {hit.session_title || hit.session_id || "Session"}
                                                                {hit.speaker ? (
                                                                    <span className="ml-1.5 font-normal text-mute">
                                                                        · {hit.speaker}
                                                                    </span>
                                                                ) : null}
                                                            </div>
                                                            <p className="mt-0.5 line-clamp-2 text-[11px] text-dim">
                                                                {hit.snippet || hit.text}
                                                            </p>
                                                        </div>
                                                        {hit.session_id && (
                                                            <Button
                                                                variant="outline"
                                                                size="sm"
                                                                onClick={() =>
                                                                    void onAttach({
                                                                        id: hit.session_id!,
                                                                        title: hit.session_title,
                                                                    })
                                                                }
                                                                disabled={busyId === hit.session_id}
                                                            >
                                                                Load
                                                            </Button>
                                                        )}
                                                    </li>
                                                ))}
                                            </ul>
                                        )}
                                    </div>
                                )}

                                {/* Recent Mimir sessions */}
                                <div className="flex flex-col gap-2">
                                    <div className="flex items-center justify-between">
                                        <span className="text-[11px] font-semibold uppercase tracking-wider text-mute">
                                            Recent Mimir sessions ({sessions.length})
                                        </span>
                                        {!llamaRunning && (
                                            <span className="text-[11px] text-warn">
                                                Launch a model in the sidebar to run 1-click Summarize
                                            </span>
                                        )}
                                    </div>

                                    {loading && sessions.length === 0 ? (
                                        <div className="flex items-center gap-2 py-6 text-xs text-dim">
                                            <Loader2 className="h-4 w-4 animate-spin" /> Loading Mimir sessions via MCP…
                                        </div>
                                    ) : sessions.length === 0 ? (
                                        <p className="rounded-lg border border-line-soft bg-bg px-3 py-4 text-xs text-mute">
                                            No recorded Mimir sessions yet. Start a recording above to capture your
                                            first meeting.
                                        </p>
                                    ) : (
                                        <ul className="flex flex-col gap-2">
                                            {sessions.map((s) => {
                                                const isLoaded = activeMimirSession?.id === s.id;
                                                const title = s.title?.trim() || `Session ${s.id.slice(0, 8)}`;
                                                return (
                                                    <li
                                                        key={s.id}
                                                        className={`flex flex-wrap items-center justify-between gap-2 rounded-lg border px-3 py-2.5 ${
                                                            isLoaded
                                                                ? "border-accent/50 bg-accent/10"
                                                                : "border-line bg-bg"
                                                        }`}
                                                    >
                                                        <div className="min-w-0 flex-1">
                                                            <div className="flex items-center gap-2">
                                                                <span className="truncate text-xs font-semibold text-fg">
                                                                    {title}
                                                                </span>
                                                                {isLoaded && (
                                                                    <span className="inline-flex items-center gap-1 rounded-full bg-accent/20 px-1.5 py-0.5 text-[10px] font-medium text-accent">
                                                                        <Check className="h-2.5 w-2.5" /> In chat
                                                                    </span>
                                                                )}
                                                                {(s.has_summary || s.summary_markdown) && (
                                                                    <span className="rounded-full border border-ok/30 bg-ok/10 px-1.5 py-0.5 text-[10px] text-ok">
                                                                        Summary saved
                                                                    </span>
                                                                )}
                                                            </div>
                                                            <div className="mt-0.5 flex flex-wrap items-center gap-2 font-mono text-[10px] text-mute">
                                                                {s.started_at && (
                                                                    <span>{formatSessionDate(s.started_at)}</span>
                                                                )}
                                                                {typeof s.utterance_count === "number" && (
                                                                    <span>· {s.utterance_count} utterances</span>
                                                                )}
                                                                <span>· {s.id.slice(0, 8)}</span>
                                                            </div>
                                                        </div>
                                                        <div className="flex items-center gap-1.5">
                                                            <Button
                                                                variant="outline"
                                                                size="sm"
                                                                onClick={() => void onAttach(s)}
                                                                disabled={busyId !== null}
                                                            >
                                                                {busyId === s.id ? (
                                                                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                                                ) : (
                                                                    "Load in chat"
                                                                )}
                                                            </Button>
                                                            <Button
                                                                variant="primary"
                                                                size="sm"
                                                                onClick={() => void onSummarize(s)}
                                                                disabled={busyId !== null || !llamaRunning}
                                                                title={
                                                                    llamaRunning
                                                                        ? "Pull transcript over Mimir MCP and summarize with Mimir Meeting Notes preset"
                                                                        : "Launch a model first to summarize"
                                                                }
                                                            >
                                                                {busyId === `sum:${s.id}` ? (
                                                                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                                                ) : (
                                                                    <Sparkles className="h-3.5 w-3.5" />
                                                                )}
                                                                Summarize
                                                            </Button>
                                                        </div>
                                                    </li>
                                                );
                                            })}
                                        </ul>
                                    )}
                                </div>
                            </>
                        )}
                    </div>
                </AlertDialogPrimitive.Content>
            </AlertDialogPrimitive.Portal>
        </AlertDialogPrimitive.Root>
    );
}
