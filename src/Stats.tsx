import { useI18n } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import { AchievementCard, AchievementProgress, type Achievement } from "./GameAchievements";
import { Artwork } from "./LibraryUi";
import { AdvancedStats } from "./AdvancedStats";
import { errorText, playtime, sessionTime } from "./library";

type DayActivity = { date: string; total_seconds: number };
type TopGame = { id: number; title: string; cover_path: string | null; total_seconds: number };
type LibraryStats = {
  total_seconds: number;
  total_games: number;
  unlocked_achievements: number;
  total_achievements: number;
  global_milestones: Achievement[];
  top_games: TopGame[];
  daily_activity: DayActivity[];
  activity_heatmap: DayActivity[];
  genres: { genre: string; total_seconds: number }[];
  total_sessions: number;
  average_session_seconds: number;
};

const localDate = (date: string) => new Date(`${date}T00:00:00`);

function ActivityChart({ days }: { days: DayActivity[] }) {
  const { t, locale } = useI18n();
  const shortDate = new Intl.DateTimeFormat(locale, { month: "short", day: "numeric" });
  const weekday = new Intl.DateTimeFormat(locale, { weekday: "narrow" });
  const maximum = Math.max(1, ...days.map((day) => day.total_seconds));
  const total = days.reduce((sum, day) => sum + day.total_seconds, 0);
  return (
    <section className="dashboard-panel activity-panel" aria-labelledby="activity-title">
      <div className="dashboard-panel-heading">
        <div><h2 id="activity-title">{t("Playtime Activity")}</h2><p>{t("Last 14 days")}</p></div>
        <strong>{playtime(total)}</strong>
      </div>
      <div className="activity-chart" role="group" aria-label={t("Daily playtime for the last 14 days")}>
        {days.map((day, index) => {
          const date = localDate(day.date);
          const height = day.total_seconds > 0 ? Math.max(4, Math.round(112 * day.total_seconds / maximum)) : 2;
          const label = `${shortDate.format(date)}, ${t("{time} played", { time: sessionTime(day.total_seconds) })}`;
          return (
            <div className="chart-day" key={day.date}>
              <button type="button" className="chart-point"
                aria-label={label} data-recorded={day.total_seconds > 0}>
                <svg viewBox="0 0 24 118" preserveAspectRatio="none" aria-hidden="true">
                  <rect x="2" y={118 - height} width="20" height={height} rx="3" />
                </svg>
                <span className="chart-day-label" aria-hidden="true">{weekday.format(date)}</span>
                <span className="chart-tooltip" data-edge={index < 3 ? "start" : index >= days.length - 3 ? "end" : "middle"}
                  aria-hidden="true"><strong>{shortDate.format(date)}</strong>{sessionTime(day.total_seconds)}</span>
              </button>
            </div>
          );
        })}
      </div>
      <div className="activity-dates" aria-hidden="true">
        {days[0] && <span>{shortDate.format(localDate(days[0].date))}</span>}
        {days.at(-1) && <span>{shortDate.format(localDate(days.at(-1)!.date))}</span>}
      </div>
    </section>
  );
}

function Milestones({ milestones, gameCount, showProgress = false }: {
  milestones: Achievement[]; gameCount: number; showProgress?: boolean;
}) {
  const { t } = useI18n();
  return (
    <>
      {showProgress && <AchievementProgress
        unlocked={milestones.filter((entry) => entry.unlocked).length} total={milestones.length} />}
      {milestones.length === 0 ? (
        <p className="muted">{t("No library milestones are available yet.")}</p>
      ) : (
        <ul className="achievement-list milestone-list">
          {milestones.map((entry) => {
            const progress = entry.api_name === "gamevault:collector"
              ? { value: Math.min(gameCount, 5), target: 5, unit: t("games") }
              : entry.api_name === "gamevault:night-owl"
                ? { value: Number(entry.unlocked), target: 1, unit: t("late-night sessions") }
                : undefined;
            return <AchievementCard key={entry.id} achievement={entry} progress={progress} />;
          })}
        </ul>
      )}
    </>
  );
}

