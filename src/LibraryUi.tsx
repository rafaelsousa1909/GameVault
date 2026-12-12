import { useI18n } from "./i18n";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { gameStatuses, sessionTime, type GameStatus, type TrackingStatus } from "./library";

export function Modal({
  titleId,
  className = "",
  onClose,
  children,
}: {
  titleId: string;
  className?: string;
  onClose: () => void;
  children: ReactNode;
}) {
  const dialog = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  return (
    <dialog
      ref={dialog}
      className={className}
      aria-labelledby={titleId}
      onCancel={(event) => {
        event.preventDefault();
        event.stopPropagation();
        onClose();
      }}
    >
      {children}
    </dialog>
  );
}

export function CloseButton({ onClose, disabled }: { onClose: () => void; disabled?: boolean }) {
  const { t } = useI18n();
  return (
    <button className="close-button" type="button" aria-label={t("Close")} onClick={onClose} disabled={disabled}>
      <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true">
        <path d="m3.5 3.5 7 7m0-7-7 7" fill="none" stroke="currentColor" />
      </svg>
    </button>
  );
}

export function StatusOptions({ current }: { current?: string }) {
  const { t } = useI18n();
  return (
    <>
      {current && !gameStatuses.includes(current as GameStatus) && <option>{current}</option>}
      {gameStatuses.map((status) => <option key={status} value={status}>{t(status)}</option>)}
    </>
  );
}

export function Artwork({
  path,
  title,
  gameId,
  type,
}: {
  path: string | null;
  title: string;
  gameId: number;
  type: "poster" | "hero";
}) {
  const [failedPath, setFailedPath] = useState<string | null>(null);
  const [softBackdropPath, setSoftBackdropPath] = useState<string | null>(null);
  const initials = title.trim().split(/\s+/).slice(0, 2).map((part) => [...part][0]).join("");
  const softBackdrop = type === "hero" && Boolean(path && softBackdropPath === path);

  return (
    <div
      className={`artwork artwork-${type}`}
      data-palette={gameId % 4}
      data-soft-backdrop={softBackdrop || undefined}
      aria-hidden="true"
    >
      {path && path !== failedPath ? (
        <img
          src={convertFileSrc(path)}
          alt=""
          loading={type === "poster" ? "lazy" : undefined}
          decoding="async"
          onLoad={(event) => {
            if (type !== "hero") return;
            const { naturalWidth, naturalHeight } = event.currentTarget;
            if (naturalWidth > 0 && (naturalWidth < 640 || naturalHeight >= naturalWidth)) {
              setSoftBackdropPath(path);
            } else if (softBackdropPath === path) {
              setSoftBackdropPath(null);
            }
          }}
          onError={() => setFailedPath(path)}
        />
      ) : (
        <span className="artwork-initials">{initials}</span>
      )}
    </div>
  );
}

export function TrackingBar({
  tracking,
  ready,
  error,
}: {
  tracking: TrackingStatus | null;
  ready: boolean;
  error: string;
}) {
  const { t } = useI18n();
  const state = error || !tracking ? "idle" : tracking.is_paused ? "paused" : "active";
  const label = error ? t("Unavailable")
    : !ready ? t("Connecting")
    : !tracking ? t("Standby")
    : tracking.manual_pause ? t("Paused manually") : tracking.is_paused ? t("Paused (AFK)") : t("Tracking");
  return (
    <section className="tracking-bar" aria-label={t("Live tracking")}>
      <div className="tracking-indicator" data-state={state}>
        <span className="indicator" aria-hidden="true" />
        {label}
      </div>
      <span className="tracking-title">
        {error ? t("Tracking status unavailable") : tracking?.title ?? t("No game detected")}
      </span>
      <time className="tracking-time" dateTime={`PT${tracking?.session_seconds ?? 0}S`}>
        {tracking && !error ? sessionTime(tracking.session_seconds) : "—"}
      </time>
    </section>
  );
}
