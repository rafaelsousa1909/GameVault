import { useI18n } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState, type FormEvent } from "react";
import { CloseButton, Modal } from "./LibraryUi";
import { errorText } from "./library";
import { Appearance } from "./Appearance";
import { LanguagePicker } from "./LanguagePicker";
import { BackupSettings } from "./BackupSettings";
import { DiscordSettings } from "./DiscordSettings";
import { UpdateSettings, type UpdatesState } from "./Updates";
import type { ThemeSettings } from "./theme";

type SavedSettings = {
  has_steam_api_key: boolean;
  has_rawg_api_key: boolean;
  steam_id_64: string;
  custom_emulator_paths: string[];
};

export function Settings({
  onClose, theme, onPreviewTheme, onThemeSaved, onRunSetup, updates,
}: {
  onClose: () => void;
  theme: ThemeSettings;
  onPreviewTheme: (theme: ThemeSettings) => void;
  onThemeSaved: (theme: ThemeSettings) => void;
  onRunSetup: () => void;
  updates: UpdatesState;
}) {
  const { t, errorMessage } = useI18n();
  const [tab, setTab] = useState<"appearance" | "general" | "updates">("appearance");
  const [settings, setSettings] = useState<SavedSettings | null>(null);
  const [key, setKey] = useState("");
  const [removeKey, setRemoveKey] = useState(false);
  const [rawgKey, setRawgKey] = useState("");
  const [removeRawgKey, setRemoveRawgKey] = useState(false);
  const [steamId, setSteamId] = useState("");
  const [showSteamId, setShowSteamId] = useState(false);
  const [paths, setPaths] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    void invoke<SavedSettings>("get_integration_settings").then((saved) => {
      if (!active) return;
      setSettings(saved);
      setSteamId(saved.steam_id_64);
      setPaths(saved.custom_emulator_paths.join("\n"));
    }, (reason: unknown) => { if (active) setError(errorText(reason)); });
    return () => { active = false; };
  }, []);

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (saving || !settings) return;
    setSaving(true);
    setError("");
    try {
      await invoke("save_integration_settings", {
        settings: {
          steam_api_key: removeKey ? "" : key.trim() || null,
          rawg_api_key: removeRawgKey ? "" : rawgKey.trim() || null,
          steam_id_64: steamId,
          custom_emulator_paths: paths.split(/\r?\n/).map((path) => path.trim()).filter(Boolean),
        },
      });
      onClose();
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Modal titleId="settings-title" className="settings-dialog" onClose={() => { if (!saving) onClose(); }}>
      <header className="dialog-heading">
        <h2 id="settings-title">{t("Settings")}</h2>
        <CloseButton onClose={onClose} disabled={saving} />
      </header>
      <div className="settings-tabs filters" role="group" aria-label={t("Settings sections")}>
        <button type="button" aria-pressed={tab === "appearance"} onClick={() => { setTab("appearance"); setShowSteamId(false); }}>{t("Appearance")}</button>
        <button type="button" aria-pressed={tab === "general"} onClick={() => setTab("general")}>{t("General")}</button>
        <button type="button" aria-pressed={tab === "updates"} onClick={() => setTab("updates")}>{t("About / Updates")}</button>
      </div>
      <div className="settings-body">
        {tab === "updates" && <UpdateSettings state={updates} />}
        <div hidden={tab !== "appearance"}>
          <Appearance current={theme} onPreview={onPreviewTheme} onSaved={onThemeSaved} />
        </div>
        <div hidden={tab !== "general"}>
          <LanguagePicker />
          <div className="general-section">
            <button type="button" disabled={saving} onClick={onRunSetup}>{t("Run Setup Wizard")}</button>
          </div>
          <StartupSetting />
          <DiscordSettings />
          <BackupSettings />
          <form className="settings-section integration-form" onSubmit={(event) => void save(event)}>
        <h3>{t("Integrations")}</h3>
        <label className="field">
          <span>{t("Steam Web API key")}</span>
          <input type="password" autoComplete="off" disabled={!settings || removeKey || saving}
            placeholder={settings?.has_steam_api_key ? t("A key is saved") : t("Optional")}
            value={key} onChange={(event) => setKey(event.target.value)} />
        </label>
        <p className="settings-note">
          {t("GameVault stores your key locally on this PC and sends it only to Steam when syncing.")}
          {" "}<a href="https://steamcommunity.com/dev/apikey" onClick={(event) => {
            event.preventDefault();
            void invoke("open_steam_api_key_page").catch((reason: unknown) => setError(errorText(reason)));
          }}>{t("Get a Steam Web API key")}</a>
        </p>
        {settings?.has_steam_api_key && (
          <label className="settings-checkbox">
            <input type="checkbox" checked={removeKey} disabled={saving} onChange={(event) => setRemoveKey(event.target.checked)} />
            {t("Remove saved key")}
          </label>
        )}
        <div className="field">
          <label htmlFor="settings-steam-id">SteamID64</label>
          <div className="steam-id-field">
            <input id="settings-steam-id" type={showSteamId ? "text" : "password"} inputMode="numeric"
              autoComplete="off" placeholder={t("Optional, for player unlocks")} value={steamId}
              disabled={!settings || saving} onChange={(event) => setSteamId(event.target.value)} />
            <button type="button" aria-controls="settings-steam-id" title={showSteamId ? t("Hide SteamID64") : t("Show SteamID64")}
              aria-label={showSteamId ? t("Hide SteamID64") : t("Show SteamID64")} disabled={!settings || saving}
              onClick={() => setShowSteamId(!showSteamId)}>{showSteamId ? t("Hide") : t("Show")}</button>
          </div>
        </div>
        <label className="field">
          <span>{t("RAWG API key (optional)")}</span>
          <input type="password" autoComplete="off" disabled={!settings || removeRawgKey || saving}
            placeholder={settings?.has_rawg_api_key ? t("A key is saved") : t("Optional")}
            value={rawgKey} onChange={(event) => setRawgKey(event.target.value)} />
        </label>
        <p className="settings-note">
          {t("Optional: unlocks 500,000+ cross-platform games in catalog search.")}
          {" "}<a href="https://rawg.io/apidocs" onClick={(event) => {
            event.preventDefault();
            void invoke("open_rawg_api_key_page").catch((reason: unknown) => setError(errorText(reason)));
          }}>{t("Get a free RAWG API key")}</a>
        </p>
        {settings?.has_rawg_api_key && (
          <label className="settings-checkbox">
            <input type="checkbox" checked={removeRawgKey} disabled={saving} onChange={(event) => setRemoveRawgKey(event.target.checked)} />
            {t("Remove saved RAWG key")}
          </label>
        )}
        <label className="field">
          <span>{t("Custom emulator save folders")}</span>
          <textarea rows={3} value={paths} disabled={!settings || saving}
            placeholder={"C:\\Emulator\\Saves"} onChange={(event) => setPaths(event.target.value)} />
          <small className="settings-note">{t("Enter one full directory path per line. Each folder should contain Steam App ID subfolders.")}</small>
        </label>
        {error && <p className="error" role="alert" title={error}>{errorMessage(error)}</p>}
        <footer className="dialog-actions">
          <button type="button" disabled={saving} onClick={onClose}>{t("Cancel")}</button>
          <button className="primary" disabled={!settings || saving}>{saving ? t("Saving…") : t("Save settings")}</button>
        </footer>
          </form>
        </div>
      </div>
    </Modal>
  );
}

function StartupSetting() {
  const { t, errorMessage } = useI18n();
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    void invoke<boolean>("get_autostart_enabled").then(
      (value) => { if (active) setEnabled(value); },
      (reason: unknown) => { if (active) setError(errorText(reason)); },
    );
    return () => { active = false; };
  }, []);

  async function change(next: boolean) {
    setPending(true);
    setError("");
    try {
      await invoke("set_autostart_enabled", { enabled: next });
      setEnabled(next);
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setPending(false);
    }
  }

  return (
    <section className="settings-section startup-settings" aria-labelledby="startup-heading">
      <h3 id="startup-heading">{t("Startup")}</h3>
      <label className="switch-row">
        <span><strong>{t("Start with Windows")}</strong><small>{t("GameVault starts in the system tray.")}</small></span>
        <input type="checkbox" role="switch" checked={enabled ?? false} disabled={enabled === null || pending}
          onChange={(event) => void change(event.target.checked)} />
      </label>
      {error && <p className="error" role="alert" title={error}>{errorMessage(error)}</p>}
    </section>
  );
}
