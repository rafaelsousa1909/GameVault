import { useI18n } from "./i18n";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useState } from "react";
import { errorText } from "./library";

const controls = [
  ["Minimize", "minimize", "M2 6.5h8"],
  ["Maximize or restore", "toggleMaximize", "M2.5 2.5h7v7h-7z"],
  ["Close", "close", "m2.5 2.5 7 7m0-7-7 7"],
] as const;

export function WindowControls() {
  const { t, errorMessage } = useI18n();
  const [error, setError] = useState("");
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    const window = getCurrentWindow();
    let active = true;
    let revision = 0;
    async function syncMaximized() {
      const request = ++revision;
      try {
        const value = await window.isMaximized();
        if (active && request === revision) setMaximized(value);
      } catch {
        // The caption controls still work if the window state can't be read.
      }
    }

    const subscription = window.onResized(syncMaximized);
    void subscription.then(syncMaximized, syncMaximized);
    return () => {
      active = false;
      void subscription.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, []);

  async function act(action: (typeof controls)[number][1]) {
    setError("");
    try {
      await getCurrentWindow()[action]();
    } catch (reason) {
      setError(errorText(reason));
    }
  }

  return (
    <div className="window-controls" data-maximized={maximized} role="group" aria-label={t("Window controls")}>
      {controls.map(([label, action, path]) => (
        <button type="button" key={action} data-action={action} aria-label={t(label)} title={t(label)}
          onClick={() => void act(action)}>
          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
            <path d={path} fill="none" stroke="currentColor" />
          </svg>
        </button>
      ))}
      {error && <span className="window-control-error error" role="alert" title={error}>{errorMessage(error)}</span>}
    </div>
  );
}
