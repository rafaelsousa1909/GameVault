import { invoke } from "@tauri-apps/api/core";
import themePresets from "./theme-presets.json";

export { themePresets };

export type ThemePreset = keyof typeof themePresets;
export type ThemeSettings = {
  preset: ThemePreset;
  accent_primary: string | null;
  accent_secondary: string | null;
  bg_base: string | null;
  glow_enabled: boolean;
};

export function presetTheme(preset: ThemePreset, glowEnabled = true): ThemeSettings {
  return { preset, accent_primary: null, accent_secondary: null, bg_base: null, glow_enabled: glowEnabled };
}

export function loadTheme() {
  return invoke<ThemeSettings>("get_theme_preferences").catch(() => presetTheme("obsidian"));
}

function luminance(hex: string) {
  const channel = (offset: number) => {
    const value = Number.parseInt(hex.slice(offset, offset + 2), 16) / 255;
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
}

export function applyTheme(theme: ThemeSettings) {
  const preset = themePresets[theme.preset] ?? themePresets.obsidian;
  const base = theme.bg_base ?? preset.bg_base;
  const primary = theme.accent_primary ?? preset.accent_primary;
  const secondary = theme.accent_secondary ?? preset.accent_secondary;
  const light = luminance(base) > 0.23;
  const surfaceTint = light ? "#FFFFFF" : "#BDC8F0";
  const shaded = (percentage: number) => `color-mix(in srgb, ${base}, ${surfaceTint} ${percentage}%)`;
  const values = {
    "--bg-base": base,
    "--bg-surface": theme.bg_base ? shaded(6) : preset.surface,
    "--bg-elevated": theme.bg_base ? shaded(12) : preset.elevated,
    "--border-subtle": theme.bg_base
      ? `color-mix(in srgb, ${base}, ${light ? "#111622" : "#DCE4FF"} 22%)`
      : preset.border,
    "--text-primary": light ? "#141622" : "#EEEFF7",
    "--text-muted": light ? "#3B4052" : "#A7AEC4",
    "--accent-primary": primary,
    "--accent-secondary": secondary,
    "--text-on-accent": luminance(primary) > 0.179 ? "#111320" : "#FFFFFF",
    "--tone-success": light ? "#096241" : "#A2EAC9",
    "--tone-warning": light ? "#7F4800" : "#F2CE91",
    "--tone-danger": light ? "#9A273C" : "#FFB7C4",
    "--glow-opacity": theme.glow_enabled ? "24%" : "0%",
    "--glass-opacity": theme.glow_enabled ? "90%" : "100%",
    "--glass-blur": theme.glow_enabled ? "14px" : "0px",
  };
  const root = document.documentElement;
  root.dataset.theme = theme.preset;
  root.style.colorScheme = light ? "light" : "dark";
  for (const [property, value] of Object.entries(values)) {
    root.style.setProperty(property, value);
  }
}
