import { useState } from "react";
import {
    AlertTriangle,
    Cpu,
    Glasses,
    Lock,
    LockOpen,
    PanelLeftClose,
    PanelLeftOpen,
    Plus,
    Save,
    X,
} from "lucide-react";
import { useAppStore, selectedModel } from "../store";
import { Button } from "./ui/button";
import { Switch } from "./ui/switch";
import { Tooltip, TooltipContent, TooltipTrigger } from "./ui/tooltip";
import { confirmDialog } from "./ui/confirm-dialog";

const BACKEND_LABELS: Record<string, string> = {
    metal: "Metal",
    cuda: "CUDA",
    vulkan: "Vulkan",
    rocm: "ROCm",
    cpu: "CPU",
};

export function Header() {
    const sidebarOpen = useAppStore((s) => s.sidebarOpen);
    const toggleSidebar = useAppStore((s) => s.toggleSidebar);
    const status = useAppStore((s) => s.status);
    const llamaRunning = useAppStore((s) => s.llamaRunning);
    const saveChats = useAppStore((s) => s.saveChats);
    const setSaveChats = useAppStore((s) => s.setSaveChats);
    const newChat = useAppStore((s) => s.newChat);
    const tokensPerSec = useAppStore((s) => s.tokensPerSec);
    const vaultEnabled = useAppStore((s) => s.vaultEnabled);
    const vaultUnlocked = useAppStore((s) => s.vaultUnlocked);
    const enableVault = useAppStore((s) => s.enableVault);
    const unlockVault = useAppStore((s) => s.unlockVault);
    const lockVault = useAppStore((s) => s.lockVault);
    const model = useAppStore(selectedModel);

    const [dismissSpeedWarn, setDismissSpeedWarn] = useState(false);
    const [vaultModalOpen, setVaultModalOpen] = useState(false);
    const [passphrase, setPassphrase] = useState("");
    const [confirmPassphrase, setConfirmPassphrase] = useState("");
    const [vaultErr, setVaultErr] = useState<string | null>(null);

    const onToggleSave = async (next: boolean) => {
        if (next) {
            const ok = await confirmDialog({
                title: "Save conversations to the drive?",
                description: vaultEnabled ? (
                    <>
                        Saved chats will be encrypted with your on-drive vault under{" "}
                        <code className="font-mono">.usbuddy/chats/</code>.
                    </>
                ) : (
                    <>
                        Saved chats live under <code className="font-mono">.usbuddy/chats/</code> on this USB stick in
                        plaintext unless you enable the Encrypted Vault. Keep incognito on for zero trace.
                    </>
                ),
                confirmLabel: "Enable memory",
            });
            if (!ok) return;
        }
        await setSaveChats(next);
    };

    const onVaultSubmit = async (e: React.FormEvent) => {
        e.preventDefault();
        setVaultErr(null);
        if (!vaultEnabled && passphrase !== confirmPassphrase) {
            setVaultErr("Passphrases do not match.");
            return;
        }
        try {
            if (vaultEnabled) {
                await unlockVault(passphrase);
            } else {
                await enableVault(passphrase);
            }
            setPassphrase("");
            setConfirmPassphrase("");
            setVaultModalOpen(false);
        } catch (err) {
            setVaultErr((err as Error).message);
        }
    };

    const backendLabel = status?.gpu_backend ? BACKEND_LABELS[status.gpu_backend] : undefined;
    const speedWarning = !dismissSpeedWarn ? status?.drive_speed?.warning : null;

    return (
        <div className="shrink-0">
            <header className="flex h-13 items-center gap-2.5 border-b border-line-soft px-3">
                <Button
                    variant="ghost"
                    size="icon"
                    onClick={toggleSidebar}
                    title={sidebarOpen ? "Hide sidebar" : "Show sidebar"}
                    aria-label={sidebarOpen ? "Hide sidebar" : "Show sidebar"}
                    aria-expanded={sidebarOpen}
                >
                    {sidebarOpen ? <PanelLeftClose className="h-5 w-5" /> : <PanelLeftOpen className="h-5 w-5" />}
                </Button>

                <div className="flex min-w-0 flex-1 items-center gap-2">
                    <span className="truncate text-sm font-semibold text-fg">
                        {llamaRunning && model ? model.label : "USBuddy"}
                    </span>
                    {llamaRunning && backendLabel && (
                        <span
                            className="inline-flex items-center gap-1 rounded-md border border-line-soft bg-elev px-1.5 py-0.5 font-mono text-[10px] text-dim"
                            title="Active llama.cpp compute backend"
                        >
                            <Cpu className="h-3 w-3 text-accent" />
                            {backendLabel}
                        </span>
                    )}
                    {llamaRunning && tokensPerSec !== null && (
                        <span className="rounded-md bg-elev px-1.5 py-0.5 font-mono text-[10px] text-mute">
                            {tokensPerSec} tok/s
                        </span>
                    )}
                </div>

                {/* On-drive encrypted vault pill */}
                <Tooltip>
                    <TooltipTrigger asChild>
                        <Button
                            variant="ghost"
                            size="sm"
                            onClick={() => {
                                if (vaultEnabled && vaultUnlocked) {
                                    void lockVault();
                                } else {
                                    setVaultErr(null);
                                    setPassphrase("");
                                    setConfirmPassphrase("");
                                    setVaultModalOpen(true);
                                }
                            }}
                            className="text-xs text-dim"
                        >
                            {vaultEnabled ? (
                                vaultUnlocked ? (
                                    <LockOpen className="h-3.5 w-3.5 text-ok" />
                                ) : (
                                    <Lock className="h-3.5 w-3.5 text-warn" />
                                )
                            ) : (
                                <Lock className="h-3.5 w-3.5 text-mute" />
                            )}
                            <span>
                                {vaultEnabled ? (vaultUnlocked ? "Vault open" : "Unlock vault") : "Encrypt vault"}
                            </span>
                        </Button>
                    </TooltipTrigger>
                    <TooltipContent side="bottom">
                        {vaultEnabled
                            ? vaultUnlocked
                                ? "Argon2id + XChaCha20-Poly1305 vault unlocked in RAM. Click to lock & zeroize key."
                                : "Vault is locked. Click to unlock encrypted chats and tokens."
                            : "Optionally encrypt saved chats & tokens on the USB stick with a passphrase."}
                    </TooltipContent>
                </Tooltip>

                <Tooltip>
                    <TooltipTrigger asChild>
                        <label
                            htmlFor="memory-switch"
                            className="flex cursor-pointer items-center gap-2 rounded-lg px-2 py-1 text-xs text-dim hover:bg-elev"
                        >
                            {saveChats ? <Save className="h-4 w-4 text-accent" /> : <Glasses className="h-4 w-4" />}
                            <span>{saveChats ? "Memory on" : "Incognito"}</span>
                            <Switch
                                id="memory-switch"
                                checked={saveChats}
                                onCheckedChange={(v) => void onToggleSave(v)}
                            />
                        </label>
                    </TooltipTrigger>
                    <TooltipContent side="bottom">
                        {saveChats
                            ? "Chats saved to .usbuddy/chats/ on your stick. Toggle off for incognito — RAM only, zero trace."
                            : "Incognito: pure RAM. Nothing hits disk, nothing leaves a trace. Toggle on to save to your stick."}
                    </TooltipContent>
                </Tooltip>

                <Button variant="outline" size="sm" onClick={newChat} title="Start a fresh conversation">
                    <Plus className="h-3.5 w-3.5" /> New chat
                </Button>
            </header>

            {speedWarning && (
                <div className="flex items-center gap-2 border-b border-warn/30 bg-warn/10 px-4 py-1.5 text-xs text-warn">
                    <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                    <span className="flex-1">{speedWarning}</span>
                    <button
                        type="button"
                        onClick={() => setDismissSpeedWarn(true)}
                        className="rounded p-0.5 hover:bg-warn/20"
                        aria-label="Dismiss speed warning"
                    >
                        <X className="h-3.5 w-3.5" />
                    </button>
                </div>
            )}

            {vaultModalOpen && (
                <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4">
                    <form
                        onSubmit={onVaultSubmit}
                        className="w-full max-w-sm rounded-xl border border-line bg-bg-2 p-4 shadow-xl"
                    >
                        <h2 className="text-sm font-semibold text-fg">
                            {vaultEnabled ? "Unlock Encrypted Vault" : "Enable On-Drive Encrypted Vault"}
                        </h2>
                        <p className="mt-1 text-xs text-dim">
                            {vaultEnabled
                                ? "Enter your passphrase to unlock saved chats and tokens in RAM. Auto-locks on idle."
                                : "Uses Argon2id + XChaCha20-Poly1305 to encrypt saved chats & tokens on the USB stick. Min 8 characters. Keep your passphrase safe — there is no cloud recovery."}
                        </p>
                        <input
                            type="password"
                            autoFocus
                            value={passphrase}
                            onChange={(e) => setPassphrase(e.target.value)}
                            placeholder="Passphrase (min 8 chars)"
                            className="mt-3 w-full rounded-lg border border-line bg-bg px-3 py-2 text-sm text-fg outline-none focus:border-accent"
                        />
                        {!vaultEnabled && (
                            <input
                                type="password"
                                value={confirmPassphrase}
                                onChange={(e) => setConfirmPassphrase(e.target.value)}
                                placeholder="Confirm passphrase"
                                className="mt-2 w-full rounded-lg border border-line bg-bg px-3 py-2 text-sm text-fg outline-none focus:border-accent"
                            />
                        )}
                        {vaultErr && <p className="mt-2 text-xs text-danger">{vaultErr}</p>}
                        <div className="mt-4 flex justify-end gap-2">
                            <Button type="button" variant="ghost" size="sm" onClick={() => setVaultModalOpen(false)}>
                                Cancel
                            </Button>
                            <Button
                                type="submit"
                                variant="primary"
                                size="sm"
                                disabled={
                                    passphrase.length < 8 || (!vaultEnabled && confirmPassphrase.length < 8)
                                }
                            >
                                {vaultEnabled ? "Unlock" : "Encrypt & enable"}
                            </Button>
                        </div>
                    </form>
                </div>
            )}
        </div>
    );
}
