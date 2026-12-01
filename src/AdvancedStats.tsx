import { useState } from "react";
import { useI18n } from "./i18n";
import { playtime, sessionTime } from "./library";

type Day = { date: string; total_seconds: number };
type Genre = { genre: string; total_seconds: number };
const keyOffsets: Record<string, number | undefined> = { ArrowLeft: -7, ArrowRight: 7, ArrowUp: -1, ArrowDown: 1 };
const weekdayLabels = [[0, "Mon"], [2, "Wed"], [4, "Fri"]] as const;
const calendarDate = (day: Day) => new Date(`${day.date}T00:00:00Z`);
const shortLabel = (label: string) => label.charAt(0).toUpperCase() + label.slice(1).replace(/\.$/, "");

function intensity(seconds: number) {
  if (seconds === 0) return 0;
  if (seconds < 1800) return 1;
  if (seconds < 3600) return 2;
  if (seconds < 7200) return 3;
  return 4;
}

function ActivityHeatmap({ days }: { days: Day[] }) {
  const { t, locale } = useI18n();
  const [picked, setPicked] = useState<number | null>(null);
  const formatter = new Intl.DateTimeFormat(locale, { dateStyle: "long", timeZone: "UTC" });
  const monthFormat = new Intl.DateTimeFormat(locale, { month: "short", timeZone: "UTC" });
  const date = (day: Day) => formatter.format(calendarDate(day));
  const label = (day: Day) => t("{date}, {time} played", { date: date(day), time: sessionTime(day.total_seconds) });
  const selected = picked ?? days.length - 1;
  const firstDay = days[0];
  const lastDay = days.at(-1);
  const selectedDay = days[selected];
  const leadingDays = firstDay ? (calendarDate(firstDay).getUTCDay() + 6) % 7 : 0;
  const column = (index: number) => 2 + Math.floor((leadingDays + index) / 7);
  const months = days.flatMap((day, index) => {
    if (index > 0 && day.date.slice(0, 7) === days[index - 1]?.date.slice(0, 7)) return [];
    return [{ day, column: column(index) }];
  });
  // Leave room for the first full month label if the date range starts near a month boundary.
  if (months[0] && months[1] && months[1].column - months[0].column < 3) months.shift();
  return (
    <section className="dashboard-panel" aria-labelledby="heatmap-heading">
      <div className="dashboard-panel-heading">
        <div><h2 id="heatmap-heading">{t("Activity Heatmap")}</h2><p>{t("Last 26 weeks")}</p></div>
      </div>
      <div className="heatmap-scroll">
        <div className="heatmap-grid" role="group" aria-labelledby="heatmap-heading" onKeyDown={(event) => {
          const offset = keyOffsets[event.key];
          if (offset === undefined) return;
          event.preventDefault();
          const next = Math.max(0, Math.min(days.length - 1, selected + offset));
          event.currentTarget.querySelector<HTMLButtonElement>(`[data-day="${next}"]`)?.focus();
        }}>
          {months.map(({ day, column: monthColumn }) => (
            <span className="heatmap-month" key={day.date} style={{ gridColumn: monthColumn }} aria-hidden="true">
              {shortLabel(monthFormat.format(calendarDate(day)))}
            </span>
          ))}
          {weekdayLabels.map(([row, weekday]) => (
            <span className="heatmap-weekday" key={row} style={{ gridRow: 2 + row }} aria-hidden="true">
              {t(weekday)}
            </span>
          ))}
          {days.map((day, index) => (
            <button type="button" className="heatmap-cell" data-level={intensity(day.total_seconds)} data-day={index} key={day.date}
              style={{ gridColumn: column(index), gridRow: 2 + (leadingDays + index) % 7 }}
              tabIndex={index === selected ? 0 : -1} aria-label={label(day)} title={label(day)}
              onFocus={() => setPicked(index)} onClick={() => setPicked(index)} />
          ))}
        </div>
      </div>
      <div className="heatmap-footer">
        {firstDay && lastDay && <span>{date(firstDay)} – {date(lastDay)}</span>}
        <div className="heatmap-legend" aria-hidden="true">
          {t("Less")} {[0, 1, 2, 3, 4].map((level) => <i className="heatmap-cell" data-level={level} key={level} />)} {t("More")}
        </div>
      </div>
      {selectedDay && <p className="heatmap-selection" aria-live="polite">{label(selectedDay)}</p>}
    </section>
  );
}

export function AdvancedStats({ days, genres, totalSessions, averageSession }: {
  days: Day[]; genres: Genre[]; totalSessions: number; averageSession: number;
}) {
  const { t, text, locale } = useI18n();
  const maximum = Math.max(1, ...genres.map((genre) => genre.total_seconds));
  return (
    <>
      <ActivityHeatmap days={days} />
      <div className="dashboard-columns advanced-stats">
        <section className="dashboard-panel" aria-labelledby="genres-heading">
          <div className="dashboard-panel-heading"><h2 id="genres-heading">{t("Playtime by Genre")}</h2></div>
          {genres.length === 0 ? <p className="muted">{t("No playtime with genre metadata yet.")}</p> : (
            <>
              <p className="settings-note">{t("Games with several genres contribute playtime to each genre.")}</p>
              <ul className="genre-totals">
                {genres.map(({ genre, total_seconds }) => (
                  <li key={genre}>
                    <span>{text(genre)}</span><strong>{playtime(total_seconds)}</strong>
                    <progress value={total_seconds} max={maximum} aria-label={text(genre)} />
                  </li>
                ))}
              </ul>
            </>
          )}
        </section>
        <section className="dashboard-panel" aria-labelledby="session-summary-heading">
          <div className="dashboard-panel-heading"><h2 id="session-summary-heading">{t("Session Averages")}</h2></div>
          <dl className="session-summary advanced-session-summary">
            <div><dt>{t("Average Session Length")}</dt><dd>{sessionTime(averageSession)}</dd></div>
            <div><dt>{t("Total Sessions")}</dt><dd>{totalSessions.toLocaleString(locale)}</dd></div>
          </dl>
        </section>
      </div>
    </>
  );
}
