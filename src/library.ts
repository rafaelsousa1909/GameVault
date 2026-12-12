import { open } from "@tauri-apps/plugin-dialog";
import { currentTranslator } from "./i18n";

export const gameStatuses = ["Playing", "Completed", "Backlog", "Dropped"] as const;
export type GameStatus = (typeof gameStatuses)[number];

export type Game = {
  unlocked_achievements: number;
  total_achievements: number;
  id: number;
  title: string;
  exe_path: string | null;
  cover_path: string | null;
  banner_path: string | null;
  status: string;
  total_seconds: number;
  steam_app_id: number | null;
  metadata_source?: string | null;
  achievements_checked?: boolean;
  rom_path: string | null;
  next_rank: number | null;
  steam_prior: number | null;
  sync_at: string | null;
  xbox_linked: boolean;
  sync_issue: string | null;
  description: string | null;
  genres: string[];
  developer: string | null;
  release_date: string | null;
};

export type CatalogSource = "Steam" | "GOG" | "RAWG" | "Wiki";

export type CatalogCandidate = {
  id: string;
  source: CatalogSource;
  source_id: string;
  title: string;
  release_year: number | null;
  release_date: string | null;
  developer: string | null;
  description: string | null;
  genres: string[];
  platforms: string[];
  cover_url: string | null;
  banner_url: string | null;
  thumbnail_url: string | null;
  steam_app_id: number | null;
};

export type TrackingStatus = {
  game_id: number;
  title: string;
  session_seconds: number;
  is_paused: boolean;
  manual_pause: boolean;
};

export type GameSession = {
  id: number;
  started_at: string;
  ended_at: string | null;
  duration_seconds: number;
};

export type SteamMatch = {
  steam_app_id: number;
  title: string;
  tiny_image: string | null;
  release_year?: number;
};

export type SteamInstall = {
  steam_app_id: number;
  title: string;
  install_dir: string;
  exe_path: string | null;
};

export function playtime(seconds: number) {
  const safe = Math.max(0, seconds);
  if (safe < 3600) {
    return `${Math.floor(safe / 60)} min`;
  }
  const hours = (safe / 3600).toFixed(1);
  return currentTranslator()("{hours} hours", { hours });
}

export function sessionTime(seconds: number) {
  const safe = Math.max(0, Math.floor(seconds));
  return `${Math.floor(safe / 3600)}h ${Math.floor((safe % 3600) / 60)}m ${String(safe % 60).padStart(2, "0")}s`;
}

export function errorText(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

export function chooseExecutable(defaultPath?: string) {
  const t = currentTranslator();
  return open({
    title: t("Choose a game executable"),
    filters: [{ name: t("Windows executable"), extensions: ["exe"] }],
    multiple: false,
    directory: false,
    defaultPath,
  });
}

export function chooseCoverImage() {
  const t = currentTranslator();
  return open({
    title: t("Choose a cover image"),
    filters: [{ name: t("Image files"), extensions: ["jpg", "jpeg", "png", "webp"] }],
    multiple: false,
    directory: false,
  });
}
