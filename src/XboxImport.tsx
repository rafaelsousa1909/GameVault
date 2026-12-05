import { invoke } from "@tauri-apps/api/core";
import { useRef, useState } from "react";
import { Modal, CloseButton } from "./LibraryUi";
import { useI18n } from "./i18n";
import { errorText, playtime } from "./library";

type Title = {
  id: number;
  name: string;
  minutes: number | null;
  legacy: boolean;
};
type History = { account: string; titles: Title[] };
type Result = {
  minutes: number | null;
  awards: number | null;
  warnings: string[];
};

export function XboxImport({
  onClose,
  onChanged,
}: {
  onClose: () => void;
  onChanged: () => Promise<void>;
}) {
  const { t, text } = useI18n();
  const [key, setKey] = useState("");
  const [history, setHistory] = useState<History | null>(null);
  const [selected, setSelected] = useState<number[]>([]);
  const [results, setResults] = useState<Record<number, Result>>({});
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState("");
  const [error, setError] = useState("");
  const stop = useRef(false);

  async function scan() {
    setBusy(true);
    setError("");
    try {
      const data = await invoke<History>("xbox_history", { key: key.trim() });
      setHistory(data);
      setSelected(data.titles.map((title) => title.id));
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(false);
    }
  }
  async function save() {
    if (!history) return;
    stop.current = false;
    setBusy(true);
    setError("");
    try {
      const games = history.titles.filter((title) =>
        selected.includes(title.id),
      );
      for (const [index, title] of games.entries()) {
        if (stop.current) break;
        setProgress(`${index + 1}/${games.length} · ${title.name}`);
        const result = await invoke<Result>("import_xbox_title", {
          key: key.trim(),
          account: history.account,
          title,
        });
        setResults((old) => ({ ...old, [title.id]: result }));
        if (!result.warnings.length)
          setSelected((old) => old.filter((id) => id !== title.id));
        if (
          result.warnings.some(
            (w) => w.includes("request limit") || w.includes("refused access"),
          )
        )
          break;
      }
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(false);
      setProgress("");
      await onChanged();
    }
  }
  return (
    <Modal
      titleId="xbox-title"
      className="steam-dialog"
      onClose={() => {
        if (!busy) onClose();
      }}
    >
      <header className="dialog-heading">
        <h2 id="xbox-title">{t("Import from Xbox")}</h2>
        <CloseButton disabled={busy} onClose={onClose} />
      </header>
      <div className="steam-body">
        {!history ? (
          <>
            <p>
              {t(
                "Connect with a personal OpenXBL key to import games from your Xbox play history. Your key is used only while this window is open.",
              )}
            </p>
            <label className="field">
              {t("OpenXBL API key")}
              <input
                type="password"
                autoComplete="off"
                disabled={busy}
                value={key}
                onChange={(e) => setKey(e.target.value)}
              />
            </label>
            <button
              disabled={busy}
              onClick={() =>
                void invoke("open_xbox_key_page").catch((e) =>
                  setError(errorText(e)),
                )
              }
            >
              {t("Get an OpenXBL key")}
            </button>
          </>
        ) : (
          <>
            <p>
              {t(
                "Select games to import or update. Playtime and achievements depend on what each game shares.",
              )}
            </p>
            {history.titles.length === 0 ? (
              <p>{t("No games found in your Xbox history.")}</p>
            ) : (
              <>
                <label>
                  <input
                    type="checkbox"
                    disabled={busy}
                    checked={selected.length === history.titles.length}
                    onChange={(e) =>
                      setSelected(
                        e.target.checked ? history.titles.map((g) => g.id) : [],
                      )
                    }
                  />
                  {t("Select all")}
                </label>
                <ul className="steam-list rom-preview">
                  {history.titles.map((g) => (
                    <li key={g.id}>
                      <label>
                        <input
                          type="checkbox"
                          disabled={busy}
                          checked={selected.includes(g.id)}
                          onChange={(e) =>
                            setSelected((old) =>
                              e.target.checked
                                ? [...old, g.id]
                                : old.filter((id) => id !== g.id),
                            )
                          }
                        />
                        <span>
                          {g.name}
                          {results[g.id] && (
                            <small>
                              {t("Saved")} ·{" "}
                              {results[g.id]!.minutes === null
                                ? t("Playtime unavailable")
                                : playtime(results[g.id]!.minutes! * 60)}{" "}
                              ·{" "}
                              {results[g.id]!.awards === null
                                ? t("Achievements unavailable")
                                : t("Achievements") +
                                  ": " +
                                  results[g.id]!.awards}
                              {results[g.id]!.warnings.map((w) => (
                                <span key={w}> · {text(w)}</span>
                              ))}
                            </small>
                          )}
                        </span>
                      </label>
                    </li>
                  ))}
                </ul>
              </>
            )}
          </>
        )}
        {error && (
          <p role="alert" className="error">
            {text(error)}
          </p>
        )}
        {progress && (
          <p role="status">
            {progress}{" "}
            <button
              type="button"
              onClick={() => {
                stop.current = true;
              }}
            >
              {t("Stop after this game")}
            </button>
          </p>
        )}
      </div>
      <footer className="dialog-actions">
        <button disabled={busy} onClick={onClose}>
          {t("Close")}
        </button>
        {history ? (
          <button
            className="primary"
            disabled={busy || !selected.length}
            onClick={() => void save()}
          >
            {t("Import selected games")} ({selected.length})
          </button>
        ) : (
          <button
            className="primary"
            disabled={busy || !key.trim()}
            onClick={() => void scan()}
          >
            {t("Load Xbox history")}
          </button>
        )}
      </footer>
    </Modal>
  );
}
