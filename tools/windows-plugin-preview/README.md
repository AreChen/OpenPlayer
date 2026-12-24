# Windows plugin package preview

OpenPlayer registers `.opplugin` as a document type for the current Windows user. Double-clicking a package sends its path to the desktop app when OpenPlayer owns the association. The explicit **Preview and install with OpenPlayer** command also works when another application is the default. On Windows 11 the command can appear under **Show more options**.

Open File Explorer's preview pane with **Alt+P** and select a package to read its name, version, identifier, description, author, minimum host version, runtime and declared permissions. The pane shows claims from the file. OpenPlayer performs the full package checks before installation. Explorer settings, download origin and Windows policy can restrict preview availability.

## Implementation

The [NSIS registration](../../apps/desktop/scripts/openplayer-plugin-shell.nsh) follows Microsoft's [preview handler registration guide](https://learn.microsoft.com/en-us/windows/win32/shell/how-to-register-a-preview-handler) and keeps the default [low-integrity Prevhost isolation](https://learn.microsoft.com/en-us/windows/win32/shell/preview-handlers). Full and lightweight installers deploy the same x64 handler. A hash in the DLL filename lets a new version register while the previous version is still in use. Setup retries removing stale DLLs on later runs.

The extension accepts a read-only stream. The OpenPlayer packager writes `plugin.opplugin.json` as the first ZIP entry. Preview reads at most 128 KiB of input and accepts at most 64 KiB of manifest data. Packages with a different entry order, unsupported compression or malformed metadata can be unavailable in Explorer. The handler renders plain text with a native Windows control. It does not start the player, load plugin code, extract files, access the network or make a trust decision.

## Verify on Windows

From the repository root, run the isolated tests with Rust and NSIS installed.

```powershell
cargo test --locked --release --manifest-path tools/windows-plugin-preview/Cargo.toml --target-dir target/windows-plugin-preview
./apps/desktop/scripts/test-windows-plugin-shell.ps1
```

The Rust tests instantiate the COM class directly with a hidden parent window. To exercise a locally packaged plugin, set `OPENPLAYER_PLUGIN_PREVIEW_TEST` to its path for the test process. The NSIS fixture uses disposable files and a separate registry namespace. It covers file associations, commands, upgrades with a locked DLL, third-party defaults and uninstall cleanup without registering a real shell handler.
