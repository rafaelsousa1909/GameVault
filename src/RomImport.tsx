import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useState } from "react";
import { useI18n } from "./i18n";
import { chooseExecutable, errorText } from "./library";

const emulators = ["PCSX2", "RPCS3", "Dolphin", "Ryujinx"] as const;
type Emulator = (typeof emulators)[number];

export function RomImport({ locked, onBusy, onImported }: {
  locked: boolean;
  onBusy: (busy: boolean) => void;
  onImported: (count: number) => void;
}) {
  const { t, errorMessage } = useI18n();
  const [emulator, setEmulator] = useState<Emulator>("PCSX2");
  const [executable, setExecutable] = useState("");
  const [folder, setFolder] = useState("");
  const [importing, setImporting] = useState(false);
  const [preview, setPreview] = useState<[string,string][] | null>(null);
  const [selected, setSelected] = useState<string[]>([]);
  const [empty, setEmpty] = useState(false);
  const [error, setError] = useState("");

  async function run(task: () => Promise<void>) {
    onBusy(true);
    setError("");
    setEmpty(false);
    try { await task(); }
    catch (reason) { setError(errorText(reason)); }
    finally { onBusy(false); }
  }

  function pick(kind: "executable" | "folder") {
    return run(async () => {
      const path = kind === "executable"
        ? await chooseExecutable(executable || undefined)
        : await open({ title: t("Select a ROM folder"), directory: true, multiple: false, defaultPath: folder || undefined });
      if (path) { setPreview(null); (kind === "executable" ? setExecutable : setFolder)(path); }
    });
  }

  function importRoms() {
    return run(async () => {
      setImporting(true);
      try {
        if (!preview) {
          const rows = await invoke<[string,string][]>("scan_roms", { emulator, executable, folder });
          setPreview(rows);
          setSelected(rows.map(([,path]) => path));
          setEmpty(!rows.length);
          return;
        }
        const count = await invoke<number>("import_roms", { emulator, executable, folder, selected });
        if (count > 0) onImported(count);
        else setEmpty(true);
      } finally { setImporting(false); }
    });
  }

  return (
    <form className="dialog-form" onSubmit={(event) => {
      event.preventDefault();
      if (!locked && executable && folder) void importRoms();
    }}>
      <label className="field">
        <span>{t("Emulator preset")}</span>
        <select value={emulator} disabled={locked} onChange={(event) => {
          setEmulator(event.target.value as Emulator);
          setPreview(null);
          setExecutable("");
          setEmpty(false);
        }}>
          {emulators.map((value) => <option key={value}>{value}</option>)}
        </select>
      </label>
      <div className="field">
        <label htmlFor="emulator-path">{t("Emulator executable")}</label>
        <div className="file-control">
          <input id="emulator-path" value={executable} readOnly placeholder={t("No file selected")} title={executable} />
          <button type="button" disabled={locked} onClick={() => void pick("executable")}>{t("Browse")}</button>
        </div>
      </div>
      <div className="field">
        <label htmlFor="rom-folder">{t("ROM folder")}</label>
        <div className="file-control">
          <input id="rom-folder" value={folder} readOnly placeholder={t("No folder selected")} title={folder} />
          <button type="button" disabled={locked} onClick={() => void pick("folder")}>{t("Browse")}</button>
        </div>
      </div>
      {preview && <ul className="steam-list rom-preview">{preview.map(([title,path]) => <li key={path}>
        <label><input type="checkbox" checked={selected.includes(path)} disabled={locked}
          onChange={event => setSelected(event.target.checked ? [...selected,path] : selected.filter(item => item !== path))} />
          <span>{title}<small className="selectable">{path}</small></span></label>
      </li>)}</ul>}
      {empty && <p className="muted" role="status">{t("No new ROMs were found for this emulator.")}</p>}
      {error && <p className="error" title={error} role="alert">{errorMessage(error)}</p>}
      <footer className="dialog-actions">
        <button className="primary" disabled={locked || !executable || !folder || (preview !== null && !selected.length)}>
          {importing ? t("Importing…") : preview ? t("Import selected ROMs") : t("Scan ROM folder")}
        </button>
      </footer>
    </form>
  );
}
