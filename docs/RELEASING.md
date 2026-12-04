# Releasing

## One-time setup

1. **Actions permissions** — *Settings → Actions → General → Workflow permissions*: "Read and write" and tick **"Allow GitHub Actions to create and approve pull requests"** (release-please needs it).
2. **Update repo** — the build bakes `ATLAS_UPDATE_REPO=<owner>/<repo>` from `github.repository`, so forks update from themselves.
3. **Signing key (strongly recommended)** — create a 32-byte Ed25519 seed and store it as the Actions secret `ATLAS_SIGNING_KEY`:
   ```sh
   openssl rand -base64 32      # paste the output as the secret value
   ```
   The release workflow derives the public key from it (`atlas-sign public`) and compiles it into the apps; releases without the secret are published with SHA-256 only and the workflow prints a warning. **Back the seed up and never rotate it casually**: apps already installed only trust the key they were built with.
4. Optional: add a `CODEOWNERS` / branch protection requiring the `ci` checks.

## Day-to-day

* Commit with [Conventional Commits](https://www.conventionalcommits.org) (`feat:`, `fix:`, `perf:`, `feat!:` …).
* Every push to `main` refreshes a **release PR** (version bump in `Cargo.toml`, `CHANGELOG.md`). Merge it → tag `vX.Y.Z` + GitHub Release → `build` (macOS arm64, macOS x86_64, Windows x64) → `publish` (SHA256SUMS + signature + archives).
* Running apps check the latest release 4 s after start and every 4 hours (*Settings → Updates*), download the archive for their platform, verify it, swap the app and offer **Restart now**.

### Assets of each release

```
repo-atlas-vX.Y.Z-macos-aarch64.zip      Repo Atlas.app (ad-hoc signed)
repo-atlas-vX.Y.Z-macos-x86_64.zip
repo-atlas-vX.Y.Z-windows-x86_64.zip     repo-atlas.exe
SHA256SUMS.txt   SHA256SUMS.txt.sig      base64 Ed25519 signature of SHA256SUMS.txt
```

## Distribution caveats

* **macOS without an Apple Developer ID.** Apps are ad-hoc signed (required on Apple Silicon). The *first* launch of a downloaded copy shows the Gatekeeper warning: open *System Settings → Privacy & Security → Open Anyway*, or run `xattr -dr com.apple.quarantine "/Applications/Repo Atlas.app"`. Updates installed by the app itself carry no quarantine flag. With a paid account, add `codesign --options runtime` + `notarytool` to `scripts/package-macos.sh`.
* **Windows without a certificate.** SmartScreen may warn on first run. Azure Trusted Signing or SignPath can be added after the build step.
* The in-place update needs write access to the install location (`/Applications` is fine for admin users).

## First-run expectation

Nothing in this repository was ever compiled before the first CI run, so expect to iterate: push to a branch, read the `ci` annotations, fix, repeat. The code was reviewed against the exact GPUI and crate sources, but compilers find what reviewers miss. Do not merge a release PR until `ci` is green on `main`.

## Verifying a download by hand

```sh
shasum -a 256 -c SHA256SUMS.txt --ignore-missing
```
