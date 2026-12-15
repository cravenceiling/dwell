# Dwell for Android

A Jetpack Compose app on top of the Rust core. It runs on Android 8 or later.

The Dwell APK installs next to Spent Day, so sync your data to Dwell before uninstalling the old app.

## Release download

Download `Dwell-<version>.apk` from [Releases](https://github.com/cravenceiling/dwell/releases). Open it on your phone and allow installing apps from your browser when prompted. Or install it with adb:

```sh
adb install -r Dwell-<version>.apk
```

## Build

You need:

- JDK 21.
- The Android SDK with platform 36 and NDK 28.2.13676358, the version `build-core.sh` uses. Gradle needs the SDK's location, from `ANDROID_HOME` or from `sdk.dir` in `local.properties`. `build-core.sh` looks for the NDK under `ANDROID_HOME`. If you use `local.properties` instead, or keep the NDK elsewhere, set `ANDROID_NDK_HOME` to the NDK too.
- Rust stable with `cargo-ndk` and the two Android targets.

```sh
sdkmanager "platform-tools" "platforms;android-36" "build-tools;36.0.0" "ndk;28.2.13676358"
cargo install cargo-ndk
rustup target add aarch64-linux-android x86_64-linux-android
```

Release builds need a signing key. Create one once and keep it outside the repo:

```sh
keytool -genkeypair -keystore ~/.android/dwell-release.jks -alias dwell \
  -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=Dwell"
```

It asks for a password.

Then add these lines to `~/.gradle/gradle.properties` in your home folder, with your own password. The keystore path must be absolute, because Gradle doesn't expand `~`. It is `/Users/you/.android/dwell-release.jks` on macOS and `/home/you/.android/dwell-release.jks` on Linux:

```properties
DWELL_KEYSTORE=/Users/you/.android/dwell-release.jks
DWELL_KEYSTORE_PASSWORD=your-keystore-password
```

Run `chmod 600 ~/.gradle/gradle.properties` so only you can read it. Don't put these lines in `apps/android/gradle.properties`, because that file is committed. You can set the same names as environment variables instead. `DWELL_KEY_ALIAS` and `DWELL_KEY_PASSWORD` are optional. They default to `dwell` and the keystore password. Then build and install:

```sh
cd apps/android
./gradlew assembleRelease
adb install -r app/build/outputs/apk/release/app-release.apk
```

Keep the same key for every update. Android refuses an update signed with a different key. For the same reason a release build won't install over a debug build. Uninstall the debug build first, which deletes its data.

For development, `./gradlew assembleDebug` builds `app-debug.apk`. Don't use it for real data. A debug build lets anyone with adb read its database, sync code included.

## Release workflow signing

Use the same key for every release and keep a private backup. Create it with the `keytool` command above. From the directory containing `dwell-release.jks`, encode it outside the repo:

```sh
umask 077
base64 -w0 dwell-release.jks > dwell-release.base64       # Linux
base64 -i dwell-release.jks > dwell-release.base64        # macOS
```

Run the command for your OS, then set the repository secrets:

```sh
gh secret set ANDROID_KEYSTORE_BASE64 < dwell-release.base64
gh secret set DWELL_KEYSTORE_PASSWORD
rm dwell-release.base64
```

`gh secret set DWELL_KEYSTORE_PASSWORD` prompts for the keystore password. If the alias is not `dwell` or the key password differs, set the optional secrets too:

```sh
gh secret set DWELL_KEY_ALIAS
gh secret set DWELL_KEY_PASSWORD
```

Tag and manual Release workflow runs require the signing secrets, and the release waits for the Android job, so a missing secret blocks the whole release. Pull requests build a debug APK and run the unit tests without the release key. The job verifies the APK's signature before uploading it and deletes the temporary keystore even if the build fails.

The workflow takes `versionName` from the shared release version and sets `versionCode` to `major * 10000 + minor * 100 + patch`. Use a higher version for every release, with minor and patch below 100 and a version code between 1 and 2100000000. Prerelease suffixes are rejected. Local builds still default to version name `0.1.0` and code `1`. A local release build therefore can't replace an installed release download, because Android refuses the lower code. Pass `-PdwellVersionName` and `-PdwellVersionCode` with a higher version to install over it.

## Hidden sites

Open Hidden sites from the dashboard's top bar to add or remove domains. Hidden sites and their subdomains keep counting as browser time without a site name. Adding one removes its name from existing activity on all synced devices and deletes its site goals. Removing it only records names for new time. The list itself is stored locally as plain text and syncs encrypted.

Gradle runs `build-core.sh` before each build to rebuild both Android libraries and regenerate UniFFI Kotlin bindings. Run `./gradlew testDebugUnitTest assembleDebug` for local checks.

## Permissions

The app asks for Usage access, which it needs for per-app time. The website service is optional and off by default. If its switch is greyed out on Android 13 or later, open App info, then ⋮, then Allow restricted settings. Sites are recorded for Chrome, Firefox and DuckDuckGo. Other browsers get app time only, because Dwell can't yet tell their private tabs apart.

The database is excluded from backups and device transfers.

## Local network sync

Join the same sync code as your other devices to sync on the home LAN without a relay URL. While the app is open it discovers peers, connects and accepts incoming sync. Background sync browses and connects during its regular WorkManager job; it does not host and runs no permanent foreground service. A desktop that stays open can forward data between phones that are not open at the same time, and can forward LAN data to an optional relay.

The app uses `INTERNET`, `ACCESS_WIFI_STATE` and `CHANGE_WIFI_MULTICAST_STATE`. It holds a Wi-Fi multicast lock while the app is open and for each background sync, releasing it even if sync fails. With target SDK 36, no local-network runtime permission is required. Android requires `ACCESS_LOCAL_NETWORK` when an app targets SDK 37 or higher, so a future target upgrade must add that permission and its prompt. See [Android's local network guidance](https://developer.android.com/privacy-and-security/local-network-permission).

Create a code on the first device, then paste that code or its `dwell://join?v=1&code=...` link on the phone. Scan QR code uses Google Play services without camera permission. The scanner may need to download its module on first use; phones without Google Play services can paste a code instead. Both flows ask for confirmation before joining. The optional relay address lives under Relay server in Sync settings and can be cleared without changing the code.

Wi-Fi client isolation or blocked multicast can stop automatic discovery. Once authenticated, a peer's last listening address is kept locally for unicast retries. Contacts and sync times are separate from the activity times shown in usage summaries. If a relay fails after LAN sync, the core returns the relay error without a partial report. The app uses peer contact records to show completed LAN exchanges separately; per-peer errors from that failed run are unavailable.

The Sync screenshot uses demo data and can be refreshed without a device through Robolectric's native renderer. From `apps/android`:

```sh
DWELL_SYNC_SCREENSHOT="$PWD/screenshots/sync.png" ./gradlew testDebugUnitTest --tests '*SyncScreenshotTest' --rerun-tasks
```
