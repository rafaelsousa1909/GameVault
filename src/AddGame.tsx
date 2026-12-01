import { useI18n } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState, type FormEvent } from "react";
import { CloseButton, Modal, StatusOptions } from "./LibraryUi";
import { RomImport } from "./RomImport";
import { chooseExecutable, errorText, type SteamMatch } from "./library";

export function AddGame({ onClose, onAdded, onRomsImported }: {
  onClose: () => void;
  onAdded: (backlog: boolean) => void;
  onRomsImported: (count: number) => void;
}) {
  const { t, errorMessage } = useI18n();
  const [mode, setMode] = useState<"installed" | "backlog" | "roms">("installed");
  const [search, setSearch] = useState("");
  const [results, setResults] = useState<SteamMatch[] | null>(null);
  const [searchError, setSearchError] = useState("");
  const [title, setTitle] = useState("");
  const [exePath, setExePath] = useState("");
  const [status, setStatus] = useState("Playing");
  const [picking, setPicking] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const locked = picking || saving;
  const term = search.trim();

  useEffect(() => {
    if (mode !== "backlog" || term.length < 2) return;
    let active = true;
    const timer = setTimeout(() => {
      void invoke<SteamMatch[]>("search_metadata", { query: term }).then(
        async (matches) => {
          if (!active) return;
          const top = matches.slice(0, 6);
          setResults(top);
          if (top.length === 0) return;
          const years = await invoke<Record<number, number>>("get_backlog_release_years", {
            appIds: top.map((match) => match.steam_app_id),
          }).catch(() => ({} as Record<number, number>));
          if (active) setResults(top.map((match) => ({ ...match, release_year: years[match.steam_app_id] })));
        },
        (reason: unknown) => { if (active) setSearchError(errorText(reason)); },
      );
    }, 450);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [mode, term]);

  function switchMode(next: typeof mode) {
    if (next === mode) return;
    setError("");
    setResults(null);
    setSearchError("");
    setMode(next);
  }

  async function addBacklog(match: SteamMatch) {
    if (locked) return;
    setSaving(true);
    setError("");
    try {
      await invoke<number>("add_backlog_game", { title: match.title, steamAppId: match.steam_app_id });
      onAdded(true);
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setSaving(false);
    }
  }

  async function pick() {
    setPicking(true);
    setError("");
    try {
      const path = await chooseExecutable();
      if (path === null) return;
      setExePath(path);
      setTitle((current) => current || path.split(/[\\/]/).at(-1)?.replace(/\.exe$/i, "") || "");
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setPicking(false);
    }
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (locked || !title.trim() || !exePath) return;
    setSaving(true);
    setError("");
    try {
      await invoke<number>("add_game", { title, exePath, status });
      onAdded(false);
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Modal titleId="add-title" onClose={() => { if (!locked) onClose(); }}>
      <header className="dialog-heading">
        <h2 id="add-title">{t("Add game")}</h2>
        <CloseButton onClose={onClose} disabled={locked} />
      </header>
      <div className="add-game-modes filters" role="group" aria-label={t("Add game mode")}>
        <button type="button" aria-pressed={mode === "installed"} disabled={locked} onClick={() => switchMode("installed")}>{t("Installed Game (.exe)")}</button>
        <button type="button" aria-pressed={mode === "backlog"} disabled={locked} onClick={() => switchMode("backlog")}>{t("Add to Backlog (No EXE)")}</button>
        <button type="button" aria-pressed={mode === "roms"} disabled={locked} onClick={() => switchMode("roms")}>{t("Import ROMs")}</button>
      </div>
      {mode === "installed" ? <form className="dialog-form" onSubmit={(event) => void submit(event)}>
        <div className="field">
          <label htmlFor="executable-path">{t("Game executable")}</label>
          <div className="file-control">
            <input id="executable-path" readOnly value={exePath} placeholder={t("No file selected")} title={exePath} />
            <button type="button" onClick={() => void pick()} disabled={locked}>{t("Browse")}</button>
          </div>
        </div>
        <label className="field">
          <span>{t("Title")}</span>
          <input required value={title} onChange={(event) => setTitle(event.target.value)} disabled={saving} />
        </label>
        <label className="field">
          <span>{t("Status")}</span>
          <select value={status} onChange={(event) => setStatus(event.target.value)} disabled={saving}>
            <StatusOptions />
          </select>
        </label>
        {error && <p className="error" role="alert" title={error}>{errorMessage(error)}</p>}
        <footer className="dialog-actions">
          <button type="button" onClick={onClose} disabled={locked}>{t("Cancel")}</button>
          <button className="primary" disabled={locked || !exePath || !title.trim()}>{saving ? t("Saving…") : t("Save game")}</button>
        </footer>
      </form> : mode === "backlog" ? <section className="dialog-form" aria-label={t("Steam Store search")}>
        <label className="field">
          <span>{t("Search Steam Store")}</span>
          <input type="search" value={search} disabled={saving} placeholder={t("Enter a game title")}
            onChange={(event) => {
              const next = event.target.value;
              if (next.trim() !== term) {
                setResults(null);
                setSearchError("");
              }
              setError("");
              setSearch(next);
            }} />
        </label>
        {searchError ? <p className="error" role="alert" title={searchError}>{errorMessage(searchError)}</p> : term.length >= 2 && (
          results === null ? <p role="status" className="muted">{t("Searching Steam…")}</p> :
            results.length === 0 ? <p role="status" className="muted">{t("No games found.")}</p> :
              <ul className="match-list backlog-results">
                {results.map((match) => (
                  <li key={match.steam_app_id}>
                    <button className="match-result" type="button" disabled={saving} onClick={() => void addBacklog(match)}>
                      <span className="match-thumbnail backlog-thumbnail" aria-hidden="true">
                        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor">
                          <rect x="4" y="6" width="16" height="12" rx="3" /><path d="M7 12h6m-3-3v6m6-4h1m1 3h1" />
                        </svg>
                        {match.tiny_image && <img src={match.tiny_image} alt="" referrerPolicy="no-referrer"
                          onError={(event) => { event.currentTarget.hidden = true; }} />}
                      </span>
                      <span>{match.title}<small>{match.release_year ?? t("Year unavailable")} · {t("App ID")} {match.steam_app_id}</small></span>
                    </button>
                  </li>
                ))}
              </ul>
        )}
        {saving && <p role="status" className="muted">{t("Adding game…")}</p>}
        {error && <p className="error" role="alert" title={error}>{errorMessage(error)}</p>}
      </section> : <RomImport locked={locked} onBusy={setSaving} onImported={onRomsImported} />}
    </Modal>
  );
}
