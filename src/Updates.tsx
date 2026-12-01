import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { useEffect, useRef, useState } from "react";
import { useI18n } from "./i18n";

export function useUpdates() {
  const [update, setUpdate] = useState<Update | null>(null);
  const [checking, setChecking] = useState(false);
  const [result, setResult] = useState<"current" | "error" | null>(null);
  const [progress, setProgress] = useState<number | null>(null);
  const [installing, setInstalling] = useState(false);
  const [hidden, setHidden] = useState(false);
  const current = useRef<Update | null>(null);
  const inFlight = useRef(false);
  const alive = useRef(true);

  async function checkForUpdates(manual = false) {
    if (inFlight.current) return;
    inFlight.current = true;
    if (manual) setChecking(true);
    setResult(null);
    try {
      const next = await check({ timeout: 15000 });
      if (!alive.current) { await next?.close(); return; }
      if (current.current && current.current !== next) await current.current.close().catch(() => undefined);
      current.current = next;
      setUpdate(next);
      setHidden(false);
      if (manual && !next) setResult("current");
    } catch {
      if (manual && alive.current) setResult("error");
    } finally {
      inFlight.current = false;
      if (alive.current) setChecking(false);
    }
  }

  useEffect(() => {
    alive.current = true;
    void checkForUpdates();
    return () => {
      alive.current = false;
      void current.current?.close().catch(() => undefined);
    };
  }, []);

  async function install() {
    if (!update || installing) return;
    setInstalling(true);
    setResult(null);
    let downloaded = 0;
    let total = 0;
    try {
      setProgress(0);
      await update.download((event) => {
        if (event.event === "Started") total = event.data.contentLength ?? 0;
        if (event.event === "Progress") downloaded += event.data.chunkLength;
        if (event.event === "Finished") setProgress(100);
        else if (total) setProgress(Math.min(99, Math.round(downloaded / total * 100)));
      });
      await invoke("flush_for_update");
      await update.install();
      await relaunch();
    } catch {
      setResult("error");
      setInstalling(false);
    }
  }

  return { update, checking, result, progress, installing, hidden, setHidden, checkForUpdates, install };
}

export type UpdatesState = ReturnType<typeof useUpdates>;

export function UpdateBanner({ state }: { state: UpdatesState }) {
  const { t } = useI18n();
  if (!state.update || state.hidden) return null;
  return (
    <section className="update-banner" aria-label={t("Update available")}>
      <div>
        <strong>{t("Version {version} is available", { version: state.update.version })}</strong>
        {state.update.body && <p className="update-notes selectable">{state.update.body}</p>}
        {state.installing && <progress max={100} value={state.progress ?? undefined} aria-label={t("Update download progress")} />}
        {state.result === "error" && <p className="error" role="alert">{t("The update could not be completed. Try again.")}</p>}
      </div>
      <div className="update-actions">
        <button type="button" disabled={state.installing} onClick={() => state.setHidden(true)}>{t("Later")}</button>
        <button className="primary" type="button" disabled={state.installing} onClick={() => void state.install()}>
          {state.installing ? t("Updating…") : t("Update & Restart")}
        </button>
      </div>
    </section>
  );
}

export function UpdateSettings({ state }: { state: UpdatesState }) {
  const { t } = useI18n();
  const [version, setVersion] = useState("");
  useEffect(() => { void getVersion().then(setVersion).catch(() => undefined); }, []);
  return (
    <section className="settings-section">
      <h3>{t("About / Updates")}</h3>
      {version && <p className="muted">{t("Current version")} v{version}</p>}
      <div><button type="button" disabled={state.checking || state.installing}
        onClick={() => void state.checkForUpdates(true)}>{state.checking ? t("Checking…") : t("Check for updates")}</button></div>
      {state.result === "current" && <p className="muted" role="status">{t("GameVault is up to date.")}</p>}
      {state.result === "error" && <p className="error" role="alert">{t("The update could not be completed. Try again.")}</p>}
      {state.update && <button type="button" onClick={() => state.setHidden(false)}>{t("Show available update")}</button>}
    </section>
  );
}
