# Releasing Pastel

## How a release works

1. Bump `version` in `Cargo.toml` and commit it to `main`. On a Linux machine with GNOME, run
   `cargo build && tests/e2e/wayland-copy.sh` first: CI can't check the Wayland clipboard end to
   end (it checks that the clipboard backends are built in, with `build/check-clipboard.sh`).
2. Tag and push: `git tag vX.Y.Z && git push origin vX.Y.Z`.
3. The **Release** workflow (`.github/workflows/release.yml`) builds every package and publishes
   a GitHub release with these assets: `pastel-pdf_amd64.deb`, `pastel-pdf.x86_64.rpm`,
   `pastel-pdf-x86_64.pkg.tar.zst`, `Pastel-Setup-x64.exe`, `Pastel-windows-x64.zip`,
   `Pastel-macOS-arm64.dmg`, `Pastel-macOS-x64.dmg`, `SHA256SUMS.txt`.
4. When Release succeeds, the **Pages** workflow (`.github/workflows/pages.yml`) runs. It
   downloads the `.deb` from **every** release, builds a signed apt repository with
   `build/apt-repo.sh`, and deploys `site/` with the repository under `/apt` to
   <https://zamiul-rashid.github.io/pastel-pdf/>. It is triggered by `workflow_run`, because a
   release that a workflow creates with `GITHUB_TOKEN` does not fire `release` events. It also runs
   when a release is published by hand, on pushes to `main` that touch `site/**` or `apt/**`,
   and from the Actions tab (`workflow_dispatch`).

Old versions stay in the pool (`pool/main/p/pastel-pdf/pastel-pdf_<version>_amd64.deb`), so
users can downgrade with `sudo apt install pastel-pdf=<version>`. If no release exists yet, the
Pages workflow deploys only the site.

## One-time setup (after the GitHub repo exists)

```sh
# 1. Create the repo (skip if it already exists) and push main
gh repo create Zamiul-rashid/pastel-pdf --public --source . --push

# 2. Enable Pages with the "GitHub Actions" source
gh api -X POST repos/Zamiul-rashid/pastel-pdf/pages -f build_type=workflow

# 3. Add the apt signing key (private, passphrase-less; it lives only on the maintainer's machine)
gh secret set APT_SIGNING_KEY < ~/.config/pastel-release/apt-signing-key.asc --repo Zamiul-rashid/pastel-pdf

# 4. Let the github-pages environment deploy from main AND from v* tags (the `release` trigger
#    runs on the tag ref; by default only the default branch may deploy)
gh api -X PUT repos/Zamiul-rashid/pastel-pdf/environments/github-pages --input - <<'EOF'
{"deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
EOF
gh api -X POST repos/Zamiul-rashid/pastel-pdf/environments/github-pages/deployment-branch-policies -f name=main -f type=branch
gh api -X POST repos/Zamiul-rashid/pastel-pdf/environments/github-pages/deployment-branch-policies -f name='v*' -f type=tag

# 5. First deploy (the site goes up even before any release exists)
gh workflow run pages.yml --repo Zamiul-rashid/pastel-pdf
```

## Signing key

- Key: `Pastel apt repository <zamiulrashid1@gmail.com>`, RSA-4096, signing only, no expiry.
- Fingerprint: `2341 BAF5 2E52 2EB6 0915  19B1 8F54 BF0E 9BCA 3CAD`
- Public key: `apt/pastel-archive-keyring.asc` in this repo. The Pages workflow signs with the
  key that has this fingerprint, so a secret that doesn't match fails the build and nothing is
  published unsigned.
- Private key: `~/.config/pastel-release/apt-signing-key.asc` (mode 600) and the
  `APT_SIGNING_KEY` repo secret. Never commit it. Back it up offline: if you lose it, every
  user has to re-download the keyring.
- Rotating the key: generate a new key, replace `apt/pastel-archive-keyring.asc`, update the
  secret, and tell users to run the keyring `curl` line again.

## Building the apt repo locally

```sh
./build/deb.sh                                   # target/deb/pastel-pdf_<ver>_amd64.deb
export GNUPGHOME=$(mktemp -d)
gpg --batch --import ~/.config/pastel-release/apt-signing-key.asc
./build/apt-repo.sh target/deb /tmp/pastel-apt   # every .deb under target/deb goes into the pool
rm -rf "$GNUPGHOME"
```

`build/apt-repo.sh <deb-dir> <out-dir> [gpg-key-id]` searches `<deb-dir>` recursively and
renames each package in the pool to `<package>_<version>_<arch>.deb`, using the package's own
control fields. It needs `apt-ftparchive` (apt-utils), `dpkg-deb` and `gpg`.

## Installing with apt (Debian 12+, Ubuntu 22.04+)

```sh
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://zamiul-rashid.github.io/pastel-pdf/apt/pastel-archive-keyring.gpg | sudo tee /etc/apt/keyrings/pastel-archive-keyring.gpg >/dev/null
echo "deb [signed-by=/etc/apt/keyrings/pastel-archive-keyring.gpg] https://zamiul-rashid.github.io/pastel-pdf/apt stable main" | sudo tee /etc/apt/sources.list.d/pastel-pdf.list
sudo apt update && sudo apt install pastel-pdf
```

To get updates later, run `sudo apt update && sudo apt upgrade`. To uninstall:
`sudo apt remove pastel-pdf && sudo rm /etc/apt/sources.list.d/pastel-pdf.list /etc/apt/keyrings/pastel-archive-keyring.gpg`.
