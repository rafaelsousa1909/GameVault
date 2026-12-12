import { useI18n } from "./i18n";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { errorText, type Game } from "./library";

export type Achievement = {
  id: number;
  api_name: string | null;
  game_id: number | null;
  title: string;
  description: string | null;
  icon_path: string | null;
  icon_gray_path: string | null;
  source: string;
  grade?: string | null;
  rarity?: string | null;
  unlocked: boolean;
  unlocked_at: string | null;
};

const filters = ["All", "Unlocked", "Locked"] as const;
const sourceNames: Record<string, string> = {
  steam: "Steam",
  xbox: "Xbox",
  psn: "PSN",
  community: "Community",
  local_emu: "Local emulator",
  milestone: "GameVault",
  custom: "Custom",
};

function resolveIconSrc(path: string) {
  return path.startsWith("https://") ? path : convertFileSrc(path);
}

export function AchievementIcon({ path, locked = false }: { path?: string | null; locked?: boolean }) {
  const [failedPath, setFailedPath] = useState<string | null>(null);
  return (
    <span className="achievement-icon" data-locked={locked} aria-hidden="true">
      {path && path !== failedPath
        ? <img src={resolveIconSrc(path)} alt="" decoding="async" referrerPolicy="no-referrer" onError={() => setFailedPath(path)} />
        : <span className="achievement-glyph">◇</span>}
    </span>
  );
}

export function AchievementCard({
  achievement, progress, busy = false, onToggleUnlocked,
}: {
  achievement: Achievement;
  progress?: { value: number; target: number; unit: string };
  busy?: boolean;
  onToggleUnlocked?: (achievement: Achievement) => void;
}) {
  const { t, text, locale } = useI18n();
  const isMilestone = achievement.source === "milestone";
  const canToggle = Boolean(
    onToggleUnlocked &&
    achievement.game_id !== null &&
    achievement.source !== "steam" &&
    achievement.source !== "xbox" &&
    achievement.source !== "milestone",
  );
  const title = isMilestone ? text(achievement.title) : achievement.title;
  const rawDate = achievement.unlocked_at;
  const date = rawDate ? new Date(rawDate) : null;
  const icon = achievement.unlocked
    ? achievement.icon_path
    : achievement.icon_gray_path ?? achievement.icon_path;

  return (
    <li className="achievement-card" data-unlocked={achievement.unlocked}>
      <AchievementIcon path={icon} locked={!achievement.unlocked} />
      <div className="achievement-copy">
        <div className="achievement-heading">
          <strong>{title}</strong>
          <span className="achievement-source">{text(sourceNames[achievement.source] ?? achievement.source)}</span>
          {achievement.grade && (
            <span className="trophy-grade" data-grade={achievement.grade}>{text(achievement.grade)}</span>
          )}
          {achievement.rarity && <span className="trophy-rarity">{achievement.rarity}</span>}
        </div>
        {achievement.description && <p>{isMilestone ? text(achievement.description) : achievement.description}</p>}
        <div className="achievement-footer">
          {achievement.unlocked
            ? rawDate && date && !Number.isNaN(date.valueOf())
              ? <time dateTime={rawDate}>{new Intl.DateTimeFormat(locale, { dateStyle: "medium" }).format(date)}</time>
              : <span className="achievement-date">{t("Unlocked")}</span>
            : progress ? (
              <div className="milestone-progress">
                <span>{progress.value} / {progress.target} {text(progress.unit)}</span>
                <progress value={progress.value} max={progress.target} aria-label={t("{title} progress", { title })} />
              </div>
            ) : <span className="achievement-date">{t("Locked")}</span>}
          {canToggle && (
            <button
              type="button"
              className={achievement.unlocked ? "achievement-toggle unlocked" : "achievement-toggle"}
              disabled={busy}
              onClick={() => onToggleUnlocked?.(achievement)}
            >
              {achievement.unlocked ? t("Lock again") : t("Mark as unlocked")}
            </button>
          )}
        </div>
      </div>
    </li>
  );
}

