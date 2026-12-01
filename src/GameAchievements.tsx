import { useI18n } from "./i18n";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { errorText } from "./library";

export type Achievement = {
  id: number;
  api_name: string | null;
  game_id: number | null;
  title: string;
  description: string | null;
  icon_path: string | null;
  icon_gray_path: string | null;
  source: string;
  unlocked: boolean;
  unlocked_at: string | null;
};

const filters = ["All", "Unlocked", "Locked"] as const;
const sourceNames: Record<string, string> = {
  steam: "Steam", local_emu: "Local emulator", milestone: "GameVault", custom: "Custom",
};

export function AchievementIcon({ path, locked = false }: { path?: string | null; locked?: boolean }) {
  const [failedPath, setFailedPath] = useState<string | null>(null);
  return (
    <span className="achievement-icon" data-locked={locked} aria-hidden="true">
      {path && path !== failedPath
        ? <img src={convertFileSrc(path)} alt="" decoding="async" onError={() => setFailedPath(path)} />
        : <span className="achievement-glyph">◇</span>}
    </span>
  );
}

export function AchievementCard({
  achievement, progress,
}: {
  achievement: Achievement;
  progress?: { value: number; target: number; unit: string };
}) {
  const { t, text, locale } = useI18n();
  const isMilestone = achievement.source === "milestone";
  const title = isMilestone ? text(achievement.title) : achievement.title;
  const rawDate = achievement.unlocked_at;
  const date = rawDate ? new Date(rawDate) : null;
  const icon = achievement.unlocked
    ? achievement.icon_path
    : achievement.icon_gray_path ?? achievement.icon_path;
  return (
    <li className="achievement-card">
      <AchievementIcon path={icon} locked={!achievement.unlocked} />
      <div className="achievement-copy">
        <div className="achievement-heading">
          <strong>{title}</strong>
          <span className="achievement-source">{text(sourceNames[achievement.source] ?? achievement.source)}</span>
        </div>
        {achievement.description && <p>{isMilestone ? text(achievement.description) : achievement.description}</p>}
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
  gameId, collection,
}: {
  gameId: number;
  collection: ReturnType<typeof useGameAchievements>;
}) {
  const { t, errorMessage, text } = useI18n();
  const { achievements, loadError, refresh } = collection;
  const [filter, setFilter] = useState<(typeof filters)[number]>("All");
  const [syncing, setSyncing] = useState(false);
  const [syncError, setSyncError] = useState("");
  const [notice, setNotice] = useState("");

  async function sync() {
    setSyncing(true);
    setSyncError("");
    setNotice("");
    try {
      const count = await invoke<number>("sync_game_achievements", { gameId });
      setNotice(count > 0 ? "Steam achievements synced." : "Steam returned no achievements for this game.");
    } catch (reason) {
      setSyncError(errorText(reason));
    } finally {
      await refresh();
      setSyncing(false);
    }
  }

  const gameEntries = achievements?.filter((item) => item.game_id === gameId) ?? [];
  const unlocked = gameEntries.filter((item) => item.unlocked).length;
  const visible = achievements?.filter((item) =>
    filter === "All" || (filter === "Unlocked" ? item.unlocked : !item.unlocked)) ?? [];
  const gameVisible = visible.filter((item) => item.game_id === gameId);
  const globalVisible = visible.filter((item) => item.game_id === null);

  return (
    <section className="achievements-panel" aria-label={t("Achievements")}>
      <AchievementProgress unlocked={unlocked} total={gameEntries.length} />
      <div className="achievement-controls">
        <div className="filters" role="group" aria-label={t("Filter achievements")}>
          {filters.map((name) => (
            <button type="button" key={name} aria-pressed={name === filter} onClick={() => setFilter(name)}>
              {t(name === "All" ? "All" : name === "Unlocked" ? "unlockedFilter" : "lockedFilter")}
            </button>
          ))}
        </div>
        <button type="button" onClick={() => void sync()} disabled={syncing}>{syncing ? t("Syncing…") : t("Sync Achievements")}</button>
      </div>
      {(loadError || syncError) && <p className="error" role="alert" title={loadError || syncError}>{errorMessage(loadError || syncError)}</p>}
      {notice && <p className="muted" role="status">{text(notice)}</p>}
      {!achievements && !loadError && <p className="muted" role="status">{t("Loading achievements…")}</p>}
      {achievements && visible.length === 0 && <p className="muted">{t("No achievements match this filter.")}</p>}
      {gameVisible.length > 0 && <ul className="achievement-list">
        {gameVisible.map((item) => <AchievementCard key={item.id} achievement={item} />)}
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
