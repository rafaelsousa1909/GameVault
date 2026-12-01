import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { ThemeGlowToggle, ThemePresetOptions } from "./Appearance";
import { BrandIcon } from "./BrandIcon";
import { LanguageOptions } from "./LanguagePicker";
import { saveLanguage, useI18n, type Language } from "./i18n";
import { errorText } from "./library";
import type { ThemeSettings } from "./theme";

const steps = ["Language", "Theme", "Steam"] as const;
const titles = ["Choose your language", "Choose your theme", "Steam Integration (Optional)"] as const;

export function Onboarding({ initialTheme, onPreview, onFinish, onCancel }: {
  initialTheme: ThemeSettings;
  onPreview: (theme: ThemeSettings) => void;
  onFinish: (theme: ThemeSettings) => void;
  onCancel?: () => void;
}) {
  const { t, language, errorMessage } = useI18n();
  const [step, setStep] = useState<0 | 1 | 2>(0);
  const [theme, setTheme] = useState(initialTheme);
  const [apiKey, setApiKey] = useState("");
  const [steamId, setSteamId] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const heading = useRef<HTMLHeadingElement>(null);

  useEffect(() => { heading.current?.focus(); }, [step]);

  function move(next: typeof step) {
    setError("");
    setStep(next);
  }

  async function run(work: () => Promise<void>) {
    setBusy(true);
    setError("");
    try { await work(); }
    catch (reason) { setError(errorText(reason)); }
    finally { setBusy(false); }
  }

  function preview(next: ThemeSettings) {
    setTheme(next);
    onPreview(next);
  }

  function finish(saveSteam: boolean) {
    return run(async () => {
      await invoke("finish_onboarding", {
        theme,
        steamApiKey: saveSteam ? apiKey.trim() || null : null,
        steamId64: saveSteam ? steamId.trim() || null : null,
      });
      onFinish(theme);
    });
  }

  return (
    <main className="setup-card view-enter" aria-labelledby="setup-title">
      <header className="setup-heading">
        <BrandIcon />
        <h1 id="setup-title">{t("Welcome to GameVault")}</h1>
      </header>
      <ol className="setup-steps" aria-label={t("Setup progress")}>
        {steps.map((label, index) => (
          <li key={label} aria-current={index === step ? "step" : undefined} data-completed={index < step}>
            <span aria-hidden="true">{index < step ? "✓" : index + 1}</span>{t(label)}
          </li>
        ))}
      </ol>
      <form className="setup-form" onSubmit={(event) => {
        event.preventDefault();
        if (busy) return;
        if (step === 2) void finish(true);
        else move(step === 0 ? 1 : 2);
      }}>
        <div className="setup-content">
          <h2 id="setup-step-title" ref={heading} tabIndex={-1}>{t(titles[step])}</h2>
          {step === 0 && (
            <LanguageOptions disabled={busy} labelledBy="setup-step-title" onSelect={(next: Language) => {
              if (next !== language) void run(() => saveLanguage(next));
            }} />
          )}
          {step === 1 && <>
            <ThemePresetOptions theme={theme} onChange={preview} />
            <ThemeGlowToggle theme={theme} onChange={preview} />
          </>}
          {step === 2 && <>
            <label className="field">
              <span>{t("Steam Web API key")}</span>
              <input type="password" autoComplete="off" disabled={busy} value={apiKey} onChange={(event) => setApiKey(event.target.value)} />
            </label>
            <label className="field">
              <span>SteamID64</span>
              <input type="password" inputMode="numeric" autoComplete="off" disabled={busy} value={steamId} onChange={(event) => setSteamId(event.target.value)} />
            </label>
            <p className="settings-note">
              {t("GameVault stores your key locally on this PC and sends it only to Steam when syncing.")}{" "}
              <a href="https://steamcommunity.com/dev/apikey" onClick={(event) => {
                event.preventDefault();
                void invoke("open_steam_api_key_page").catch((reason: unknown) => setError(errorText(reason)));
              }}>{t("Get a Steam Web API key")}</a>
            </p>
            {onCancel && <p className="settings-note">{t("Leave fields empty to keep your saved Steam settings.")}</p>}
          </>}
          {error && <p className="error" role="alert" title={error}>{errorMessage(error)}</p>}
        </div>
        <footer className="setup-actions">
          {step === 0 && onCancel && <button type="button" disabled={busy} onClick={onCancel}>{t("Cancel")}</button>}
          {step > 0 && <button type="button" disabled={busy} onClick={() => move(step === 2 ? 1 : 0)}>{t("Back")}</button>}
          <div className="setup-forward">
            {step === 2 && <button type="button" disabled={busy} onClick={() => void finish(false)}>{t("Skip for now")}</button>}
            <button type="submit" className="primary" disabled={busy}>
              {step === 2 ? t(busy ? "Saving…" : "Save & Finish") : t("Next")}
            </button>
          </div>
        </footer>
      </form>
    </main>
  );
}
