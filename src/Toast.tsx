import { useI18n } from "./i18n";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { AchievementIcon } from "./GameAchievements";
import { applyTheme, type ThemeSettings } from "./theme";

type ToastData = {
  serial: number;
  game_title: string;
  title: string;
  icon_path: string | null;
  localize_title: boolean;
  theme: ThemeSettings;
};

export function Toast() {
  const { t, text } = useI18n();
  const [toast, setToast] = useState<ToastData | null>(null);
  useEffect(() => {
    let active = true;
    void invoke<ToastData | null>("get_toast").then((data) => {
      if (active && data) {
        applyTheme(data.theme);
        setToast(data);
      }
    }).catch(() => undefined);
    return () => { active = false; };
  }, []);
  useEffect(() => {
    if (toast) void invoke("toast_ready", { serial: toast.serial }).catch(() => undefined);
  }, [toast]);
  useEffect(() => {
    let active = true;
    const subscription = listen<ThemeSettings>("theme-preferences-changed", ({ payload }) => {
      if (active) applyTheme(payload);
    });
    void subscription.catch(() => undefined);
    return () => {
      active = false;
      void subscription.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, []);

  if (!toast) return null;
  return (
    <main className="achievement-toast" aria-label={t("Achievement unlocked")}>
      <div className="toast-icon-ring">
        <AchievementIcon path={toast.icon_path} />
      </div>
      <div className="toast-copy">
        <p className="toast-label">
          <svg className="toast-trophy" width="12" height="12" viewBox="0 0 24 24" aria-hidden="true">
            <path
              fill="currentColor"
              d="M6 3h12v3h3v3a5 5 0 0 1-4.3 4.95A6.01 6.01 0 0 1 13 16.92V19h4v2H7v-2h4v-2.08a6.01 6.01 0 0 1-3.7-2.97A5 5 0 0 1 3 9V6h3V3Zm-1 5v1a3 3 0 0 0 2.09 2.86A6 6 0 0 1 7 11V8H5Zm14 0h-2v3c0 .3-.03.58-.09.86A3 3 0 0 0 19 9V8Z"
            />
          </svg>
          <span>{t("Achievement Unlocked")}</span>
        </p>
        <strong>{toast.localize_title ? text(toast.title) : toast.title}</strong>
        <span className="toast-game">{toast.game_title}</span>
      </div>
    </main>
  );
}
