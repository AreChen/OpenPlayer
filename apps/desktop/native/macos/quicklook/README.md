# Optional macOS MKV thumbnails

This is a separate, opt-in **Developer ID** build for Apple Silicon.
The default app, DMG and update scripts do not load or register this provider.
It supplies thumbnails only, not Space previews or a default application.
Never run the staging script on an installed application.

## Build and verify

The DMG builder accepts `OPENPLAYER_QUICKLOOK=check` to compile the provider
without embedding it. Use `OPENPLAYER_QUICKLOOK=embed` only for the signed
opt-in build with distribution enabled. Missing signing credentials stop the
build. Leaving the variable unset selects the regular app.

Run after bundling libmpv and signing every dylib with the intended Developer
ID Application identity, before signing the app. Use a fresh output directory.
The mpv headers must match the bundled ABI. Set the same deployment target as
the host and its libraries. From the repository root:

```sh
ql=apps/desktop/native/macos/quicklook
export OPENPLAYER_MPV_DIR="$(brew --prefix mpv)"
bash "$ql/build.sh" "$stage/OpenPlayer.app" "$stage/check"
# Explicit opt-in only. Supply a full Developer ID Application: ... (TEAMID) name.
bash "$ql/build.sh" "$stage/OpenPlayer.app" "$stage/signed" "$identity"
```

With no identity this compiles an unregistered binary and checks the import;
it does not edit the staged app. Ad hoc signing is not accepted for embedding.
The script requires the existing host ID, copies both host version fields,
checks each dylib's signing team, adds a **UTImportedTypeDeclarations** entry
for org.matroska.mkv to the host and embeds Contents/PlugIns/Thumbnail.appex.
It intentionally fails if another imported type list needs to be merged.
Discard the staging tree on failure. Sign all nested code inside out, then
the containing app with the same team and hardened runtime. Verify
`codesign --verify --strict --deep --verbose=2`, inspect the extension's
entitlements and load paths, notarize, staple and assess with Gatekeeper.
Do not use --deep to sign. Verify deployment targets, redistribution licensing
and extension-safe APIs of the exact mpv build before shipping.

## User and release test

On a clean test Mac first check a generated local MKV with
`mdls -name kMDItemContentType clip.mkv` and Finder icon previews. If the
system or an installed provider already handles MKV, use the normal app.
Install and launch the signed opt-in app. Look in System Settings > General >
Login Items & Extensions > Quick Look (labels vary); enable OpenPlayer MKV
Thumbnails if offered, and turn on Show icon preview in Finder's View Options.
Check `pluginkit -m -A -v -p com.apple.quicklook.thumbnail`, the resolved
UTI and a **fresh** file in Finder. Compare with `qlmanage -t -s 320 -o
"$tmp" clip.mkv` under a timeout. Confirm provider identity in the system log,
that MOV and MP4 still use Apple thumbnails, and that Space preview and Open
With did not change. Disable the extension there or use the normal build to
opt out. Do not force registration, change bindings or reset system caches.

Only the concrete MKV identifier is claimed. Apple also matches the generic
public.audiovisual-content parent. Other declarations and user preferences
can affect routing; there is no guarantee of selection or automatic chaining
on failure. If signing, routing or sandbox access fails, leave the extension
out and use OpenPlayer's isolated in-app preview.

The extension requests App Sandbox only. The system must grant read access
to the requested file. No network, user-selected folder, app group, security
bookmark or host IPC entitlement is needed. The provider opens one regular
MKV without following the final symlink, uses a private read-only stream and
the MKV demuxer, disables reference/sidecar discovery, scripts, subtitles
and sound, and renders the first frame with libmpv software output. Black
first frames are possible. Concurrency is one decoder; the 32 MiB read budget,
2.5 s cooperative deadline and 768 px edge cap do not bound blocking filesystem
operations or native codec teardown. Cloud-only media, malformed streams,
unsupported codecs and slow storage may return no thumbnail. A standalone
renderer check is not proof of actual Finder activation or sandbox grants.

Apple references: [provider](https://developer.apple.com/documentation/quicklookthumbnailing/qlthumbnailprovider),
[extension settings](https://support.apple.com/guide/mac-help/mtusr003/mac).
