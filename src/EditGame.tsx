import { useI18n } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { useState, type FormEvent } from "react";
import { CloseButton, Modal } from "./LibraryUi";
import { chooseExecutable, errorText, type Game } from "./library";

export function EditGame({
  game, onClose, onSaved,
}: {
  game: Game;
  onClose: () => void;
  onSaved: () => Promise<void>;
}) {
  const { t, errorMessage } = useI18n();
  const [title, setTitle] = useState(game.title);
  const [exePath, setExePath] = useState(game.exe_path ?? "");
  const [initialTotal] = useState(game.total_seconds);
  const [hours, setHours] = useState(String(Math.floor(game.total_seconds / 3600)));
  const [minutes, setMinutes] = useState(String(Math.floor(game.total_seconds / 60) % 60));
  const [seconds, setSeconds] = useState(String(game.total_seconds % 60));
  const [busy, setBusy] = useState<"pick" | "save" | null>(null);
  const [error, setError] = useState("");

  async function pick() {
    setBusy("pick");
    setError("");
    try {
      const path = await chooseExecutable(exePath || undefined);
      if (path) setExePath(path);
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(null);
    }
  }

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    const total = Number(hours) * 3600 + Number(minutes) * 60 + Number(seconds);
    if (!Number.isSafeInteger(total) || total < 0) {
      setError("Enter a valid nonnegative playtime.");
      return;
    }
    if (total < (game.steam_prior ?? 0)) {
      setError("Total playtime must include the imported Steam time.");
      return;
    }
    setBusy("save");
    setError("");
    try {
      await invoke("edit_game", { gameId: game.id, title, exePath, totalSeconds: total === initialTotal ? null : total });
      await onSaved();
      onClose();
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(null);
    }
  }

  return (
    <Modal titleId="edit-game-title" onClose={() => { if (!busy) onClose(); }}>
      <header className="dialog-heading">
        <h2 id="edit-game-title">{t("Edit Game")}</h2>
        <CloseButton onClose={onClose} disabled={busy !== null} />
      </header>
      <form className="dialog-form" onSubmit={(event) => void save(event)}>
        <label className="field">
          <span>{t("Title")}</span>
          <input required value={title} onChange={(event) => setTitle(event.target.value)} />
        </label>
        <div className="field">
          <label htmlFor="edit-exe-path">{t("Game executable")}</label>
          <div className="file-control">
            <input id="edit-exe-path" value={exePath} readOnly title={exePath} placeholder={t("No executable linked")} />
            <button type="button" disabled={busy !== null} onClick={() => void pick()}>{t("Browse")}</button>
          </div>
        </div>
        <fieldset className="playtime-fields field">
          <legend>{t("Total playtime")}</legend>
          <div>
            <label className="field"><span>{t("Hours")}</span><input type="number" min="0" step="1" required
              value={hours} onChange={(event) => setHours(event.target.value)} /></label>
            <label className="field"><span>{t("Minutes")}</span><input type="number" min="0" max="59" step="1" required
              value={minutes} onChange={(event) => setMinutes(event.target.value)} /></label>
            <label className="field"><span>{t("Seconds")}</span><input type="number" min="0" max="59" step="1" required
              value={seconds} onChange={(event) => setSeconds(event.target.value)} /></label>
          </div>
          <small className="settings-note">{t("Recorded sessions stay in your history when you adjust the total.")}</small>
        </fieldset>
        {error && <p className="error" role="alert" title={error}>{errorMessage(error)}</p>}
        <footer className="dialog-actions">
          <button type="button" onClick={onClose} disabled={busy !== null}>{t("Cancel")}</button>
          <button className="primary" disabled={!title.trim() || busy !== null}>
            {busy === "save" ? t("Saving…") : t("Save Changes")}
          </button>
        </footer>
      </form>
    </Modal>
  );
}
