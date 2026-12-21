import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { useI18n, type TranslationKey } from "./i18n";
import { errorText } from "./library";

interface GoogleDriveStatus {
  client_id: string;
  has_client_secret: boolean;
  connected: boolean;
  account_email: string | null;
  auto_backup: boolean;
  last_backup_at: string | null;
  remote_modified_at: string | null;
  remote_size_bytes: number | null;
}

function backupFilename() {
  const date = new Date();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `GameVault_Backup_${date.getFullYear()}-${month}-${day}.zip`;
}

function formatBytes(bytes: number | null): string {
  if (!bytes || bytes <= 0) return "";
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatDateTime(iso: string | null, locale: string): string {
  if (!iso) return "";
  const parsed = new Date(iso);
  if (Number.isNaN(parsed.getTime())) return iso;
  return parsed.toLocaleString(locale);
}

export function BackupSettings() {
  const { t, errorMessage, locale } = useI18n();
  const [busy, setBusy] = useState(false);
  const [source, setSource] = useState<string | null>(null);
  const [notice, setNotice] = useState<TranslationKey | null>(null);
  const [error, setError] = useState("");
  const filters = [{ name: t("ZIP backup"), extensions: ["zip"] }];

  const [drive, setDrive] = useState<GoogleDriveStatus | null>(null);
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [autoBackup, setAutoBackup] = useState(false);
  const [confirmDriveRestore, setConfirmDriveRestore] = useState(false);
  const [driveBusy, setDriveBusy] = useState(false);
  const [driveNotice, setDriveNotice] = useState<TranslationKey | null>(null);
  const [driveError, setDriveError] = useState("");

  useEffect(() => {
    let active = true;
    async function load(checkRemote: boolean) {
      try {
        const status = await invoke<GoogleDriveStatus>("get_gdrive_status", { checkRemote });
        if (!active) return;
        setDrive(status);
        setClientId(status.client_id);
        setAutoBackup(status.auto_backup);
      } catch {
        // Ignore initial load error
      }
    }
    void load(true);
    const unlistenPromise = listen("gdrive-status-changed", () => {
      void load(false);
    });
    return () => {
      active = false;
      void unlistenPromise.then((fn) => fn());
    };
  }, []);

  async function run(task: () => Promise<void>) {
    setBusy(true);
    setError("");
    setNotice(null);
    try { await task(); }
    catch (reason) { setError(errorText(reason)); }
    finally { setBusy(false); }
  }

  async function runDrive(task: () => Promise<void>) {
    setDriveBusy(true);
    setDriveError("");
    setDriveNotice(null);
    try { await task(); }
    catch (reason) { setDriveError(errorText(reason)); }
    finally { setDriveBusy(false); }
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

  function saveDriveConfig(nextAuto = autoBackup) {
    return runDrive(async () => {
      const status = await invoke<GoogleDriveStatus>("save_gdrive_config", {
        clientId,
        clientSecret: clientSecret.trim() ? clientSecret.trim() : null,
        autoBackup: nextAuto,
      });
      setDrive(status);
      setClientSecret("");
      setAutoBackup(status.auto_backup);
      setDriveNotice("Google Drive credentials saved.");
    });
  }

  function connectDrive() {
    return runDrive(async () => {
      if (clientId.trim() !== (drive?.client_id ?? "") || clientSecret.trim()) {
        await invoke("save_gdrive_config", {
          clientId,
          clientSecret: clientSecret.trim() ? clientSecret.trim() : null,
          autoBackup,
        });
        setClientSecret("");
      }
      const status = await invoke<GoogleDriveStatus>("connect_gdrive");
      setDrive(status);
      setDriveNotice("Connected to Google Drive.");
    });
  }

  function disconnectDrive() {
    return runDrive(async () => {
      const status = await invoke<GoogleDriveStatus>("disconnect_gdrive");
      setDrive(status);
      setConfirmDriveRestore(false);
      setDriveNotice("Disconnected from Google Drive.");
    });
  }

  function backupToDrive() {
    return runDrive(async () => {
      const status = await invoke<GoogleDriveStatus>("gdrive_backup_now");
      setDrive(status);
      setDriveNotice("Backup uploaded to Google Drive.");
    });
  }

  function restoreFromDrive() {
    return runDrive(async () => {
      setDriveNotice("Downloading backup from Google Drive and restarting GameVault…");
      await invoke("gdrive_restore_backup");
    });
  }

  const lastTimestamp = drive?.remote_modified_at || drive?.last_backup_at || null;
  const sizeLabel = formatBytes(drive?.remote_size_bytes ?? null);

  return (
    <>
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

      <section className="settings-section general-section" aria-labelledby="gdrive-heading">
        <h3 id="gdrive-heading">{t("Google Drive Cloud Backup")}</h3>
        <p>{t("Save and restore your GameVault database directly in your Google Drive account.")}</p>

        <div className="settings-fields">
          <label>
            <span>{t("Google OAuth Client ID")}</span>
            <input
              type="text"
              value={clientId}
              disabled={driveBusy}
              placeholder="1234567890-xxxx.apps.googleusercontent.com"
              onChange={(event) => setClientId(event.target.value)}
            />
          </label>
          <label>
            <span>{t("Google OAuth Client Secret")}</span>
            <input
              type="password"
              value={clientSecret}
              disabled={driveBusy}
              placeholder={drive?.has_client_secret ? t("Leave blank to keep saved secret") : "GOCSPX-..."}
              onChange={(event) => setClientSecret(event.target.value)}
            />
          </label>
        </div>

        <div className="integration-actions">
          <button
            type="button"
            disabled={driveBusy}
            onClick={() => void invoke("open_gdrive_console_page")}
          >
            {t("Open Google Cloud Console")}
          </button>
          <button type="button" disabled={driveBusy} onClick={() => void saveDriveConfig()}>
            {t("Save credentials")}
          </button>
          {drive?.connected ? (
            <button type="button" disabled={driveBusy} onClick={() => void disconnectDrive()}>
              {t("Disconnect")}
            </button>
          ) : (
            <button
              type="button"
              className="primary"
              disabled={driveBusy || !clientId.trim()}
              onClick={() => void connectDrive()}
            >
              {t("Connect Google Drive")}
            </button>
          )}
        </div>

        {drive?.connected && (
          <>
            <p className="muted">
              {t("Connected as")}: <strong>{drive.account_email ?? "Google Drive"}</strong>
            </p>
            <label className="checkbox-row">
              <input
                type="checkbox"
                checked={autoBackup}
                disabled={driveBusy}
                onChange={(event) => {
                  const next = event.target.checked;
                  setAutoBackup(next);
                  void saveDriveConfig(next);
                }}
              />
              <span>{t("Auto-backup after game sessions")}</span>
            </label>
            <p className="muted">
              {lastTimestamp
                ? `${t("Last backup")}: ${formatDateTime(lastTimestamp, locale)}${sizeLabel ? ` (${sizeLabel})` : ""}`
                : t("No cloud backup uploaded yet.")}
            </p>
            <div className="integration-actions">
              <button
                type="button"
                className="primary"
                disabled={driveBusy || confirmDriveRestore}
                onClick={() => void backupToDrive()}
              >
                {t("Backup to Drive now")}
              </button>
              <button
                type="button"
                disabled={driveBusy || confirmDriveRestore}
                onClick={() => setConfirmDriveRestore(true)}
              >
                {t("Restore from Drive")}
              </button>
            </div>
            {confirmDriveRestore && (
              <div className="backup-confirm">
                <p>{t("Restoring from Google Drive replaces this library and restarts GameVault. A .bak copy of the current database is kept.")}</p>
                <div className="integration-actions">
                  <button
                    type="button"
                    disabled={driveBusy}
                    onClick={() => { setConfirmDriveRestore(false); setDriveNotice(null); }}
                  >
                    {t("Cancel")}
                  </button>
                  <button
                    type="button"
                    className="danger"
                    disabled={driveBusy}
                    onClick={() => void restoreFromDrive()}
                  >
                    {t("Confirm restore")}
                  </button>
                </div>
              </div>
            )}
          </>
        )}

        {driveNotice && !driveError && <p className="muted" role="status">{t(driveNotice)}</p>}
        {driveError && <p className="error" title={driveError} role="alert">{errorMessage(driveError)}</p>}
      </section>
    </>
  );
}
