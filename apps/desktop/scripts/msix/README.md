# OpenPlayer for Microsoft Store

Use x64 Windows, PowerShell 7, the [desktop build prerequisites](../../../../docs/windows-gpui.md) and the Windows SDK with MakeAppx and MakePri. Run these commands from the repository root. Use `-SdkBin` to select a particular SDK's `x64` tools directory.

## Local install and update rehearsal

```powershell
rtk proxy pwsh -NoProfile -File apps/desktop/scripts/restore-windows-mpv.ps1
rtk proxy pwsh -NoProfile -File apps/desktop/scripts/msix/build.ps1 -PackageVersion 4.4.0.1
rtk proxy pwsh -NoProfile -File apps/desktop/scripts/msix/build.ps1 -SkipBuild -PackageVersion 4.4.0.3
rtk cargo build --locked -p openplayer-desktop --example package-profile
```

Both packages go to `target/release/bundle/msix/test` under the independent identity `OpenPlayer.Development`. The first three fields must match the workspace and player. Incrementing the last field with `-SkipBuild` exercises Windows package replacement using the same executable. For a real code change, rebuild the second version without `-SkipBuild`.

Use a clean, isolated Windows 11 machine with FFmpeg on PATH. Microsoft's [unsigned development package procedure](https://learn.microsoft.com/en-us/windows/msix/package/unsigned-package) requires an elevated PowerShell session for these executable packages. The build script never installs a certificate, app or update. Run the rehearsal separately in an elevated PowerShell 7 session.

```powershell
rtk proxy pwsh -NoProfile -File apps/desktop/scripts/msix/test-upgrade.ps1 -First 4.4.0.1 -Second 4.4.0.3
```

The rehearsal refuses an existing development package or profile. It checks both manifests for the test identity and absence of associations before installation. Both versions launch the preview worker and play the same generated 27-second silent MP4 using a separate `msix44` profile. The script verifies history and settings across the update, then checks that playback resumed and the player exited normally.

On success the script removes the development package it installed and its generated clip. A failed run leaves the package, profile and clip available for inspection. Check Start menu activation, MCP integration and coexistence with the direct installation separately.

## Store candidate

Copy the [reserved identity and publisher fields](https://learn.microsoft.com/en-us/windows/msix/desktop/desktop-to-uwp-manual-conversion) from Partner Center. Supply them as PowerShell variables.

```powershell
rtk proxy pwsh -NoProfile -File apps/desktop/scripts/msix/build.ps1 -Channel Store `
    -IdentityName $identityName -Publisher $publisher `
    -PublisherDisplayName $publisherDisplayName -DisplayName $displayName `
    -ChineseDisplayName $chineseDisplayName
```

Use the reserved English name as the default. The optional `-ChineseDisplayName` adds the second reserved name for Simplified Chinese. MakePri indexes both [localized manifest strings](https://learn.microsoft.com/en-us/windows/uwp/app-resources/localize-strings-ui-manifest) and the build checks that both are present.

The build uses [PackageFamilyNameFromId](https://learn.microsoft.com/en-us/windows/win32/api/appmodel/nf-appmodel-packagefamilynamefromid) to verify the package name and publisher against the [desktop channel](../../native/src/distribution.rs) before compiling. Keep the publisher details in local variables. Store builds reject the unsigned test identity and reserve [revision zero](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/package-version-numbering?pivots=store-installer-msix) for the Store. Pass `-SkipBuild` to package a prebuilt x64 release of the same version. The output in `target/release/bundle/msix/store` awaits Store submission and signing. Verify delivery and updates separately through a private Store audience.

MakeAppx performs local package checks. Reserve full [Windows App Certification Kit tests](https://learn.microsoft.com/en-us/windows/uwp/debug-test-perf/windows-app-certification-kit) for an isolated Windows environment where the kit can deploy the app.

Both channels use the pinned libmpv, native desktop player and MCP bridge. The player executable also runs the isolated media workers. MakePri indexes icon variants from the desktop logo, then MakeAppx packs and extracts the MSIX for a SHA-256 comparison against every staged file. Each build also refreshes the `.msix.sha256` file beside the verified archive, including rebuilds with the same package version.

The Store manifest declares the media catalog, `.opplugin` and `openplayer:`. Windows manages these registrations and users choose their defaults. The EXE installer's registry writes and Explorer COM handlers are excluded. Do not ship the NSIS installer or the GitHub updater as additional package executables.

## Test settings transfer

Keep a direct install and the development app on separate test profiles. Under **Settings → Storage & cache → Transfer settings**, export to a new JSON filename. On the receiving side choose Import, cancel once and check the profile has not changed. Import again, apply and reopen the app. Check the language, built-in theme, accent, opacity and common shortcuts. Private playback, history, folders, plugin actions, permissions and service credentials stay local. [Portable settings](../../native/src/player/controller/ui/transfer.rs) use a size-limited schema and reject conflicts with retained shortcuts.

The [nine-language review kit](../../../../docs/store/windows/README.md) includes separate copy, screenshots, artwork, privacy draft and reviewer notes. Keep the development identity out of Partner Center.
