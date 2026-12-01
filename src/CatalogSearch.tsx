import { useState, type FormEvent } from "react";
import { useI18n, type TranslationKey } from "./i18n";
import { chooseCoverImage, errorText, type CatalogCandidate } from "./library";

function CatalogThumbnail({
  coverUrl,
  fallbackUrl,
}: {
  coverUrl: string | null;
  fallbackUrl: string | null;
}) {
  const initial = coverUrl ?? fallbackUrl;
  const [src, setSrc] = useState<string | null>(initial);
  const [triedFallback, setTriedFallback] = useState(false);

  return (
    <span className="match-thumbnail catalog-poster" aria-hidden="true">
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor">
        <rect x="4" y="6" width="16" height="12" rx="3" />
        <path d="M7 12h6m-3-3v6m6-4h1m1 3h1" />
      </svg>
      {src && (
        <img
          src={src}
          alt=""
          loading="lazy"
          decoding="async"
          referrerPolicy="no-referrer"
          onError={() => {
            if (!triedFallback && fallbackUrl && fallbackUrl !== src) {
              setTriedFallback(true);
              setSrc(fallbackUrl);
            } else {
              setSrc(null);
            }
          }}
        />
      )}
    </span>
  );
}

export function CatalogResultList({
  results,
  disabled,
  className = "",
  onSelect,
}: {
  results: CatalogCandidate[];
  disabled: boolean;
  className?: string;
  onSelect: (candidate: CatalogCandidate) => void;
}) {
  const { t } = useI18n();

  return (
    <ul className={`match-list catalog-results ${className}`.trim()}>
      {results.map((match) => {
        const yearText = match.release_year ? String(match.release_year) : t("Year unavailable");
        const secondary =
          match.platforms.length > 0
            ? match.platforms.join(", ")
            : match.developer
              ? match.developer
              : match.steam_app_id !== null
                ? `${t("App ID")} ${match.steam_app_id}`
                : "";
        return (
          <li key={match.id}>
            <button
              className="match-result catalog-result"
              type="button"
              disabled={disabled}
              onClick={() => onSelect(match)}
            >
              <CatalogThumbnail coverUrl={match.cover_url} fallbackUrl={match.thumbnail_url} />
              <span className="catalog-copy">
                <span className="catalog-heading">
                  <strong className="catalog-title">{match.title}</strong>
                  <span className="source-badge" data-source={match.source}>
                    {match.source}
                  </span>
                </span>
                <small className="catalog-meta">
                  {secondary ? `${yearText} · ${secondary}` : yearText}
                </small>
              </span>
            </button>
          </li>
        );
      })}
    </ul>
  );
}

export function ManualGameForm({
  initialTitle,
  submitKey,
  disabled,
  saving,
  inputIdPrefix,
  onBack,
  onSubmit,
  onError,
}: {
  initialTitle: string;
  submitKey: TranslationKey;
  disabled: boolean;
  saving: boolean;
  inputIdPrefix: string;
  onBack: () => void;
  onSubmit: (title: string, coverSource: string) => void;
  onError: (message: string) => void;
}) {
  const { t } = useI18n();
  const [title, setTitle] = useState(initialTitle);
  const [coverSource, setCoverSource] = useState("");
  const [picking, setPicking] = useState(false);
  const busy = disabled || picking || saving;
  const coverId = `${inputIdPrefix}-manual-cover`;

  async function pickCover() {
    setPicking(true);
    onError("");
    try {
      const selected = await chooseCoverImage();
      if (selected) setCoverSource(selected);
    } catch (reason) {
      onError(errorText(reason));
    } finally {
      setPicking(false);
    }
  }

  function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy || !title.trim()) return;
    onSubmit(title.trim(), coverSource.trim());
  }

  return (
    <form className="manual-entry-form" onSubmit={handleSubmit}>
      <div className="manual-entry-top">
        <button type="button" className="manual-back-link" disabled={busy} onClick={onBack}>
          {t("← Back to search")}
        </button>
      </div>
      <label className="field">
        <span>{t("Title")}</span>
        <input
          required
          value={title}
          disabled={busy}
          placeholder={t("Enter a game title")}
          onChange={(event) => setTitle(event.target.value)}
        />
      </label>
      <div className="field">
        <label htmlFor={coverId}>{t("Cover image (optional)")}</label>
        <div className="file-control">
          <input
            id={coverId}
            value={coverSource}
            disabled={busy}
            title={coverSource}
            placeholder={t("Image URL (https://...) or local file")}
            onChange={(event) => setCoverSource(event.target.value)}
          />
          <button type="button" disabled={busy} onClick={() => void pickCover()}>
            {t("Browse")}
          </button>
        </div>
      </div>
      <footer className="dialog-actions">
        <button type="button" disabled={busy} onClick={onBack}>
          {t("Cancel")}
        </button>
        <button className="primary" type="submit" disabled={busy || !title.trim()}>
          {saving ? t("Saving…") : t(submitKey)}
        </button>
      </footer>
    </form>
  );
}
