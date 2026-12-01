import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { useI18n } from "./i18n";
import { errorText } from "./library";

type Settings = { enabled: boolean; application_id: string; has_builtin_id: boolean };

export function DiscordSettings() {
  const { t, errorMessage } = useI18n();
  const [saved, setSaved] = useState<Settings | null>(null);
  const [id, setId] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    void invoke<Settings>("get_discord_settings").then((settings) => {
      if (!active) return;
      setSaved(settings);
      setId(settings.application_id);
    }, (reason: unknown) => { if (active) setError(errorText(reason)); });
    return () => { active = false; };
  }, []);

  async function update(settings: Settings) {
    setBusy(true);
    setNotice(false);
    setError("");
    try {
      await invoke("save_discord_settings", { settings });
      setSaved(settings);
      setNotice(true);
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="settings-section general-section" aria-labelledby="discord-heading">
      <h3 id="discord-heading">{t("Discord Rich Presence")}</h3>
      <label className="switch-row">
        <span><strong>{t("Share game activity")}</strong><small>{t("Show the current game and achievement progress on your Discord profile.")}</small></span>
        <input type="checkbox" role="switch" checked={saved?.enabled ?? true} disabled={!saved || busy}
          onChange={(event) => { if (saved) void update({ ...saved, enabled: event.target.checked }); }} />
      </label>
      <form className="field" onSubmit={(event) => {
        event.preventDefault();
        if (saved && !busy) void update({ ...saved, application_id: id.trim() });
      }}>
        <label htmlFor="discord-app-id">{t("Discord Application ID")}</label>
        <div className="file-control">
          <input id="discord-app-id" inputMode="numeric" autoComplete="off" value={id} disabled={!saved || busy}
            placeholder={saved?.has_builtin_id ? t("Use the built-in ID") : t("Enter your Application ID")}
            onChange={(event) => { setId(event.target.value); setNotice(false); }} />
          <button disabled={!saved || busy || saved.application_id === id.trim()}>{t("Save")}</button>
        </div>
      </form>
      {saved && !saved.has_builtin_id && <p className="settings-note">{t("A Discord Application ID is required for this build.")}</p>}
      {notice && <p className="muted" role="status">{t("Discord settings saved.")}</p>}
      {error && <p className="error" title={error} role="alert">{errorMessage(error)}</p>}
    </section>
  );
}
