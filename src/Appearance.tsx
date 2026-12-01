import { useI18n } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { useState, type CSSProperties } from "react";
import { errorText } from "./library";
import { presetTheme, themePresets, type ThemePreset, type ThemeSettings } from "./theme";

const customColors = [
  ["accent_primary", "Primary accent"],
  ["accent_secondary", "Secondary accent"],
  ["bg_base", "Background"],
] as const;

export function ThemePresetOptions({ theme, disabled = false, onChange }: {
  theme: ThemeSettings; disabled?: boolean; onChange: (theme: ThemeSettings) => void;
}) {
  const { t } = useI18n();
  return (
    <div className="theme-presets" role="group" aria-label={t("Theme presets")}>
      {(Object.keys(themePresets) as ThemePreset[]).map((id) => {
        const item = themePresets[id];
        const palette = {
          "--swatch-base": item.bg_base,
          "--swatch-surface": item.surface,
          "--swatch-primary": item.accent_primary,
          "--swatch-secondary": item.accent_secondary,
        } as CSSProperties;
        return (
          <button type="button" className="theme-preset" style={palette} key={id}
            aria-pressed={theme.preset === id} disabled={disabled}
            onClick={() => onChange(presetTheme(id, theme.glow_enabled))}>
            <span className="preset-swatch" aria-hidden="true"><i /><i /><i /></span>
            <span>{item.label}</span>
          </button>
        );
      })}
    </div>
  );
}

export function ThemeGlowToggle({ theme, disabled = false, onChange }: {
  theme: ThemeSettings; disabled?: boolean; onChange: (theme: ThemeSettings) => void;
}) {
  const { t } = useI18n();
  return (
    <label className="switch-row">
      <span><strong>{t("Accent glow and glass")}</strong><small>{t("Soft highlights on cards, dialogs, and toasts.")}</small></span>
      <input type="checkbox" role="switch" checked={theme.glow_enabled} disabled={disabled}
        onChange={(event) => onChange({ ...theme, glow_enabled: event.target.checked })} />
    </label>
  );
}

export function Appearance({
  current, onPreview, onSaved,
}: {
  current: ThemeSettings;
  onPreview: (theme: ThemeSettings) => void;
  onSaved: (theme: ThemeSettings) => void;
}) {
  const { t, errorMessage, text } = useI18n();
  const [draft, setDraft] = useState(current);
  const [busy, setBusy] = useState<"save" | "toast" | null>(null);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");
  const preset = themePresets[draft.preset];
  const changed = draft.preset !== current.preset || draft.glow_enabled !== current.glow_enabled ||
    customColors.some(([name]) => draft[name] !== current[name]);

  function change(theme: ThemeSettings) {
    setDraft(theme);
    onPreview(theme);
    setNotice("");
    setError("");
  }

  async function submit(action: "save" | "toast") {
    setBusy(action);
    setError("");
    try {
      if (action === "save") {
        await invoke("save_theme_preferences", { theme: draft });
        onSaved(draft);
        setNotice("Theme saved.");
      } else {
        await invoke("test_achievement_toast", { theme: draft });
      }
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(null);
    }
  }

  return (
    <section className="settings-section" aria-labelledby="appearance-heading">
      <h3 id="appearance-heading">{t("Appearance & Themes")}</h3>
      <ThemePresetOptions theme={draft} disabled={busy !== null} onChange={change} />
      <div className="color-controls">
        {customColors.map(([name, label]) => {
          const color = draft[name] ?? preset[name];
          return (
            <label key={name} className="color-control">
              <span>{t(label)}</span>
              <span className="color-value">
                <input type="color" value={color} disabled={busy !== null}
                  onChange={(event) => change({ ...draft, [name]: event.target.value })} />
                <span aria-hidden="true">{color.toUpperCase()}</span>
              </span>
            </label>
          );
        })}
      </div>
      <ThemeGlowToggle theme={draft} disabled={busy !== null} onChange={change} />
      {error && <p className="error" role="alert" title={error}>{errorMessage(error)}</p>}
      {notice && <p className="muted" role="status">{text(notice)}</p>}
      <footer className="appearance-actions">
        <button type="button" disabled={busy !== null} onClick={() => change(presetTheme(draft.preset))}>{t("Reset to Preset")}</button>
        <button type="button" disabled={busy !== null} onClick={() => void submit("toast")}>{t("Test Overlay Toast")}</button>
        <button type="button" className="primary" disabled={!changed || busy !== null}
          onClick={() => void submit("save")}>{busy === "save" ? t("Saving…") : t("Save Theme")}</button>
      </footer>
    </section>
  );
}
