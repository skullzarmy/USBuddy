// Typed client for USBuddy's native Mimir MCP endpoints (`/api/mimir/*`).

import type { SessionDocSummary } from "./api";

export type MimirTransport = "http" | "stdio" | "none";

export interface MimirStatus {
    available: boolean;
    transport: MimirTransport;
    http_url: string | null;
    binary_path: string | null;
    recording_active: boolean;
    session_count: number | null;
    hint: string | null;
}

export interface MimirSession {
    id: string;
    title?: string | null;
    started_at?: string | null;
    ended_at?: string | null;
    utterance_count?: number | null;
    has_summary?: boolean | null;
    summary_markdown?: string | null;
}

export interface MimirSearchHit {
    session_id?: string;
    session_title?: string | null;
    speaker?: string | null;
    text?: string;
    snippet?: string;
    started_at?: string | null;
}

export interface MimirAttachResponse {
    transport: MimirTransport;
    session_id?: string;
    doc: SessionDocSummary;
    transcript_chars: number;
    preview?: string;
}

async function parseJsonOrThrow<T>(res: Response): Promise<T> {
    const body = await res.json().catch(() => ({}));
    if (!res.ok) {
        const msg = (body as { error?: string }).error || `Mimir request failed (HTTP ${res.status})`;
        throw new Error(msg);
    }
    return body as T;
}

export async function fetchMimirStatus(): Promise<MimirStatus> {
    try {
        const res = await fetch("/api/mimir/status");
        if (!res.ok) {
            return {
                available: false,
                transport: "none",
                http_url: null,
                binary_path: null,
                recording_active: false,
                session_count: null,
                hint: null,
            };
        }
        return (await res.json()) as MimirStatus;
    } catch {
        return {
            available: false,
            transport: "none",
            http_url: null,
            binary_path: null,
            recording_active: false,
            session_count: null,
            hint: null,
        };
    }
}

export async function fetchMimirSessions(): Promise<{ transport: MimirTransport; sessions: MimirSession[] }> {
    const res = await fetch("/api/mimir/sessions");
    const data = await parseJsonOrThrow<{ transport: MimirTransport; sessions: unknown }>(res);
    return {
        transport: data.transport,
        sessions: Array.isArray(data.sessions) ? (data.sessions as MimirSession[]) : [],
    };
}

export async function attachMimirSessionApi(
    sessionId: string,
    opts?: { title?: string | null; view?: "cleaned" | "raw" | "diff" },
): Promise<MimirAttachResponse> {
    const res = await fetch(`/api/mimir/sessions/${encodeURIComponent(sessionId)}/attach`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
            view: opts?.view ?? "cleaned",
            title: opts?.title ?? undefined,
        }),
    });
    return parseJsonOrThrow<MimirAttachResponse>(res);
}

export async function attachMimirLiveApi(lastN = 80): Promise<MimirAttachResponse> {
    const res = await fetch("/api/mimir/live/attach", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ last_n: lastN }),
    });
    return parseJsonOrThrow<MimirAttachResponse>(res);
}

export async function searchMimirTranscriptsApi(
    query: string,
    limit = 15,
): Promise<{ transport: MimirTransport; hits: MimirSearchHit[] }> {
    const res = await fetch("/api/mimir/search", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ query, limit }),
    });
    const data = await parseJsonOrThrow<{ transport: MimirTransport; hits: unknown }>(res);
    return {
        transport: data.transport,
        hits: Array.isArray(data.hits) ? (data.hits as MimirSearchHit[]) : [],
    };
}

export async function startMimirRecordingApi(opts?: { title?: string; diarizeMic?: boolean }): Promise<string> {
    const res = await fetch("/api/mimir/recording/start", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
            title: opts?.title?.trim() || undefined,
            diarize_mic: Boolean(opts?.diarizeMic),
        }),
    });
    const data = await parseJsonOrThrow<{ result: string }>(res);
    return data.result;
}

export async function stopMimirRecordingApi(): Promise<string> {
    const res = await fetch("/api/mimir/recording/stop", {
        method: "POST",
    });
    const data = await parseJsonOrThrow<{ result: string }>(res);
    return data.result;
}

export async function saveMimirSummaryApi(
    sessionId: string,
    summaryMarkdown: string,
    opts?: { title?: string; template?: string },
): Promise<string> {
    const res = await fetch(`/api/mimir/sessions/${encodeURIComponent(sessionId)}/summary`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
            summary_markdown: summaryMarkdown,
            title: opts?.title,
            template: opts?.template ?? "meeting",
        }),
    });
    const data = await parseJsonOrThrow<{ result: string }>(res);
    return data.result;
}