export function useGameAchievements(gameId: number) {
  const [achievements, setAchievements] = useState<Achievement[] | null>(null);
  const [loadError, setLoadError] = useState("");
  const requestId = useRef(0);

  const refresh = useCallback(async () => {
    const request = ++requestId.current;
    try {
      const entries = await invoke<Achievement[]>("get_achievements", { gameId });
      if (request === requestId.current) {
        setAchievements(entries);
        setLoadError("");
      }
    } catch (reason) {
      if (request === requestId.current) setLoadError(errorText(reason));
    }
  }, [gameId]);

  useEffect(() => {
    let active = true;
    const subscription = listen<number | null>("achievements-changed", ({ payload }) => {
      if (active && (payload === null || payload === gameId)) void refresh();
    });
    void subscription.finally(() => { if (active) void refresh(); }).catch(() => undefined);
    return () => {
      active = false;
      requestId.current++;
      void subscription.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, [gameId, refresh]);
  return { achievements, loadError, refresh };
}

export function AchievementProgress({ unlocked, total }: { unlocked: number; total: number }) {
  const { t } = useI18n();
  const percentage = total > 0 ? Math.round(unlocked * 100 / total) : 0;
  return (
    <div className="achievements-progress">
      <div>
        <strong>{t("unlockedCount", { count: `${unlocked} / ${total}` })}</strong>
        <span>{percentage}%</span>
      </div>
      <progress value={unlocked} max={Math.max(total, 1)} aria-label={t("Achievement progress")} />
    </div>
  );
}

export function GameAchievements({
  gameId, game, collection, onXboxImport,
}: {
  gameId: number;
  game?: Game;
  onXboxImport?: () => void;
  collection: ReturnType<typeof useGameAchievements>;
}) {
  const { t, errorMessage, text,locale } = useI18n();
  const { achievements, loadError, refresh } = collection;
  const [filter, setFilter] = useState<(typeof filters)[number]>("All");
  const [search, setSearch] = useState("");
  const [syncing, setSyncing] = useState(false);
  const [togglingId, setTogglingId] = useState<number | null>(null);
  const [syncError, setSyncError] = useState("");
  const [notice, setNotice] = useState("");
  const autoCheckedRef = useRef<number | null>(null);
  const isSteam = Boolean(game && game.steam_app_id !== null);

  const gameEntries = achievements?.filter((item) => item.game_id === gameId) ?? [];
  const hasExternalEntries = gameEntries.some((item) => item.source !== "milestone");

  useEffect(() => {
    setSearch("");
  }, [gameId]);

  useEffect(() => {
    if (!game || game.xbox_linked || game.steam_app_id !== null || game.achievements_checked || !achievements || hasExternalEntries) {
      return;
    }
    if (autoCheckedRef.current === gameId) return;
    autoCheckedRef.current = gameId;
    setSyncing(true);
    void invoke<number>("sync_game_achievements", { gameId })
      .catch(reason=>setSyncError(errorText(reason)))
      .finally(() => {void refresh();setSyncing(false);});
  }, [achievements, game, gameId, hasExternalEntries, refresh]);

  async function sync() {
    setSyncing(true);
    setSyncError("");
    setNotice("");
    try {
      const count = await invoke<number>("sync_game_achievements", { gameId });
      if (isSteam) {
        setNotice(count > 0 ? "Steam achievements synced." : "Steam returned no achievements for this game.");
      } else {
        setNotice(count > 0 ? "Achievements synced." : "No official achievements found for this game.");
      }
    } catch (reason) {
      setSyncError(errorText(reason));
    } finally {
      await refresh();
      setSyncing(false);
    }
  }

  async function toggleUnlocked(item: Achievement) {
    if (togglingId !== null) return;
    setTogglingId(item.id);
    setSyncError("");
    setNotice("");
    try {
      await invoke("set_achievement_unlocked", {
        achievementId: item.id,
        unlocked: !item.unlocked,
      });
      await refresh();
    } catch (reason) {
      setSyncError(errorText(reason));
    } finally {
      setTogglingId(null);
    }
  }

  const unlocked = gameEntries.filter((item) => item.unlocked).length;
  const normalizedQuery = search
    .trim()
    .normalize("NFD")
    .replace(/\p{Diacritic}/gu, "")
    .toLowerCase();
  const visible = achievements?.filter((item) => {
    const matchesStatus =
      filter === "All" || (filter === "Unlocked" ? item.unlocked : !item.unlocked);
    if (!matchesStatus) return false;
    if (!normalizedQuery) return true;
    const isMilestone = item.source === "milestone";
    const haystack = [
      isMilestone ? text(item.title) : item.title,
      item.description ? (isMilestone ? text(item.description) : item.description) : "",
    ]
      .join(" ")
      .normalize("NFD")
      .replace(/\p{Diacritic}/gu, "")
      .toLowerCase();
    return haystack.includes(normalizedQuery);
  }) ?? [];
  const gameVisible = visible.filter((item) => item.game_id === gameId);
  const globalVisible = visible.filter((item) => item.game_id === null);
  const showUnavailableBanner = Boolean(
    achievements &&
    !syncing &&
    game &&
    game.steam_app_id === null &&
    game.sync_at && !game.sync_issue &&
    !hasExternalEntries,
  );

  return (
    <section className="achievements-panel" aria-label={t("Achievements")}>
      <p className="muted">{isSteam?"Steam":Array.from(new Set(gameEntries.filter(a=>a.source!=="milestone").map(a=>text(sourceNames[a.source]??a.source)))).join(" · ") || t("External achievements")} · {game?.sync_at ? t("Last successful sync")+" "+new Date(game.sync_at).toLocaleString(locale) : t("No successful sync yet")}</p>
      {game?.sync_issue && !syncError && <p className="error" role="status">{errorMessage(game.sync_issue)}</p>}
      {isSteam && game?.sync_at && !game.sync_issue && !hasExternalEntries && <p>{t("Steam returned no achievements for this game.")}</p>}
      <AchievementProgress unlocked={unlocked} total={gameEntries.length} />
      <div className="achievement-controls">
        <div className="filters" role="group" aria-label={t("Filter achievements")}>
          {filters.map((name) => (
            <button type="button" key={name} aria-pressed={name === filter} onClick={() => setFilter(name)}>
              {t(name === "All" ? "All" : name === "Unlocked" ? "unlockedFilter" : "lockedFilter")}
            </button>
          ))}
        </div>
        <label className="library-search achievement-search">
          <span className="search-icon" aria-hidden="true" />
          <input
            type="search"
            value={search}
            placeholder={t("Search achievements…")}
            aria-label={t("Search achievements…")}
            onChange={(event) => setSearch(event.target.value)}
          />
        </label>
        <div className="achievement-actions">
          {game?.xbox_linked && <button type="button" onClick={onXboxImport}>{t("Import from Xbox")}</button>}
          {(!game?.xbox_linked || isSteam) && <button type="button" onClick={() => void sync()} disabled={syncing}>{syncing ? t("Syncing…") : t("Sync Achievements")}</button>}
        </div>
      </div>
      {showUnavailableBanner && (
        <div className="achievement-info-banner" role="status">
          <strong>{t("Official achievements are not yet available for this title")}</strong>
          <span>{t("GameVault's built-in playtime milestones remain active below.")}</span>
        </div>
      )}
      {(loadError || syncError) && <p className="error" role="alert" title={loadError || syncError}>{errorMessage(loadError || syncError)}</p>}
      {notice && <p className="muted" role="status">{text(notice)}</p>}
      {!achievements && !loadError && <p className="muted" role="status">{t("Loading achievements…")}</p>}
      {achievements && visible.length === 0 && <p className="muted">{t("No achievements match this filter.")}</p>}
      {gameVisible.length > 0 && <ul className="achievement-list">
        {gameVisible.map((item) => (
          <AchievementCard
            key={item.id}
            achievement={item}
            busy={syncing || togglingId === item.id}
            onToggleUnlocked={(target) => void toggleUnlocked(target)}
          />
        ))}
      </ul>}
      {globalVisible.length > 0 && (
        <section className="global-achievements" aria-labelledby="global-achievements-title">
          <h3 id="global-achievements-title">{t("Library milestones")}</h3>
          <ul className="achievement-list">
            {globalVisible.map((item) => <AchievementCard key={item.id} achievement={item} />)}
          </ul>
        </section>
      )}
    </section>
  );
}
