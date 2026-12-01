import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { App } from "./App";
import { Toast } from "./Toast";
import { applyTheme, loadTheme } from "./theme";
import { initializeLanguage } from "./i18n";
import "./styles.css";

const isToast = window.location.hash === "#/toast";
const root = createRoot(document.getElementById("root")!);
if (isToast) {
  document.documentElement.classList.add("toast-window");
  void initializeLanguage().then(() => root.render(<Toast />));
} else {
  const onboarding = invoke<boolean>("get_onboarding_required").catch(() => false);
  void Promise.all([loadTheme(), initializeLanguage(), onboarding]).then(([theme, , firstRun]) => {
    applyTheme(theme);
    root.render(<App initialTheme={theme} firstRun={firstRun} />);
  });
}
