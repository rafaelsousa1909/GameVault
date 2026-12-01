import { useI18n } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState, type FormEvent } from "react";
import { CatalogResultList, ManualGameForm } from "./CatalogSearch";
import { CloseButton, Modal, StatusOptions } from "./LibraryUi";
import { RomImport } from "./RomImport";
import { chooseExecutable, errorText, type CatalogCandidate } from "./library";

export function AddGame({ onClose, onAdded, onRomsImported }: {
  onClose: () => void;
  onAdded: (backlog: boolean) => void;
  onRomsImported: (count: number) => void;
}) {
  const { t, errorMessage } = useI18n();
  const [mode, setMode] = useState<"installed" | "backlog" | "roms">("installed");
  const [search, setSearch] = useState("");
  const [results, setResults] = useState<CatalogCandidate[] | null>(null);
  const [searchError, setSearchError] = useState("");
  const [manualBacklog, setManualBacklog] = useState(false);
  const [title, setTitle] = useState("");
  const [exePath, setExePath] = useState("");
  const [status, setStatus] = useState("Playing");
  const [picking, setPicking] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const locked = picking || saving;
  const term = search.trim();

  useEffect(() => {
    if (mode !== "backlog" || manualBacklog || term.length < 2) return;
    let active = true;
    const timer = setTimeout(() => {
      void invoke<CatalogCandidate[]>("search_games_catalog", { query: term }).then(
        (matches) => {
          if (!active) return;
          setResults(matches.slice(0, 12));
          setSearchError("");
        },
        (reason: unknown) => {
          if (active) setSearchError(errorText(reason));
        },
      );
    }, 350);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [manualBacklog, mode, term]);

  function switchMode(next: typeof mode) {
    if (next === mode) return;
    setError("");
    setResults(null);
    setSearchError("");
    setManualBacklog(false);
    setMode(next);
  }

  async function addCatalogBacklog(candidate: CatalogCandidate) {
    if (locked) return;
    setSaving(true);
    setError("");
    try {
      await invoke<number>("add_catalog_backlog_game", { candidate });
      onAdded(true);
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setSaving(false);
    }
  }

  async function addManualBacklog(customTitle: string, coverSource: string) {
    if (locked) return;
    setSaving(true);
    setError("");
    try {
      await invoke<number>("add_manual_backlog_game", {
        title: customTitle,
        coverSource: coverSource || null,
      });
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
      </form> : mode === "backlog" ? <section className="dialog-form" aria-label={t("Catalog search")}>
        {manualBacklog ? (
          <>
            <ManualGameForm
              initialTitle={term}
              submitKey="Add to Backlog"
              disabled={picking}
              saving={saving}
              inputIdPrefix="backlog"
              onBack={() => {
                setError("");
                setManualBacklog(false);
              }}
              onSubmit={(customTitle, coverSource) => void addManualBacklog(customTitle, coverSource)}
              onError={setError}
            />
            {error && <p className="error" role="alert" title={error}>{errorMessage(error)}</p>}
          </>
        ) : (
          <>
            <label className="field">
              <span>{t("Search catalog")}</span>
              <input
                type="search"
                value={search}
                disabled={saving}
                placeholder={t("Search any game (Steam, GOG, Consoles...)")}
                onChange={(event) => {
                  const next = event.target.value;
                  if (next.trim() !== term) {
                    setResults(null);
                    setSearchError("");
                  }
                  setError("");
                  setSearch(next);
                }}
              />
            </label>
            {searchError ? (
              <p className="error" role="alert" title={searchError}>{errorMessage(searchError)}</p>
            ) : (
              term.length >= 2 && (
                results === null ? (
                  <p role="status" className="muted">{t("Searching catalogs…")}</p>
                ) : results.length === 0 ? (
                  <p role="status" className="muted">{t("No games found.")}</p>
                ) : (
                  <CatalogResultList
                    results={results}
                    disabled={saving}
                    className="backlog-results"
                    onSelect={(match) => void addCatalogBacklog(match)}
                  />
                )
              )
            )}
            {saving && <p role="status" className="muted">{t("Adding game…")}</p>}
            {error && <p className="error" role="alert" title={error}>{errorMessage(error)}</p>}
            <div className="manual-fallback-row">
              <button
                type="button"
                className="manual-fallback-link"
                disabled={locked}
                onClick={() => {
                  setError("");
                  setManualBacklog(true);
                }}
              >
                {t("Not listed? Add manually")}
              </button>
            </div>
          </>
        )}
      </section> : <RomImport locked={locked} onBusy={setSaving} onImported={onRomsImported} />}
    </Modal>
  );
}
