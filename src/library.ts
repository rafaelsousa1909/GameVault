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
  description: string | null;
  genres: string[];
  developer: string | null;
  release_date: string | null;
};

export type TrackingStatus = {
  game_id: number;
  title: string;
  session_seconds: number;
  is_paused: boolean;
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
  return `${Math.floor(seconds / 3600)}h ${Math.floor((seconds % 3600) / 60)}m`;
}

export function sessionTime(seconds: number) {
  return `${playtime(seconds)} ${String(seconds % 60).padStart(2, "0")}s`;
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
