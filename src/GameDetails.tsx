import { useI18n } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState, type FormEvent } from "react";
import { Artwork, StatusOptions } from "./LibraryUi";
import { AchievementProgress, GameAchievements, useGameAchievements } from "./GameAchievements";
import { EditGame } from "./EditGame";
import { LaunchButton } from "./LaunchButton";
import {
  chooseExecutable, errorText, playtime, sessionTime, type Game, type GameSession, type SteamMatch, type TrackingStatus,
} from "./library";

function formatDate(value: string, formatter: Intl.DateTimeFormat) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : formatter.format(date);
}

export function GameDetails({
  game, tracking, onClose, onChanged, onDeleted,
}: {
  game: Game;
  tracking: TrackingStatus | null;
  onClose: () => void;
  onChanged: () => Promise<void>;
  onDeleted: () => void;
}) {
  const { t, text, locale, errorMessage } = useI18n();
  const sessionDate = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" });
  const [history, setHistory] = useState<GameSession[] | null>(null);
  const [tab, setTab] = useState<"overview" | "achievements" | "sessions">("overview");
  const [editing, setEditing] = useState(false);
  const [historyError, setHistoryError] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState<"search" | "metadata" | "status" | "delete" | "link" | null>(null);
  const [matching, setMatching] = useState(false);
  const [search, setSearch] = useState(game.title);
  const [matches, setMatches] = useState<SteamMatch[] | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const live = tracking?.game_id === game.id ? tracking : null;
  const historyVersion = live ? Math.floor(live.session_seconds / 60) : -1;
  const collection = useGameAchievements(game.id);
  const earned = collection.achievements?.filter((item) => item.game_id === game.id) ?? [];
  const sessions = history?.map((session, index) => ({
    ...session,
    seconds: index === 0 && session.ended_at === null && live ? live.session_seconds : session.duration_seconds,
  }));
  const sessionTotals = sessions?.reduce(({ total, longest }, session) => ({
    total: total + session.seconds,
    longest: Math.max(longest, session.seconds),
  }), { total: 0, longest: 0 });

  useEffect(() => {
    document.getElementById("detail-back")?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    function escape(event: KeyboardEvent) {
      if (event.key === "Escape" && !event.defaultPrevented && !document.querySelector("dialog[open]")) {
        event.preventDefault();
        onClose();
      }
    }
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, [onClose]);

  useEffect(() => {
    if (tab !== "sessions") return;
    let active = true;
    void invoke<GameSession[]>("get_game_sessions", { gameId: game.id }).then(
      (sessions) => {
        if (active) {
          setHistory(sessions);
          setHistoryError("");
        }
      },
      (reason: unknown) => { if (active) setHistoryError(errorText(reason)); },
    );
    return () => { active = false; };
  }, [game.id, historyVersion, tab]);

  async function runAction(action: NonNullable<typeof busy>, work: () => Promise<void>) {
    setBusy(action);
    setError("");
    setNotice("");
    try {
      await work();
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(null);
    }
  }

  function updateStatus(status: string) {
    void runAction("status", async () => {
      await invoke("update_game_status", { gameId: game.id, status });
      await onChanged();
    });
  }

  function applyMatch(steamAppId: number) {
    void runAction("metadata", async () => {
      await invoke("apply_game_metadata", { gameId: game.id, steamAppId });
      await onChanged();
      setMatching(false);
      setMatches(null);
      setNotice("Steam metadata updated.");
    });
  }

  function searchMatches(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!search.trim()) return;
    void runAction("search", async () => {
      setMatches(null);
      setMatches(await invoke<SteamMatch[]>("search_metadata", { query: search }));
    });
  }

  function remove() {
    void runAction("delete", async () => {
      await invoke("delete_game", { id: game.id });
      onDeleted();
    });
  }

  function linkExecutable() {
    void runAction("link", async () => {
      const exePath = await chooseExecutable();
      if (!exePath) return;
      await invoke("link_game_executable", { gameId: game.id, exePath });
      await onChanged();
      setNotice("Executable linked.");
    });
  }

  return (
    <main className="library game-detail view-enter" aria-labelledby="detail-title">
      <button id="detail-back" className="detail-back" type="button" onClick={onClose}>{t("← Back to Library")}</button>
      <header className="detail-hero">
        <Artwork path={game.banner_path ?? game.cover_path} title={game.title} gameId={game.id} type="hero" />
        <div className="detail-feature">
          <div className="detail-cover"><Artwork path={game.cover_path} title={game.title} gameId={game.id} type="poster" /></div>
          <div className="detail-heading">
            <h2 id="detail-title">{game.title}</h2>
            <div className="detail-launch-row">
              {game.exe_path ? <>
                <p>{t("{time} played", { time: playtime(game.total_seconds) })}</p>
                <LaunchButton game={game} onError={setError} />
              </> : (
                <button className="primary" type="button" disabled={busy !== null} onClick={linkExecutable}>{t("Link Executable")}</button>
              )}
            </div>
          </div>
        </div>
      </header>

      {error && <p className="error detail-feedback detail-message" role="alert" title={error}>{errorMessage(error)}</p>}
      {notice && <p className="detail-feedback detail-message" role="status">{text(notice)}</p>}
      <div className="detail-tabs filters" role="group" aria-label={t("Game details")}>
        <button type="button" aria-pressed={tab === "overview"} onClick={() => setTab("overview")}>{t("Overview")}</button>
        <button type="button" aria-pressed={tab === "achievements"} onClick={() => setTab("achievements")}>{t("Achievements")}</button>
        <button type="button" aria-pressed={tab === "sessions"} onClick={() => setTab("sessions")}>{t("Sessions")}</button>
      </div>
      {tab === "achievements" && (
        <div className="detail-body view-enter"><GameAchievements gameId={game.id} collection={collection} /></div>
      )}
      {tab === "sessions" && <div className="detail-body view-enter">
        <section className="detail-section" aria-labelledby="sessions-title">
          <h3 id="sessions-title">{t("Session history")}</h3>
          {sessions && sessionTotals && !historyError && (
            <dl className="session-summary">
              <div><dt>{t("Total Sessions")}</dt><dd>{sessions.length}</dd></div>
              <div><dt>{t("Average Session")}</dt><dd>{sessionTime(sessions.length ? Math.round(sessionTotals.total / sessions.length) : 0)}</dd></div>
              <div><dt>{t("Longest Session")}</dt><dd>{sessionTime(sessionTotals.longest)}</dd></div>
            </dl>
          )}
          {historyError ? <p className="error" role="alert" title={historyError}>{errorMessage(historyError)}</p> : !sessions ? (
            <p className="muted">{t("Loading sessions…")}</p>
          ) : sessions.length === 0 ? (
            <p className="muted">{t("No sessions recorded yet.")}</p>
          ) : (
            <table className="sessions">
              <thead><tr><th scope="col">{t("Started")}</th><th scope="col">{t("Duration")}</th></tr></thead>
              <tbody>
                {sessions.map((session) => (
                  <tr key={session.id}>
                    <td><time dateTime={session.started_at}>{formatDate(session.started_at, sessionDate)}</time></td>
                    <td>{sessionTime(session.seconds)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>
      </div>}
      {tab === "overview" && <div className="detail-body overview-grid view-enter">
        <section className="detail-section overview-about" aria-labelledby="about-title">
          <h3 id="about-title">{t("About the game")}</h3>
          {game.genres.length > 0 && (
            <ul className="genres" aria-label={t("Genres")}>
              {game.genres.map((genre) => <li key={genre}>{text(genre)}</li>)}
            </ul>
          )}
          <p className={game.description ? "description" : "muted"}>
            {game.description || t("No Steam description available.")}
          </p>
          <dl className="game-facts">
            {game.developer && <div><dt>{t("Developer")}</dt><dd>{game.developer}</dd></div>}
            {game.release_date && <div><dt>{t("Release date")}</dt><dd>{game.release_date}</dd></div>}
            {game.steam_app_id !== null && <div><dt>{t("Steam App ID")}</dt><dd>{game.steam_app_id}</dd></div>}
            <div className="game-executable">
              <dt>{t("Executable")}</dt>
              {game.exe_path ? <dd className="selectable">{game.exe_path}</dd> : (
                <dd className="unlinked-executable">
                  <span>{game.status === "Backlog" ? t("Not installed (Backlog)") : t("Not installed")}</span>
                  <button type="button" disabled={busy !== null} onClick={linkExecutable}>{t("Attach .exe")}</button>
                </dd>
              )}
            </div>
          </dl>
        </section>
        <aside className="overview-actions" aria-label={t("Progress and game actions")}>
        <div className="detail-progress">
          <h3>{t("Progress")}</h3>
          <AchievementProgress unlocked={earned.filter((item) => item.unlocked).length} total={earned.length} />
        </div>
        <div className="progress-stats">
          <dl className="progress-tile detail-playtime">
            <dt>{t("Total Playtime")}</dt>
            <dd>{playtime(game.total_seconds)}</dd>
          </dl>
          <label className="progress-tile field">
            <span>{t("Status")}</span>
            <select value={game.status} onChange={(event) => updateStatus(event.target.value)} disabled={busy !== null}>
              <StatusOptions current={game.status} />
            </select>
          </label>
        </div>
        <div className="progress-actions">
            <button type="button" disabled={busy !== null} onClick={() => setEditing(true)}>{t("Edit Game")}</button>
            <button type="button" disabled={busy !== null || game.steam_app_id === null}
              onClick={() => { if (game.steam_app_id !== null) void applyMatch(game.steam_app_id); }}>
              {busy === "metadata" && !matching ? t("Refreshing…") : t("Refresh metadata")}
            </button>
            <button type="button" disabled={busy !== null} aria-expanded={matching} onClick={() => {
              if (!matching) {
                setSearch(game.title);
                setMatches(null);
              }
              setMatching(!matching);
              setError("");
            }}>
              {game.steam_app_id === null ? t("Find match") : t("Change match")}
            </button>
        </div>

        {matching && (
          <section className="match-panel" aria-label={t("Steam metadata match")}>
            <form className="search-match" onSubmit={searchMatches}>
              <input aria-label={t("Search Steam by title")} value={search} onChange={(event) => setSearch(event.target.value)} disabled={busy !== null} />
              <button className="primary" disabled={busy !== null || !search.trim()}>{busy === "search" ? t("Searching…") : t("Search Steam")}</button>
            </form>
            {matches && (matches.length === 0 ? <p className="muted">{t("No Steam results for this title.")}</p> : (
              <ul className="match-list">
                {matches.map((match) => (
                  <li key={match.steam_app_id}>
                    <button className="match-result" type="button" disabled={busy !== null} onClick={() => applyMatch(match.steam_app_id)}>
                      <span className="match-thumbnail">
                        {match.tiny_image && <img src={match.tiny_image} loading="lazy" decoding="async" alt="" referrerPolicy="no-referrer" />}
                      </span>
                      <span>{match.title}<small>{t("App ID")} {match.steam_app_id}</small></span>
                    </button>
                  </li>
                ))}
              </ul>
            ))}
            {busy === "metadata" && <p className="muted" role="status">{t("Saving Steam metadata…")}</p>}
          </section>
        )}

        <footer className="delete-game">
          {confirmDelete ? (
            <>
              <p>{t("Remove this game and its session history?")}</p>
              <button type="button" onClick={() => setConfirmDelete(false)} disabled={busy === "delete"}>{t("Cancel")}</button>
              <button type="button" className="danger" onClick={remove} disabled={busy !== null}>
                {busy === "delete" ? t("Deleting…") : t("Confirm delete")}
              </button>
            </>
          ) : (
            <button type="button" className="danger-link" onClick={() => setConfirmDelete(true)} disabled={busy !== null}>{t("Delete game")}</button>
          )}
        </footer>
        </aside>
      </div>}
      {editing && <EditGame game={game} onClose={() => setEditing(false)} onSaved={onChanged} />}
    </main>
  );
}
