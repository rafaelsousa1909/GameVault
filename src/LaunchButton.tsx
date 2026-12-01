import { useI18n } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { errorText, type Game } from "./library";

export function LaunchButton({ game, compact = false, onError }: {
  game: Game;
  compact?: boolean;
  onError: (message: string) => void;
}) {
  const { t } = useI18n();
  const label = t("Launch {title}", { title: game.title });
  const [pending, setPending] = useState(false);

  async function launch() {
    setPending(true);
    onError("");
    try {
      await invoke("launch_game", { gameId: game.id });
    } catch (reason) {
      onError(errorText(reason));
    } finally {
      setPending(false);
    }
  }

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
