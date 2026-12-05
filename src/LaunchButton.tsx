import { useI18n } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { chooseExecutable, errorText, type Game } from "./library";

export function LaunchButton({ game, compact = false, onError, onChanged }: {
  game: Game;
  onChanged?: () => Promise<void>;
  compact?: boolean;
  onError: (message: string) => void;
}) {
  const { t } = useI18n();
  const label = t("Launch {title}", { title: game.title });
  const [pending, setPending] = useState(false);

  const [missing, setMissing] = useState<"exe" | "rom" | null>(null);

  async function locate() {
    setPending(true);
    try {
      const file = missing === "rom" ? await open({multiple:false}) : await chooseExecutable();
      if (!file) return;
      await invoke("relocate_file", { gameId: game.id, file, rom: missing === "rom" });
      setMissing(null);
      onError("");
      await onChanged?.();
    } catch (reason) { onError(errorText(reason)); }
    finally { setPending(false); }
  }

  async function launch() {
    setPending(true);
    onError("");
    try {
      await invoke("launch_game", { gameId: game.id });
    } catch (reason) {
      const message = errorText(reason);
      if (message === "The ROM file could not be found.") setMissing("rom");
      else if (message === "The game executable could not be found. Update its path in Edit Game.") setMissing("exe");
      onError(message);
    } finally {
      setPending(false);
    }
  }

  if (missing) return <button type="button" disabled={pending} onClick={() => void locate()}>{t(missing === "rom" ? "Locate ROM" : "Locate executable")}</button>;

  return (
    <button type="button" className={compact ? "quick-launch" : "primary launch-game"}
      aria-label={label} title={label}
      disabled={pending} onClick={() => void launch()}>
      <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true">
        <path d="M4 2.5a.7.7 0 0 0-1 .6v7.8a.7.7 0 0 0 1 .6l7-3.9a.7.7 0 0 0 0-1.2z" fill="currentColor" />
      </svg>
      {!compact && (pending ? t("Launching…") : t("Launch"))}
    </button>
  );
}