export function Stats({ view, onOpenGame }: { view: "stats" | "global"; onOpenGame: (id: number) => void }) {
  const { t, locale, errorMessage } = useI18n();
  const [data, setData] = useState<LibraryStats | null>(null);
  const [error, setError] = useState("");
  const request = useRef(0);

  useEffect(() => {
    let active = true;
    async function refresh() {
      const current = ++request.current;
      try {
        const stats = await invoke<LibraryStats>("get_library_stats");
        if (active && current === request.current) {
          setData(stats);
          setError("");
        }
      } catch (reason) {
        if (active && current === request.current) setError(errorText(reason));
      }
    }

    const subscriptions = ["library-stats-changed", "achievements-changed", "game-metadata-updated"]
      .map((event) => listen(event, () => { if (active) void refresh(); }));
    void Promise.allSettled(subscriptions).then(() => { if (active) void refresh(); });
    return () => {
      active = false;
      for (const subscription of subscriptions) {
        void subscription.then((unlisten) => unlisten()).catch(() => undefined);
      }
    };
  }, []);

  return (
    <main className="library dashboard view-enter" key={view}>
      <header className="library-heading">
        <h1>{view === "stats" ? t("Stats") : t("Global Achievements")}</h1>
      </header>
      {error && <p className="library-feedback error" role="alert" title={error}>{errorMessage(error)}</p>}
      {!data && !error && <p className="empty" role="status">{t("Loading library statistics…")}</p>}
      {data && (view === "global" ? (
        <section className="dashboard-panel global-dashboard" aria-labelledby="global-heading">
          <div className="dashboard-panel-heading"><h2 id="global-heading">{t("Library Milestones")}</h2></div>
          <Milestones milestones={data.global_milestones} gameCount={data.total_games} showProgress />
        </section>
      ) : (
        <>
          <dl className="kpi-grid">
            <div><dt>{t("Total playtime")}</dt><dd>{playtime(data.total_seconds)}</dd></div>
            <div><dt>{t("Games in library")}</dt><dd>{data.total_games.toLocaleString(locale)}</dd></div>
            <div><dt>{t("Achievements unlocked")}</dt><dd>{data.unlocked_achievements.toLocaleString(locale)} <span>/ {data.total_achievements.toLocaleString(locale)}</span></dd></div>
          </dl>
          <ActivityChart days={data.daily_activity} />
          <AdvancedStats days={data.activity_heatmap} genres={data.genres}
            totalSessions={data.total_sessions} averageSession={data.average_session_seconds} />
          <div className="dashboard-columns">
            <section className="dashboard-panel" aria-labelledby="top-games-title">
              <div className="dashboard-panel-heading"><h2 id="top-games-title">{t("Most Played")}</h2></div>
              {data.top_games.length === 0 ? <p className="muted">{t("Play a game to see it ranked here.")}</p> : (
                <ol className="top-games">
                  {data.top_games.map((game, index) => (
                    <li key={game.id}>
                      <button type="button" onClick={() => onOpenGame(game.id)}>
                        <span className="game-rank">{index + 1}</span>
                        <span className="top-game-cover"><Artwork path={game.cover_path} title={game.title} gameId={game.id} type="poster" /></span>
                        <strong>{game.title}</strong>
                        <span className="top-game-time">{playtime(game.total_seconds)}</span>
                      </button>
                    </li>
                  ))}
                </ol>
              )}
            </section>
            <section className="dashboard-panel" aria-labelledby="stats-milestones-title">
              <div className="dashboard-panel-heading"><h2 id="stats-milestones-title">{t("Library Milestones")}</h2></div>
              <Milestones milestones={data.global_milestones} gameCount={data.total_games} />
            </section>
          </div>
        </>
      ))}
    </main>
  );
}
