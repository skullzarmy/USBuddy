/**
 * Local voice helpers for USBuddy Web UI (Whistle, whisper.cpp, sherpa-onnx, Piper, Kokoro).
 * Records 16 kHz mono 16-bit PCM WAV directly in the browser using Web Audio API —
 * zero external libraries, zero network calls outside localhost.
 */

export interface VoiceStatus {
    active_stt_model: string | null;
    active_tts_model: string | null;
    wyoming_stt_port: number;
    wyoming_tts_port: number;
    wyoming_stt_running: boolean;
    wyoming_tts_running: boolean;
    stt_ready: boolean;
    tts_ready: boolean;
}

export async function fetchVoiceStatus(): Promise<VoiceStatus | null> {
    try {
        const res = await fetch("/api/voice/status");
        if (!res.ok) return null;
        return (await res.json()) as VoiceStatus;
    } catch {
        return null;
    }
}

export async function transcribeAudioBlob(wav: Blob): Promise<string> {
    const res = await fetch("/api/voice/transcribe", {
        method: "POST",
        headers: { "Content-Type": "audio/wav" },
        body: wav,
    });
    if (!res.ok) {
        const err = (await res.json().catch(() => ({}))) as { error?: string };
        throw new Error(err.error ?? `Transcription failed (${res.status})`);
    }
    const data = (await res.json()) as { text: string };
    return data.text ?? "";
}

export interface MicRecorder {
    stop(): Promise<Blob>;
}

/**
 * Starts recording microphone audio and encodes to 16 kHz mono 16-bit PCM WAV
 * when `stop()` is called. Works cleanly with Whistle (`whistle.cact`),
 * `whisper.cpp`, and `sherpa-onnx` without needing ffmpeg.
 */
export async function startMicRecorder(): Promise<MicRecorder> {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    const audioCtx = new AudioContext();
    const source = audioCtx.createMediaStreamSource(stream);
    const processor = audioCtx.createScriptProcessor(4096, 1, 1);
    const chunks: Float32Array[] = [];

    processor.onaudioprocess = (e) => {
        const input = e.inputBuffer.getChannelData(0);
        chunks.push(new Float32Array(input));
    };

    source.connect(processor);
    processor.connect(audioCtx.destination);

    return {
        async stop(): Promise<Blob> {
            processor.disconnect();
            source.disconnect();
            stream.getTracks().forEach((t) => t.stop());
            const sampleRate = audioCtx.sampleRate;
            await audioCtx.close();

            const totalLen = chunks.reduce((acc, c) => acc + c.length, 0);
            const merged = new Float32Array(totalLen);
            let offset = 0;
            for (const c of chunks) {
                merged.set(c, offset);
                offset += c.length;
            }
            const resampled = downsampleTo16k(merged, sampleRate);
            return encodeWav16kMono(resampled);
        },
    };
}

function downsampleTo16k(samples: Float32Array, fromRate: number): Float32Array {
    const targetRate = 16000;
    if (fromRate === targetRate) return samples;
    const ratio = fromRate / targetRate;
    const outLen = Math.max(1, Math.round(samples.length / ratio));
    const out = new Float32Array(outLen);
    for (let i = 0; i < outLen; i++) {
        const start = Math.floor(i * ratio);
        const end = Math.min(samples.length, Math.floor((i + 1) * ratio));
        let sum = 0;
        let count = 0;
        for (let j = start; j < end; j++) {
            sum += samples[j];
            count++;
        }
        out[i] = count > 0 ? sum / count : 0;
    }
    return out;
}

function encodeWav16kMono(samples: Float32Array): Blob {
    const dataBytes = samples.length * 2;
    const buf = new ArrayBuffer(44 + dataBytes);
    const view = new DataView(buf);
    writeAscii(view, 0, "RIFF");
    view.setUint32(4, 36 + dataBytes, true);
    writeAscii(view, 8, "WAVE");
    writeAscii(view, 12, "fmt ");
    view.setUint32(16, 16, true);
    view.setUint16(20, 1, true); // PCM
    view.setUint16(22, 1, true); // mono
    view.setUint32(24, 16000, true);
    view.setUint32(28, 32000, true);
    view.setUint16(32, 2, true);
    view.setUint16(34, 16, true);
    writeAscii(view, 36, "data");
    view.setUint32(40, dataBytes, true);
    let pos = 44;
    for (let i = 0; i < samples.length; i++) {
        const clamped = Math.max(-1, Math.min(1, samples[i]));
        view.setInt16(pos, clamped < 0 ? clamped * 0x8000 : clamped * 0x7fff, true);
        pos += 2;
    }
    return new Blob([buf], { type: "audio/wav" });
}

function writeAscii(view: DataView, offset: number, str: string) {
    for (let i = 0; i < str.length; i++) {
        view.setUint8(offset + i, str.charCodeAt(i));
    }
}
