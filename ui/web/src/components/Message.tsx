import { useEffect, useRef, useState } from "react";
import { Brain, Check, FileAudio, Pencil, RotateCcw, X } from "lucide-react";
import { decodeDataCode, renderMarkdown } from "../lib/markdown";
import { saveMimirSummaryApi } from "../lib/mimir";
import { useAppStore, type UiMessage } from "../store";
import { Button } from "./ui/button";

/// Splits an assistant message into optional `<think>...</think>` reasoning
/// text and the final visible answer (handles in-progress unclosed `<think>`
/// tags cleanly during streaming).
function splitThinking(raw: string): { thinking: string | null; answer: string; thinkingOpen: boolean } {
    const startIdx = raw.indexOf("<think>");
    if (startIdx === -1) {
        return { thinking: null, answer: raw, thinkingOpen: false };
    }
    const afterStart = startIdx + "<think>".length;
    const endIdx = raw.indexOf("</think>", afterStart);
    if (endIdx === -1) {
        return {
            thinking: raw.slice(afterStart).trim(),
            answer: raw.slice(0, startIdx).trim(),
            thinkingOpen: true,
        };
    }
    const thinking = raw.slice(afterStart, endIdx).trim();
    const answer = (raw.slice(0, startIdx) + raw.slice(endIdx + "</think>".length)).trim();
    return { thinking, answer, thinkingOpen: false };
}

