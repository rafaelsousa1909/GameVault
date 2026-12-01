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
      <AchievementIcon path={toast.icon_path} />
      <div className="toast-copy">
        <p className="toast-label">{t("Achievement Unlocked")}</p>
        <strong>{toast.localize_title ? text(toast.title) : toast.title}</strong>
        <span>{toast.game_title}</span>
      </div>
    </main>
  );
}
