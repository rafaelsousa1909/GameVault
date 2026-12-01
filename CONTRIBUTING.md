# Contributing to GameVault

Report bugs or propose features in [GitHub Issues](https://github.com/rafaelsousa1909/gamevault/issues). Include Windows and GameVault versions and a concise reproduction. Remove credentials, account identifiers, and personal file paths from any examples.

## Development

Follow [Build from Source](README.md#build-from-source). Keep changes focused, reuse existing Tauri commands where practical, and include English and European Portuguese UI strings for new interface text. Add migration coverage for database changes and preserve compatibility with existing libraries.

Before opening a pull request, run:

```powershell
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo check --locked --manifest-path src-tauri/Cargo.toml
cargo test --locked --manifest-path src-tauri/Cargo.toml
pnpm build
```

Use fixture data when testing. Keep dependency caches, build output, databases, backups, and logs out of commits. Explain what you changed and how you verified it in the pull request.

## Releases

Update the application version in `package.json`, `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, and `src-tauri/tauri.conf.json` together. Push the matching `vX.Y.Z` tag to let GitHub Actions build and attach the Windows installer and standalone executable.