/// Renders one chat message. Markdown HTML comes from our own escaping
/// renderer (lib/markdown.ts) — all model output is entity-escaped before
/// insertion, so dangerouslySetInnerHTML is safe here.
export function Message({ message }: { message: UiMessage }) {
    const bodyRef = useRef<HTMLDivElement>(null);
    const streaming = useAppStore((s) => s.streaming);
    const llamaRunning = useAppStore((s) => s.llamaRunning);
    const editAndResend = useAppStore((s) => s.editAndResend);
    const regenerate = useAppStore((s) => s.regenerate);
    const activeMimirSession = useAppStore((s) => s.activeMimirSession);

    const [editing, setEditing] = useState(false);
    const [draft, setDraft] = useState(message.content);
    const [mimirSaveState, setMimirSaveState] = useState<"idle" | "saving" | "saved" | "error">("idle");

    const isUser = message.role === "user";
    const source = message.content || (message.streaming ? "" : (message.placeholder ?? ""));
    const { thinking, answer, thinkingOpen } = isUser
        ? { thinking: null, answer: source, thinkingOpen: false }
        : splitThinking(source);
    const html = renderMarkdown(answer) + (message.streaming && !thinkingOpen ? '<span class="cursor"></span>' : "");

    // Copy-to-clipboard for fenced code blocks via event delegation.
    useEffect(() => {
        const root = bodyRef.current;
        if (!root) return;
        const onClick = async (e: Event) => {
            const btn = (e.target as HTMLElement).closest(".codeblock-copy");
            if (!(btn instanceof HTMLButtonElement)) return;
            try {
                await navigator.clipboard.writeText(decodeDataCode(btn.dataset.code || ""));
                const orig = btn.textContent;
                btn.textContent = "Copied";
                setTimeout(() => {
                    btn.textContent = orig;
                }, 1200);
            } catch {
                btn.textContent = "Copy failed";
            }
        };
        root.addEventListener("click", onClick);
        return () => root.removeEventListener("click", onClick);
    }, []);

    const onSaveEdit = () => {
        const trimmed = draft.trim();
        if (!trimmed) return;
        setEditing(false);
        void editAndResend(message.key, trimmed);
    };

    return (
        <div className={`group w-full py-3 ${isUser ? "" : "bg-white/2"}`}>
            <div className="mx-auto flex w-full max-w-3xl gap-3 px-4">
                <div className="w-9 shrink-0 pt-0.5 text-right">
                    {isUser ? (
                        <span className="text-xs font-semibold text-mute">You</span>
                    ) : (
                        <img src="/assets/icon.png" alt="USBuddy" className="ml-auto h-7 w-7 rounded-md" />
                    )}
                </div>
                <div className="min-w-0 flex-1">
                    {thinking !== null && (
                        <details
                            open={thinkingOpen}
                            className="mb-2 rounded-lg border border-line-soft bg-bg-2/70 px-3 py-2 text-xs text-dim"
                        >
                            <summary className="flex cursor-pointer select-none items-center gap-1.5 font-medium text-mute hover:text-fg">
                                <Brain className="h-3.5 w-3.5 text-accent" />
                                <span>{thinkingOpen ? "Reasoning…" : "Reasoning"}</span>
                            </summary>
                            <pre className="mt-2 whitespace-pre-wrap font-sans text-xs leading-relaxed text-dim">
                                {thinking}
                            </pre>
                        </details>
                    )}

                    {editing ? (
                        <div className="flex flex-col gap-2">
                            <textarea
                                value={draft}
                                onChange={(e) => setDraft(e.target.value)}
                                rows={3}
                                className="w-full rounded-lg border border-line bg-bg-2 p-2 text-sm text-fg outline-none focus:border-accent"
                            />
                            <div className="flex gap-2">
                                <Button size="sm" variant="primary" onClick={onSaveEdit}>
                                    <Check className="h-3.5 w-3.5" /> Save &amp; resend
                                </Button>
                                <Button size="sm" variant="ghost" onClick={() => setEditing(false)}>
                                    <X className="h-3.5 w-3.5" /> Cancel
                                </Button>
                            </div>
                        </div>
                    ) : (
                        <div
                            ref={bodyRef}
                            className="msg-body wrap-break-word text-[15px] leading-relaxed"
                            // markdown.ts entity-escapes all model output before this point
                            dangerouslySetInnerHTML={{ __html: html }}
                        />
                    )}

                    {message.error && <em className="mt-2 block text-sm text-danger">Error: {message.error}</em>}

                    {!editing && !message.streaming && llamaRunning && !streaming && (
                        <div className="mt-1.5 flex gap-1 opacity-0 transition-opacity group-hover:opacity-100">
                            {isUser ? (
                                <button
                                    type="button"
                                    onClick={() => {
                                        setDraft(message.content);
                                        setEditing(true);
                                    }}
                                    className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-mute hover:bg-elev hover:text-fg"
                                    title="Edit and branch from this message"
                                >
                                    <Pencil className="h-3 w-3" /> Edit
                                </button>
                            ) : (
                                <>
                                    <button
                                        type="button"
                                        onClick={() => void regenerate(message.key)}
                                        className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-mute hover:bg-elev hover:text-fg"
                                        title="Regenerate response"
                                    >
                                        <RotateCcw className="h-3 w-3" /> Regenerate
                                    </button>
                                    {activeMimirSession && answer.trim() && (
                                        <button
                                            type="button"
                                            disabled={mimirSaveState === "saving"}
                                            onClick={async () => {
                                                setMimirSaveState("saving");
                                                try {
                                                    await saveMimirSummaryApi(activeMimirSession.id, answer.trim(), {
                                                        title: activeMimirSession.isLive
                                                            ? undefined
                                                            : activeMimirSession.title,
                                                    });
                                                    setMimirSaveState("saved");
                                                    setTimeout(() => setMimirSaveState("idle"), 2500);
                                                } catch {
                                                    setMimirSaveState("error");
                                                    setTimeout(() => setMimirSaveState("idle"), 2500);
                                                }
                                            }}
                                            className={`inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] hover:bg-elev ${
                                                mimirSaveState === "saved"
                                                    ? "text-ok"
                                                    : mimirSaveState === "error"
                                                      ? "text-danger"
                                                      : "text-accent hover:text-fg"
                                            }`}
                                            title={`Save this summary directly to Mimir session "${activeMimirSession.title}" via MCP`}
                                        >
                                            {mimirSaveState === "saved" ? (
                                                <Check className="h-3 w-3" />
                                            ) : (
                                                <FileAudio className="h-3 w-3" />
                                            )}
                                            {mimirSaveState === "saving"
                                                ? "Saving to Mimir…"
                                                : mimirSaveState === "saved"
                                                  ? "Saved to Mimir"
                                                  : mimirSaveState === "error"
                                                    ? "Save failed"
                                                    : "Save summary to Mimir"}
                                        </button>
                                    )}
                                </>
                            )}
                        </div>
                    )}
                </div>
            </div>
        </div>
    );
}
