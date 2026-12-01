import { useI18n } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { CloseButton, Modal } from "./LibraryUi";
import { chooseExecutable, errorText, type SteamInstall } from "./library";

type SteamRow = SteamInstall & { selected: boolean };

export function SteamImport({
  onClose, onImported,
}: {
  onClose: () => void;
  onImported: (count: number) => void;
}) {
  const { t, errorMessage } = useI18n();
  const [games, setGames] = useState<SteamRow[] | null>(null);
  const [picking, setPicking] = useState<number | null>(null);
  const [importing, setImporting] = useState(false);
  const [error, setError] = useState("");
  const locked = importing || picking !== null;

  useEffect(() => {
    let active = true;
    void invoke<SteamInstall[]>("scan_steam_library").then(
      (detected) => {
        if (active) setGames(detected.map((game) => ({ ...game, selected: game.exe_path !== null })));
      },
      (reason: unknown) => { if (active) setError(errorText(reason)); },
    );
    return () => { active = false; };
  }, []);

  async function pick(game: SteamRow) {
    setPicking(game.steam_app_id);
    setError("");
    try {
      const path = await chooseExecutable(game.install_dir);
      if (path === null) return;
      setGames((rows) => rows?.map((row) => row.steam_app_id === game.steam_app_id
        ? { ...row, exe_path: path, selected: true }
        : row) ?? null);
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setPicking(null);
    }
  }

  const selected = games?.filter((game) => game.selected && game.exe_path !== null) ?? [];

  async function importGames() {
    if (selected.length === 0 || locked) return;
    setImporting(true);
    setError("");
    const saved = new Set<number>();
    const failures: string[] = [];
    for (const game of selected) {
      try {
        await invoke<number>("add_game", {
          title: game.title,
          exePath: game.exe_path,
          status: "Playing",
          steamAppId: game.steam_app_id,
        });
        saved.add(game.steam_app_id);
      } catch (reason) {
        failures.push(`${game.title} — ${errorText(reason)}`);
      }
    }
    setImporting(false);
    setError(failures.join("\n"));
    if (saved.size > 0) {
      onImported(saved.size);
      const remaining = games?.filter((game) => !saved.has(game.steam_app_id)) ?? [];
      setGames(remaining);
      if (remaining.length === 0) onClose();
    }
  }

  return (
    <Modal titleId="steam-title" className="steam-dialog" onClose={() => { if (!locked) onClose(); }}>
      <header className="dialog-heading">
        <h2 id="steam-title">{t("Import from Steam")}</h2>
        <CloseButton onClose={onClose} disabled={locked} />
      </header>
      <div className="steam-body">
        {error && <p className="error steam-errors" role="alert" title={error}>{errorMessage(error)}</p>}
        {games === null ? (
          !error && <p className="muted" role="status">{t("Scanning Steam libraries…")}</p>
        ) : games.length === 0 ? (
          <p className="muted">{t("No untracked Steam installations found.")}</p>
        ) : (
          <ul className="steam-list">
            {games.map((game) => (
              <li key={game.steam_app_id}>
                <label className="steam-game">
                  <input
                    type="checkbox"
                    checked={game.selected}
                    disabled={locked || game.exe_path === null}
                    onChange={(event) => {
                      const selected = event.target.checked;
                      setGames((rows) => rows?.map((row) => row.steam_app_id === game.steam_app_id
                        ? { ...row, selected }
                        : row) ?? null);
                    }}
                  />
                  <SteamThumbnail appId={game.steam_app_id} />
                  <span>
                    <strong>{game.title}</strong>
                    <small className="selectable" title={game.exe_path ?? game.install_dir}>
                      {game.exe_path ?? t("Choose a game executable")}
                    </small>
                  </span>
                </label>
                <button type="button" onClick={() => void pick(game)} disabled={locked}>{t("Browse")}</button>
              </li>
            ))}
          </ul>
        )}
      </div>
      <footer className="dialog-actions steam-actions">
        <button type="button" disabled={locked} onClick={onClose}>{t("Close")}</button>
        <button type="button" className="primary" disabled={locked || selected.length === 0} onClick={() => void importGames()}>
          {importing ? t("Importing…") : selected.length === 0 ? t("Import games")
            : t(selected.length === 1 ? "Import {count} game" : "Import {count} games", { count: selected.length })}
        </button>
      </footer>
    </Modal>
  );
}

function SteamThumbnail({ appId }: { appId: number }) {
  const [failed, setFailed] = useState(false);
  return (
    <span className="steam-thumbnail" aria-hidden="true">
      {failed ? (
        <svg width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="currentColor">
          <path d="M3 5.5h14v9H3zm0 6 4-3 3 2 3-3 4 3" />
        </svg>
      ) : <img alt="" loading="lazy" decoding="async" referrerPolicy="no-referrer"
        src={`https://cdn.cloudflare.steamstatic.com/steam/apps/${appId}/header.jpg`}
        onError={() => setFailed(true)} />}
    </span>
  );
}
