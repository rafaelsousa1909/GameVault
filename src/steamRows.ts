type Row = { title: string; selected: boolean; exe_path: string | null; steam_app_id: number };

export async function importSteamRows<T extends Row>(rows: T[], add: (game: T) => Promise<unknown>) {
  const saved = new Set<number>();
  const failures: string[] = [];
  for (const game of rows) {
    if (!game.selected || !game.exe_path) continue;
    try {
      await add(game);
      saved.add(game.steam_app_id);
    } catch (reason) {
      failures.push(`${game.title} — ${reason instanceof Error ? reason.message : String(reason)}`);
    }
  }
  return { saved, failures, remaining: rows.filter(game => !saved.has(game.steam_app_id)) };
}
