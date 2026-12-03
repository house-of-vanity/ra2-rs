# Android APK pipeline

`.github/workflows/android.yml` runs on `v*` tags (the tag must equal the Cargo version, for
example `v0.1.0-rc6`). It builds the arm64 APK, signs it with the release key, checks its identity
and publishes it **only** to OpenArtifact. Nothing goes to GitHub Releases. The F-Droid server
(`fdroid.hexor.cy`, deployed from `homelab/k8s-ng/apps/fdroidserver`) imports the APK from there.

```
tag v0.1.0-rc6 ──► android.yml ──OIDC──► repo.hexor.cy  binaries/ra2-rs/android/v0.1.0-rc6/*.apk
                                                        binaries/ra2-rs/android/latest.json  (pointer)
                                                              │ every 5 minutes
                                          F-Droid publisher ◄─┘  verifies SHA-256 + signing cert,
                                                                 signs the index, serves /fdroid/repo
```

* Application id `cy.hexor.ra2rs` (shown as **BobotArena2**; release candidates are `cy.hexor.ra2rs.rc`, **BobotArena2 RC**), `versionName` = Cargo version, `versionCode` from
  `tools/ci/android.py` (`0.1.0-rc6` → `1000006`; a stable `0.1.0` sorts after all its rcs).
* Game content is the same SHA-256-pinned ZIP the desktop installers use.
* Auth is OIDC, like `playtest.yml`: the job uses environment `android`, audience
  `https://repo.hexor.cy` and policy `github-ra2-android-publish`
  (`homelab/k8s-ng/apps/openartifact/policies/ra2-android.yaml`, copy in `openartifact-android.yaml`).
  No deploy token exists.
* Versioned files are immutable (a changed APK needs a new tag). `latest.json` is the one object the
  workflow replaces, and only after the APK is uploaded.

## One-time setup

1. Create the GitHub environment `android` in `house-of-vanity/ra2-rs` with
   * secret `ANDROID_KEYSTORE_BASE64`: the release keystore (PKCS12, alias `ra2-release`) on one line;
   * secret `ANDROID_KEYSTORE_PASSWORD`;
   * variable `ANDROID_SIGNER_SHA256`: the certificate fingerprint
     (`28855c020bbb8f70504ff837558e69ea2ccb29cb1a56c2cdc94f9b7f311697e3`), which the build also verifies.
2. Let Argo CD sync `homelab` so the OpenArtifact PostSync job applies the policy and the F-Droid
   publisher picks up the new source (`sources.json`, `metadata/cy.hexor.ra2rs.yml`).
3. Keep a protected backup of the keystore and its password; F-Droid clients pin the certificate.

## Local build

```sh
bash tools/android/build-apk.sh --install        # debug-signed, application id dev.ra2rs.poc
PACKAGE=cy.hexor.ra2rs VERSION_NAME=0.1.0-rc6 VERSION_CODE=1000006 \
ANDROID_KEYSTORE=... ANDROID_KEYSTORE_PASSWORD=... ANDROID_KEY_ALIAS=ra2-release \
  bash tools/android/build-apk.sh                # what CI does
python tools/ci/android.py verify build/android/ra2-rs.apk v0.1.0-rc6
python tools/ci/test_android.py
```
