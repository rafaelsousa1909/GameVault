import { useI18n, type TranslationKey } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { LibraryList, UpNext, ReleaseNotes } from "./CollectionUi";
import { AddGame } from "./AddGame";
import { BrandIcon } from "./BrandIcon";
import { WindowControls } from "./WindowControls";
import { GameDetails } from "./GameDetails";
import { Artwork, TrackingBar } from "./LibraryUi";
import { SteamImport } from "./SteamImport";
import { XboxImport } from "./XboxImport";
import { Settings } from "./Settings";
import { UpdateBanner, useUpdates } from "./Updates";
import { Onboarding } from "./Onboarding";
import { LaunchButton } from "./LaunchButton";
import { Stats } from "./Stats";
import { applyTheme, type ThemeSettings } from "./theme";
import { errorText, gameStatuses, playtime, type Game, type GameStatus, type TrackingStatus } from "./library";

type Filter = "All" | GameStatus;
type Panel = { kind: "add" | "steam" | "settings" | "xbox" };
const views = [["library", "Library"], ["stats", "Stats"], ["global", "Global Achievements"]] as const;
type View = (typeof views)[number][0];
const filters: Filter[] = ["All", ...gameStatuses];
const tickInterval = 3_000;
const libraryRefreshInterval = 15_000;
const sortOptions = ["Last Played", "Most Playtime", "Title A–Z", "Achievements %"] as const;
type Sort = (typeof sortOptions)[number];

function achievementRate(game: Game) {
  return game.total_achievements > 0 ? game.unlocked_achievements / game.total_achievements : 0;
}

