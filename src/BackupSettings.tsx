import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useState } from "react";
import { useI18n, type TranslationKey } from "./i18n";
import { errorText } from "./library";

function backupFilename() {
  const date = new Date();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `GameVault_Backup_${date.getFullYear()}-${month}-${day}.zip`;
}

export function BackupSettings() {
  const { t, errorMessage } = useI18n();
  const [busy, setBusy] = useState(false);
  const [source, setSource] = useState<string | null>(null);
  const [notice, setNotice] = useState<TranslationKey | null>(null);
  const [error, setError] = useState("");
  const filters = [{ name: t("ZIP backup"), extensions: ["zip"] }];

  async function run(task: () => Promise<void>) {
    setBusy(true);
    setError("");
    setNotice(null);
    try { await task(); }
    catch (reason) { setError(errorText(reason)); }
    finally { setBusy(false); }
  }

  function exportBackup() {
    return run(async () => {
      const destPath = await save({ title: t("Export Backup"), defaultPath: backupFilename(), filters });
      if (destPath) {
        await invoke("export_backup", { destPath });
        setNotice("Backup exported.");
      }
    });
  }

  function selectBackup() {
    return run(async () => {
      setSource(await open({ title: t("Restore Backup"), filters, multiple: false }));
    });
  }

  function restoreBackup(zipPath: string) {
    return run(async () => {
      setNotice("Validating backup and restarting GameVault…");
      await invoke("import_backup", { zipPath });
    });
  }

  return (
    <section className="settings-section general-section" aria-labelledby="backup-heading">
      <h3 id="backup-heading">{t("Backup")}</h3>
      <p>{t("Enter Steam and RAWG keys again after restoring a new backup.")}</p>
      <div className="integration-actions">
        <button type="button" disabled={busy || source !== null} onClick={() => void exportBackup()}>{t("Export Backup")}</button>
        <button type="button" disabled={busy || source !== null} onClick={() => void selectBackup()}>{t("Restore Backup")}</button>
      </div>
      {source && <div className="backup-confirm">
        <p>{t("Restoring replaces this library and restarts GameVault. A .bak copy of the current database is kept.")}</p>
        <small className="selectable">{source}</small>
        <div className="integration-actions">
          <button type="button" disabled={busy} onClick={() => { setSource(null); setNotice(null); }}>{t("Cancel")}</button>
          <button type="button" className="danger" disabled={busy} onClick={() => void restoreBackup(source)}>{t("Confirm restore")}</button>
        </div>
      </div>}
      {notice && !error && <p className="muted" role="status">{t(notice)}</p>}
      {error && <p className="error" title={error} role="alert">{errorMessage(error)}</p>}
    </section>
  );
}
