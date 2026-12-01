import { useState } from "react";
import { saveLanguage, useI18n, type Language } from "./i18n";

const languages = [["en", "English"], ["pt", "Português"]] as const;

function Flag({ language }: { language: Language }) {
  if (language === "en") {
    return (
      <svg viewBox="0 0 60 40" aria-hidden="true">
        <path fill="#012169" d="M0 0h60v40H0z" />
        <path stroke="#fff" strokeWidth="8" d="m-2-2 64 44m0-44L-2 42" />
        <path stroke="#c8102e" strokeWidth="3" d="m-2-1 64 42m0-42L-2 41" />
        <path stroke="#fff" strokeWidth="12" d="M0 20h60M30 0v40" />
        <path stroke="#c8102e" strokeWidth="7" d="M0 20h60M30 0v40" />
      </svg>
    );
  }
  return (
    <svg viewBox="0 0 60 40" aria-hidden="true">
      <path fill="#046a38" d="M0 0h24v40H0z" />
      <path fill="#da291c" d="M24 0h36v40H24z" />
      <g fill="none" stroke="#ffd842" strokeWidth="1.7">
        <circle cx="24" cy="20" r="10" />
        <ellipse cx="24" cy="20" rx="4" ry="10" />
        <path d="M14 20h20m-18-6 16 12m-16 0 16-12" />
      </g>
      <path fill="#da291c" stroke="#fff" strokeWidth=".6" d="M18 13h12v8c0 3-3 6-6 7-3-1-6-4-6-7z" />
      <path fill="#fff" d="M20 15h8v6c0 2-2 4-4 5-2-1-4-3-4-5z" />
      <path fill="#012169" d="M23 16h2v2h-2zm-2 3h2v2h-2zm3 0h2v2h-2zm2 0h1v2h-1zm-3 3h2v2h-2z" />
    </svg>
  );
}

export function LanguageOptions({ disabled, labelledBy, onSelect }: {
  disabled: boolean;
  labelledBy: string;
  onSelect: (language: Language) => void;
}) {
  const { language } = useI18n();
  return (
    <div className="language-options" role="group" aria-labelledby={labelledBy}>
      {languages.map(([id, label]) => (
        <button key={id} type="button" lang={id === "pt" ? "pt-PT" : "en"} aria-pressed={id === language}
          disabled={disabled} onClick={() => onSelect(id)}>
          <Flag language={id} />
          {label}
        </button>
      ))}
    </div>
  );
}

export function LanguagePicker() {
  const { language, t } = useI18n();
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);

  async function select(next: Language) {
    if (next === language || saving) return;
    setSaving(true);
    setFailed(false);
    try {
      await saveLanguage(next);
    } catch {
      setFailed(true);
    } finally {
      setSaving(false);
    }
  }

  return (
    <section className="settings-section language-settings" aria-labelledby="language-heading">
      <h3 id="language-heading">{t("Language / Idioma")}</h3>
      <LanguageOptions disabled={saving} labelledBy="language-heading" onSelect={(next) => void select(next)} />
      {failed && <p className="error" role="alert">{t("Could not change the language.")}</p>}
    </section>
  );
}