export function App({ initialTheme, firstRun }: { initialTheme: ThemeSettings; firstRun: boolean }) {
  const { t, text, locale, errorMessage } = useI18n();
  const updates = useUpdates();
  const [games, setGames] = useState<Game[] | null>(null);
  const [tracking, setTracking] = useState<TrackingStatus | null>(null);
  const [trackingReady, setTrackingReady] = useState(false);
  const [trackingError, setTrackingError] = useState("");
  const [libraryError, setLibraryError] = useState("");
  const [notice, setNotice] = useState<{ key: TranslationKey; count?: number } | null>(null);
  const [filter, setFilter] = useState<Filter>("All");
  const [search, setSearch] = useState("");
  const [installed,setInstalled]=useState(false);
  const [list,setList]=useState(()=>localStorage.getItem("library-view")==="list");
  const origin=useRef<{scroll:number; button:HTMLElement|null}|null>(null);
  const [sort, setSort] = useState<Sort>("Last Played");
  const [launchError, setLaunchError] = useState("");
  const [panel, setPanel] = useState<Panel | null>(null);
  const [detailId, setDetailId] = useState<number | null>(null);
  const [view, setView] = useState<View>("library");
  const [theme, setTheme] = useState(initialTheme);
  const [themePreview, setThemePreview] = useState<ThemeSettings | null>(null);
  const [onboarding, setOnboarding] = useState<"first-run" | "manual" | null>(firstRun ? "first-run" : null);
  const libraryRequest = useRef(0);
  const content = useRef<HTMLDivElement>(null);
  const activeTheme = themePreview ?? theme;

  useLayoutEffect(() => { applyTheme(activeTheme); }, [activeTheme]);
  useLayoutEffect(() => {
    if (!detailId && origin.current) {
      content.current?.scrollTo(0,origin.current.scroll);
      origin.current.button?.focus({preventScroll:true});
      origin.current=null;
    } else content.current?.scrollTo(0,0);
  },[detailId,view]);

  function openGame(id:number){
    origin.current={scroll:content.current?.scrollTop ?? 0, button:document.activeElement instanceof HTMLElement ? document.activeElement:null};
    setDetailId(id);
  }

  const refreshLibrary = useCallback(async () => {
    const request = ++libraryRequest.current;
    try {
      const result = await invoke<Game[]>("get_games");
      if (request === libraryRequest.current) {
        setGames(result);
        setLibraryError("");
      }
    } catch (reason) {
      if (request === libraryRequest.current) setLibraryError(errorText(reason));
    }
  }, []);

  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    let previousGameId: number | null | undefined;
    let lastRefresh = performance.now();
    const subscriptions = ["game-metadata-updated", "achievements-changed"].map((event) => listen(event, () => {
      if (active) void refreshLibrary();
    }));
    void Promise.allSettled(subscriptions).then(() => { if (active) void refreshLibrary(); });

    async function poll() {
      try {
        const status = await invoke<TrackingStatus | null>("get_tracking_status");
        if (!active) return;
        setTracking(status);
        setTrackingReady(true);
        setTrackingError("");
        const gameId = status?.game_id ?? null;
        const now = performance.now();
        if (
          (previousGameId !== undefined && gameId !== previousGameId) ||
          (status && now - lastRefresh >= libraryRefreshInterval)
        ) {
          lastRefresh = now;
          void refreshLibrary();
        }
        previousGameId = gameId;
      } catch (reason) {
        if (active) setTrackingError(errorText(reason));
      } finally {
        if (active) timer = setTimeout(poll, tickInterval);
      }
    }

    void poll();
    return () => {
      active = false;
      clearTimeout(timer);
      for (const subscription of subscriptions) {
        void subscription.then((unlisten) => unlisten()).catch(() => undefined);
      }
    };
  }, [refreshLibrary]);

  const query = search.trim().toLowerCase();
  const visibleGames = games?.filter((game) =>
    (!installed || Boolean(game.exe_path)) && (filter === "All" || game.status === filter) &&
    (!query || game.title.toLowerCase().includes(query)),
  );
  // The backend already returns Last Played order. Stable sorts preserve that order for ties.
  if (sort === "Most Playtime") visibleGames?.sort((a, b) => b.total_seconds - a.total_seconds);
  if (sort === "Title A–Z") {
    const titleOrder = new Intl.Collator(locale, { sensitivity: "base", numeric: true });
    visibleGames?.sort((a, b) => titleOrder.compare(a.title, b.title));
  }
  if (sort === "Achievements %") visibleGames?.sort((a, b) => achievementRate(b) - achievementRate(a));
  const game = games?.find((item) => item.id === detailId);

  function navigate(next: View) {
    origin.current=null;
    setDetailId(null);
    setView(next);
  }

  function closePanel() {
    setPanel(null);
    setThemePreview(null);
  }

  function showAdded(key: TranslationKey, count?: number) {
    setFilter("All");
    setSearch("");
    setNotice({ key, count });
    void refreshLibrary();
  }

  return (
    <div className="shell" data-onboarding={Boolean(onboarding)}>
      <header className="topbar" data-tauri-drag-region>
        <div className="brand" data-tauri-drag-region>
          <BrandIcon />
          <span data-tauri-drag-region>GameVault</span>
        </div>
        {!onboarding && <nav className="view-nav" aria-label={t("Main views")}>
          {views.map(([id, label]) => (
            <button type="button" key={id} aria-current={!game && view === id ? "page" : undefined}
              onClick={() => navigate(id)}>{t(label)}</button>
          ))}
        </nav>}
        <div className="top-controls">
          {!onboarding && <>
          <TrackingBar tracking={tracking} ready={trackingReady} error={trackingError} />
          <button type="button" className="settings-button" aria-label={t("Settings")} title={t("Settings")}
            onClick={() => setPanel({ kind: "settings" })}><span aria-hidden="true">⚙</span></button>
          </>}
          <WindowControls />
        </div>
      </header>

      <div className={onboarding ? "shell-content setup-stage" : "shell-content"} ref={content}>
      {!onboarding && <UpdateBanner state={updates} />}
      {!onboarding && <ReleaseNotes firstRun={firstRun} />}
      {onboarding ? <Onboarding initialTheme={theme} onPreview={setThemePreview}
        onCancel={onboarding === "manual" ? () => { setOnboarding(null); setThemePreview(null); } : undefined}
        onFinish={(saved) => {
          setTheme(saved);
          setThemePreview(null);
          setOnboarding(null);
          navigate("library");
        }} /> : <>{game && <GameDetails
        key={game.id}
        game={game} games={games ?? []} backLabel={view === 'stats' ? 'Stats' : view === 'global' ? 'Global Achievements' : 'Library'}
        tracking={tracking}
        onClose={() => setDetailId(null)}
        onChanged={refreshLibrary}
        onXboxImport={() => setPanel({kind:"xbox"})}
        onDeleted={() => { navigate("library"); setNotice({ key: "Game deleted." }); void refreshLibrary(); }}
      />}<div hidden={!!game}>{view === "library" ? <main className="library view-enter">
        <div className="library-heading">
          <h1>{t("Library")}</h1>
          <div className="library-actions">
            <button type="button" onClick={()=>setPanel({kind:"xbox"})}>{t("Import from Xbox")}</button>
            <button type="button" onClick={() => { setNotice(null); setPanel({ kind: "steam" }); }}>{t("Scan Steam")}</button>
            <button className="primary" type="button" onClick={() => { setNotice(null); setPanel({ kind: "add" }); }}>
              <span aria-hidden="true" className="button-plus">+</span> {t("Add Game")}
            </button>
          </div>
        </div>

        <UpNext games={games ?? []} onOpen={openGame} refresh={refreshLibrary}/>
        <div className="library-controls">
          <div className="filters" aria-label={t("Filter by status")} role="group">
            {filters.map((name) => (
              <button key={name} type="button" aria-pressed={filter === name} onClick={() => setFilter(name)}>
                {t(name)}
              </button>
            ))}
          </div>
          <div className="library-query">
          <label className="installed-toggle" data-checked={installed}>
            <input type="checkbox" checked={installed} onChange={e=>setInstalled(e.target.checked)}/>
            <span>{t("Installed only")}</span>
          </label>
          <button type="button" className="view-toggle" aria-pressed={list} onClick={()=>{setList(!list);localStorage.setItem("library-view",list?"grid":"list");}}>{t("List view")}</button>
          <label className="library-search">
            <span className="search-icon" aria-hidden="true" />
            <input type="search" aria-label={t("Search library")} placeholder={t("Search library")} value={search} onChange={(event) => setSearch(event.target.value)} />
          </label>
          <select className="library-sort" aria-label={t("Sort library")} value={sort}
            onChange={(event) => setSort(event.target.value as Sort)}>
            {sortOptions.map((option) => <option key={option} value={option}>{t(option)}</option>)}
          </select>
          </div>
        </div>

        {notice && <p className="library-feedback" role="status">{t(notice.key, { count: notice.count ?? 0 })}</p>}
        {libraryError && <p className="library-feedback error" role="alert" title={libraryError}>{errorMessage(libraryError)} <button onClick={() => void refreshLibrary()}>{t("Try again")}</button></p>}
        {launchError && <p className="library-feedback error" role="alert" title={launchError}>{errorMessage(launchError)}</p>}
        {trackingError && <p className="library-feedback error" role="alert" title={trackingError}>{errorMessage(trackingError)}</p>}

        {visibleGames === undefined ? (
          !libraryError && <p className="empty" role="status">{t("Loading your library…")}</p>
        ) : visibleGames.length === 0 ? (
          <section className="empty">
            <div className="empty-library-icon" aria-hidden="true"><i /><i /><i /></div>
            <h2>{games?.length === 0 ? t("Your library is empty") : t("No matching games")}</h2>
            <p>{games?.length === 0 ? t("Scan Steam or add a Windows executable to get started.") : t("Try another search or status filter.")}</p>
          </section>
        ) : list ? <LibraryList games={visibleGames} onOpen={openGame} refresh={refreshLibrary}/> : (
          <ul className="poster-grid" aria-label={t("Games")}>
            {visibleGames.map((item) => (
              <li key={item.id}>
                <button className="game-card" type="button" onClick={() => openGame(item.id)}>
                  <div className="poster-frame">
                    <Artwork path={item.cover_path} title={item.title} gameId={item.id} type="poster" />
                    <span className="status-pill" data-status={item.status}>{text(item.status)}</span>
                  </div>
                  <span className="poster-title" title={item.title}>{item.title}</span>
                  <span className="card-summary">
                    {item.total_achievements > 0 && (
                      <span className="card-achievements" aria-label={t("{count} of {total} achievements unlocked", { count: item.unlocked_achievements, total: item.total_achievements })}>
                        {item.unlocked_achievements}/{item.total_achievements}
                      </span>
                    )}
                    {item.exe_path || item.total_seconds > 0
                      ? <span className="playtime-badge" aria-label={t("Playtime {time}", { time: playtime(item.total_seconds) })}>{playtime(item.total_seconds)}</span>
                      : <span className="playtime-badge">{t("Not installed")}</span>}
                  </span>
                </button>
                {item.exe_path && <LaunchButton game={item} compact onChanged={refreshLibrary} onError={setLaunchError} />}
              </li>
            ))}
          </ul>
        )}
      </main> : <Stats view={view} onOpenGame={openGame} />}</div></>}
      </div>

      {panel?.kind === "add" && <AddGame onClose={closePanel} onAdded={(backlog) => {
        closePanel();
        showAdded(backlog ? "Game added to Backlog." : "Game added.");
      }} onRomsImported={(count) => {
        closePanel();
        showAdded(count === 1 ? "{count} ROM imported." : "{count} ROMs imported.", count);
      }} />}
      {panel?.kind === "settings" && <Settings
        onClose={closePanel} theme={theme} onPreviewTheme={setThemePreview}
        onThemeSaved={(saved) => { setTheme(saved); setThemePreview(null); }}
        updates={updates}
        onRunSetup={() => { closePanel(); setOnboarding("manual"); }}
      />}
      {panel?.kind === "steam" && (
        <SteamImport onClose={closePanel} onImported={(count) => showAdded(count === 1 ? "{count} game imported." : "{count} games imported.", count)} />
      )}
      {panel?.kind === "xbox" && <XboxImport onClose={closePanel} onChanged={refreshLibrary}/>}
    </div>
  );
}
