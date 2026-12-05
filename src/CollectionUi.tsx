import { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { useI18n } from "./i18n";
import { type Game, gameStatuses, playtime, errorText } from "./library";

type Change = { refresh: () => Promise<void> };
function useChange(refresh: Change["refresh"]) {
  const [busy, setBusy] = useState(false),
    [error, setError] = useState("");
  async function run(task: () => Promise<unknown>) {
    setBusy(true);
    setError("");
    try {
      await task();
      await refresh();
      return true;
    } catch (e) {
      setError(errorText(e));
      return false;
    } finally {
      setBusy(false);
    }
  }
  return { run, busy, error };
}

export function LibraryList({
  games,
  onOpen,
  refresh,
}: { games: Game[]; onOpen: (id: number) => void } & Change) {
  const { t, text, errorMessage } = useI18n();
  const [selection, setSelection] = useState<number[]>([]);
  const [status, setStatus] = useState<string>("Playing");
  const { run, busy, error } = useChange(refresh);
  const ids = games.filter((g) => selection.includes(g.id)).map((g) => g.id);
  return (
    <section className="collection-list">
      <div className="collection-toolbar">
        <label>
          <input
            type="checkbox"
            checked={!!games.length && ids.length === games.length}
            onChange={(e) =>
              setSelection(e.target.checked ? games.map((g) => g.id) : [])
            }
          />
          {t("Select all")}
        </label>
        <select
          aria-label={t("Status")}
          value={status}
          onChange={(e) => setStatus(e.target.value)}
        >
          {gameStatuses.map((s) => (
            <option key={s} value={s}>
              {t(s)}
            </option>
          ))}
        </select>
        <button
          disabled={busy || !ids.length}
          onClick={async () => {
            if (await run(() => invoke("bulk_status", { ids, status })))
              setSelection([]);
          }}
        >
          {t("Apply to selected")} ({ids.length})
        </button>
      </div>
      {error && <p role="alert">{errorMessage(error)}</p>}
      <table className="sessions">
        <thead>
          <tr>
            {(["Title", "Platform", "Status", "Total Playtime"] as const).map(
              (x) => (
                <th key={x}>{t(x)}</th>
              ),
            )}
          </tr>
        </thead>
        <tbody>
          {games.map((g) => (
            <tr key={g.id}>
              <td>
                <input
                  aria-label={g.title}
                  type="checkbox"
                  checked={ids.includes(g.id)}
                  onChange={(e) =>
                    setSelection(
                      e.target.checked
                        ? [...ids, g.id]
                        : ids.filter((id) => id !== g.id),
                    )
                  }
                />{" "}
                <button onClick={() => onOpen(g.id)}>{g.title}</button>
              </td>
              <td>
                {g.rom_path
                  ? "ROM"
                  : g.steam_app_id
                    ? "Steam"
                    : g.metadata_source === "GOG"
                      ? "GOG"
                      : g.exe_path
                        ? "Windows"
                        : "—"}
              </td>
              <td>{text(g.status)}</td>
              <td>{playtime(g.total_seconds)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}

export function UpNext({
  games,
  onOpen,
  refresh,
}: { games: Game[]; onOpen: (id: number) => void } & Change) {
  const { t, errorMessage } = useI18n();
  const { run, busy, error } = useChange(refresh);
  const queue = games
    .filter((g) => g.next_rank !== null && g.status === "Backlog")
    .sort((a, b) => a.next_rank! - b.next_rank!);
  if (!queue.length) return null;
  return (
    <section className="up-next">
      <h2>{t("Up next")}</h2>
      <ol>
        {queue.map((g, i) => (
          <li key={g.id}>
            <button onClick={() => onOpen(g.id)}>{g.title}</button>
            <button
              disabled={!i || busy}
              aria-label={t("Move up") + " · " + g.title}
              onClick={() =>
                void run(() =>
                  invoke("prioritize", { id: g.id, position: i - 1 }),
                )
              }
            >
              ↑
            </button>
            <button
              disabled={i === queue.length - 1 || busy}
              aria-label={t("Move down") + " · " + g.title}
              onClick={() =>
                void run(() =>
                  invoke("prioritize", { id: g.id, position: i + 1 }),
                )
              }
            >
              ↓
            </button>
          </li>
        ))}
      </ol>
      {error && <p role="alert">{errorMessage(error)}</p>}
    </section>
  );
}

export function CollectionActions({
  game,
  games,
  refresh,
}: { game: Game; games: Game[] } & Change) {
  const { t, errorMessage } = useI18n();
  const { run, busy, error } = useChange(refresh);
  const [other, setOther] = useState(""),
    [otherCover, setOtherCover] = useState(false);
  return (
    <section className="collection-actions">
      {game.status === "Backlog" && (
        <button
          disabled={busy}
          onClick={() =>
            void run(() =>
              invoke("prioritize", {
                id: game.id,
                position: game.next_rank === null ? 3 : null,
              }),
            )
          }
        >
          {t(
            game.next_rank === null ? "Add to Up next" : "Remove from Up next",
          )}
        </button>
      )}
      {game.steam_app_id !== null &&
        (game.steam_prior === null ? (
          <button
            disabled={busy}
            onClick={() =>
              void run(() => invoke("import_steam_history", { id: game.id }))
            }
          >
            {t("Import Steam playtime")}
          </button>
        ) : (
          <p>
            {t("Previous Steam time")} · {playtime(game.steam_prior)}
            <br />
            GameVault · {playtime(game.total_seconds - game.steam_prior)}
          </p>
        ))}
      {games.length > 1 && (
        <details>
          <summary>{t("Merge duplicate")}</summary>
          <p>
            {t(
              "Keep this entry and move the other game's sessions and achievements into it.",
            )}
          </p>
          <select
            aria-label={t("Merge duplicate")}
            value={other}
            onChange={(e) => setOther(e.target.value)}
          >
            <option value="">{t("Choose a game")}</option>
            {games
              .filter((g) => g.id !== game.id)
              .map((g) => (
                <option key={g.id} value={g.id}>
                  {g.title} · {g.exe_path ?? g.metadata_source ?? g.status}
                </option>
              ))}
          </select>
          <label>
            <input
              type="checkbox"
              checked={otherCover}
              onChange={(e) => setOtherCover(e.target.checked)}
            />
            {t("Use the other cover")}
          </label>
          <button
            disabled={busy || !other}
            onClick={async () => {
              if (
                await run(() =>
                  invoke("merge_entries", {
                    keep: game.id,
                    remove: Number(other),
                    otherCover,
                  }),
                )
              )
                setOther("");
            }}
          >
            {t("Confirm merge")}
          </button>
        </details>
      )}
      {error && (
        <p className="error" role="alert">
          {errorMessage(error)}
        </p>
      )}
    </section>
  );
}

export function ReleaseNotes({ firstRun }: { firstRun: boolean }) {
  const { t } = useI18n();
  const [version, setVersion] = useState("");
  useEffect(() => {
    let active = true;
    void getVersion()
      .then((v) => {
        if (!active) return;
        if (firstRun) localStorage.setItem("release-notes-seen", v);
        else if (
          v === "0.2.0" &&
          localStorage.getItem("release-notes-seen") !== v
        )
          setVersion(v);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [firstRun]);
  if (!version) return null;
  return (
    <section className="update-banner">
      <div>
        <strong>
          {t("What's new")} · {version}
        </strong>
        <ul>
          <li>{t("Use List view to change several games at once.")}</li>
          <li>{t("Pick three backlog games for Up next.")}</li>
          <li>{t("Import Steam time or merge duplicates in game details.")}</li>
        </ul>
      </div>
      <button
        onClick={() => {
          localStorage.setItem("release-notes-seen", version);
          setVersion("");
        }}
      >
        {t("Close")}
      </button>
    </section>
  );
}
