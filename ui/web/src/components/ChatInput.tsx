import { type ChangeEvent, type DragEvent, type FormEvent, type KeyboardEvent, useEffect, useRef, useState } from "react";
import {
    BookOpen,
    FileAudio,
    FileText,
    Mic,
    MicOff,
    Paperclip,
    RefreshCw,
    SendHorizonal,
    Square,
    X,
} from "lucide-react";
import { useAppStore } from "../store";
import {
    type MicRecorder,
    type VoiceStatus,
    fetchVoiceStatus,
    startMicRecorder,
    transcribeAudioBlob,
} from "../lib/voice";
import { Button } from "./ui/button";

export function ChatInput() {
    const status = useAppStore((s) => s.status);
    const llamaRunning = useAppStore((s) => s.llamaRunning);
    const streaming = useAppStore((s) => s.streaming);
    const statusLine = useAppStore((s) => s.statusLine);
    const send = useAppStore((s) => s.send);
    const stopGeneration = useAppStore((s) => s.stopGeneration);
    const prompts = useAppStore((s) => s.prompts);
    const selectedPromptId = useAppStore((s) => s.selectedPromptId);
    const selectPrompt = useAppStore((s) => s.selectPrompt);
    const sessionFiles = useAppStore((s) => s.sessionFiles);
    const attachFile = useAppStore((s) => s.attachFile);
    const removeSessionFile = useAppStore((s) => s.removeSessionFile);
    const useKnowledge = useAppStore((s) => s.useKnowledge);
    const setUseKnowledge = useAppStore((s) => s.setUseKnowledge);
    const mimirStatus = useAppStore((s) => s.mimirStatus);
    const activeMimirSession = useAppStore((s) => s.activeMimirSession);
    const setMimirPanelOpen = useAppStore((s) => s.setMimirPanelOpen);
    const attachMimirSession = useAppStore((s) => s.attachMimirSession);
    const attachMimirLive = useAppStore((s) => s.attachMimirLive);
    const clearActiveMimirSession = useAppStore((s) => s.clearActiveMimirSession);
    const [refreshingMimir, setRefreshingMimir] = useState(false);

    const [text, setText] = useState("");
    const [uploadErr, setUploadErr] = useState<string | null>(null);
    const [dragging, setDragging] = useState(false);
    const [voiceStatus, setVoiceStatus] = useState<VoiceStatus | null>(null);
    const [recording, setRecording] = useState(false);
    const [transcribing, setTranscribing] = useState(false);
    const recorderRef = useRef<MicRecorder | null>(null);
    const textareaRef = useRef<HTMLTextAreaElement>(null);
    const fileInputRef = useRef<HTMLInputElement>(null);

    useEffect(() => {
        void fetchVoiceStatus().then(setVoiceStatus);
    }, []);

    const toggleMic = async () => {
        setUploadErr(null);
        if (recording && recorderRef.current) {
            setRecording(false);
            setTranscribing(true);
            try {
                const wav = await recorderRef.current.stop();
                recorderRef.current = null;
                const transcript = await transcribeAudioBlob(wav);
                if (transcript) {
                    setText((prev) => (prev.trim() ? `${prev.trim()} ${transcript}` : transcript));
                    requestAnimationFrame(autoResize);
                }
            } catch (err) {
                setUploadErr((err as Error).message);
            } finally {
                setTranscribing(false);
            }
            return;
        }
        try {
            recorderRef.current = await startMicRecorder();
            setRecording(true);
        } catch (err) {
            setUploadErr(`Mic unavailable: ${(err as Error).message}`);
        }
    };

    const knowledgeCount = status?.knowledge_pack_count ?? 0;

    const autoResize = () => {
        const el = textareaRef.current;
        if (!el) return;
        el.style.height = "auto";
        el.style.height = Math.min(el.scrollHeight, 240) + "px";
    };

    const submit = (e?: FormEvent) => {
        e?.preventDefault();
        const value = text.trim();
        if (!value || !llamaRunning) return;
        setText("");
        requestAnimationFrame(autoResize);
        void send(value);
    };

    const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
        if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            submit();
        }
    };

    const handleFiles = async (files: FileList | null) => {
        if (!files || files.length === 0) return;
        setUploadErr(null);
        for (const file of Array.from(files)) {
            try {
                await attachFile(file);
            } catch (err) {
                setUploadErr((err as Error).message);
            }
        }
    };

    const onFileChange = (e: ChangeEvent<HTMLInputElement>) => {
        void handleFiles(e.target.files);
        e.target.value = "";
    };

    const onDrop = (e: DragEvent<HTMLFormElement>) => {
        e.preventDefault();
        setDragging(false);
        void handleFiles(e.dataTransfer.files);
    };

    return (
        <form
            onSubmit={submit}
            onDragOver={(e) => {
                e.preventDefault();
                setDragging(true);
            }}
            onDragLeave={() => setDragging(false)}
            onDrop={onDrop}
            className="mx-auto w-full max-w-3xl px-4 pb-3"
            autoComplete="off"
        >
            {/* Compact session toolbar: prompt presets, ephemeral RAM docs, offline .zim toggle */}
            <div className="mb-1.5 flex flex-wrap items-center gap-2 px-1 text-xs">
                {prompts.length > 0 && (
                    <label className="inline-flex items-center gap-1.5 text-mute">
                        <span>Persona:</span>
                        <select
                            value={selectedPromptId}
                            onChange={(e) => selectPrompt(e.target.value)}
                            className="rounded-md border border-line-soft bg-bg-2 px-2 py-0.5 text-xs text-fg outline-none focus:border-accent"
                        >
                            {prompts.map((p) => (
                                <option key={p.id} value={p.id}>
                                    {p.name}
                                </option>
                            ))}
                        </select>
                    </label>
                )}

                {knowledgeCount > 0 && (
                    <button
                        type="button"
                        onClick={() => setUseKnowledge(!useKnowledge)}
                        className={`inline-flex items-center gap-1 rounded-md border px-2 py-0.5 text-xs transition-colors ${
                            useKnowledge
                                ? "border-accent bg-accent/15 text-accent"
                                : "border-line-soft bg-bg-2 text-dim hover:text-fg"
                        }`}
                        title="Ground answers using local offline .zim knowledge packs on this stick"
                    >
                        <BookOpen className="h-3 w-3" />
                        <span>Offline Knowledge ({knowledgeCount})</span>
                    </button>
                )}

                <button
                    type="button"
                    onClick={() => setMimirPanelOpen(true)}
                    className={`inline-flex items-center gap-1.5 rounded-md border px-2 py-0.5 text-xs transition-colors ${
                        activeMimirSession
                            ? "border-accent bg-accent/15 text-accent"
                            : "border-line-soft bg-bg-2 text-dim hover:text-fg"
                    }`}
                    title="Connect directly to Mimir over local MCP to pull transcripts or save summaries"
                >
                    <FileAudio className="h-3 w-3" />
                    <span>Mimir</span>
                    {mimirStatus?.available && (
                        <span
                            className={`h-1.5 w-1.5 rounded-full ${
                                mimirStatus.recording_active ? "animate-pulse bg-danger" : "bg-ok"
                            }`}
                        />
                    )}
                </button>

                {activeMimirSession && (
                    <span className="inline-flex items-center gap-1 rounded-md border border-accent/40 bg-accent/10 px-2 py-0.5 text-[11px] text-fg">
                        <span className="max-w-44 truncate">Mimir: {activeMimirSession.title}</span>
                        <button
                            type="button"
                            disabled={refreshingMimir}
                            onClick={async () => {
                                setRefreshingMimir(true);
                                try {
                                    if (activeMimirSession.isLive) {
                                        await attachMimirLive();
                                    } else {
                                        await attachMimirSession(activeMimirSession.id, activeMimirSession.title);
                                    }
                                } finally {
                                    setRefreshingMimir(false);
                                }
                            }}
                            className="rounded p-0.5 text-dim hover:bg-accent/20 hover:text-fg"
                            title="Refresh transcript from Mimir MCP"
                            aria-label="Refresh Mimir transcript"
                        >
                            <RefreshCw className={`h-3 w-3 ${refreshingMimir ? "animate-spin" : ""}`} />
                        </button>
                        <button
                            type="button"
                            onClick={() => void clearActiveMimirSession()}
                            className="rounded p-0.5 text-dim hover:bg-accent/20 hover:text-fg"
                            aria-label="Detach Mimir transcript"
                        >
                            <X className="h-3 w-3" />
                        </button>
                    </span>
                )}

                {sessionFiles
                    .filter((f) => f.id !== activeMimirSession?.docId)
                    .map((f) => (
                    <span
                        key={f.id}
                        className="inline-flex items-center gap-1 rounded-md border border-accent/40 bg-accent/10 px-2 py-0.5 text-[11px] text-fg"
                        title={`In-RAM only (~${f.estimated_tokens} tokens, ${f.chunk_count} chunks). Never touches disk.`}
                    >
                        <FileText className="h-3 w-3 text-accent" />
                        <span className="max-w-36 truncate">{f.name}</span>
                        <span className="text-[10px] text-mute">RAM</span>
                        <button
                            type="button"
                            onClick={() => void removeSessionFile(f.id)}
                            className="ml-0.5 rounded hover:bg-accent/20"
                            aria-label={`Remove ${f.name}`}
                        >
                            <X className="h-3 w-3" />
                        </button>
                    </span>
                ))}
            </div>

            {uploadErr && <div className="mb-1.5 px-2 text-xs text-danger">{uploadErr}</div>}

            <div
                className={`flex items-end gap-2 rounded-xl border bg-bg-2 p-2 shadow-md focus-within:border-accent/50 ${
                    dragging ? "border-accent ring-2 ring-accent/30" : "border-line"
                }`}
            >
                <input
                    ref={fileInputRef}
                    type="file"
                    multiple
                    accept=".txt,.md,.pdf,.json,.csv,.rs,.ts,.tsx,.js,.py,.go,.toml,.yaml,.yml,.log,.html,.css"
                    onChange={onFileChange}
                    className="hidden"
                />
                <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    onClick={() => fileInputRef.current?.click()}
                    title="Attach file in RAM (PDF, Markdown, code, text — zero disk footprint)"
                    aria-label="Attach file in RAM"
                >
                    <Paperclip className="h-4 w-4 text-dim" />
                </Button>

                {voiceStatus?.stt_ready && (
                    <Button
                        type="button"
                        variant={recording ? "danger" : "ghost"}
                        size="icon"
                        disabled={transcribing}
                        onClick={() => void toggleMic()}
                        title={
                            recording
                                ? "Stop recording & transcribe locally"
                                : `Local speech input (${voiceStatus.active_stt_model ?? "STT"})`
                        }
                        aria-label={recording ? "Stop recording" : "Voice input"}
                    >
                        {recording ? (
                            <MicOff className="h-4 w-4" />
                        ) : (
                            <Mic className={`h-4 w-4 ${transcribing ? "animate-pulse text-accent" : "text-dim"}`} />
                        )}
                    </Button>
                )}

                <textarea
                    ref={textareaRef}
                    value={text}
                    onChange={(e) => {
                        setText(e.target.value);
                        autoResize();
                    }}
                    onKeyDown={onKeyDown}
                    disabled={!llamaRunning}
                    rows={1}
                    placeholder="Speak freely. USBuddy doesn't narc… (Enter to send, Shift+Enter for newline)"
                    className="max-h-60 min-h-9 flex-1 resize-none bg-transparent px-2 py-1.5 text-[15px] text-fg outline-none placeholder:text-mute disabled:cursor-not-allowed"
                />
                {streaming ? (
                    <Button variant="secondary" onClick={stopGeneration} title="Stop generating">
                        <Square className="h-3.5 w-3.5" /> Stop
                    </Button>
                ) : (
                    <Button type="submit" variant="primary" disabled={!llamaRunning || !text.trim()}>
                        <SendHorizonal className="h-4 w-4" /> Send
                    </Button>
                )}
            </div>
            <div className="px-2 pt-2 text-xs text-mute">{statusLine}</div>
        </form>
    );
}
