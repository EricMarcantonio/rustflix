# Handoff — moving to a new development machine

Everything is committed and pushed. `main` = `081a92c` at the time of writing; the tree is clean and
only `target/` is ignored locally. The new machine needs a clone plus toolchain, signing and lab
setup — nothing from this disk has to be copied except your signing key.

## 1. Clone and toolchain

```bash
gh auth login                                  # HTTPS + token is what this repo is used with
git clone https://github.com/EricMarcantonio/rustflix.git
cd rustflix
rustup show                                    # rust-toolchain.toml pins stable + rustfmt + clippy
CARGO_BUILD_JOBS=2 cargo test --workspace       # 398 tests, ~1 min warm, several minutes cold
cargo build -p rustflix-desktop                 # native (blitz) UI; needs a GPU-capable macOS host
```

Build policy (see `docs/production/AGENT_OPERATIONS.md`): `CARGO_BUILD_JOBS=2`, one full-workspace
build at a time, no `cargo clean` without a reason, keep >10 GiB free.

## 2. Commit signing (required — `main` rejects unsigned pushes)

`main` requires signed commits, a pull request and two CI checks. Register an SSH **signing** key with
your GitHub account (Settings → SSH and GPG keys → New SSH key → Key type **Signing**), then:

```bash
git config --global gpg.format ssh
git config --global user.signingkey ~/.ssh/<your-signing-key>.pub
git config --global commit.gpgsign true
git config --global user.name  "Eric Marcantonio"
git config --global user.email "eric11marcantonio@gmail.com"

# so `git log --show-signature` can verify locally as well
printf '%s %s\n' "eric11marcantonio@gmail.com" "$(cut -d' ' -f1-2 ~/.ssh/<your-signing-key>.pub)" \
  > ~/.ssh/allowed_signers
git config --global gpg.ssh.allowedSignersFile ~/.ssh/allowed_signers
```

Verify before relying on it:

```bash
git commit --allow-empty -S -m "chore: signing check" && git log -1 --format='%G?'
# expect: G
```

The previous machine used the account key titled "GitHub - EricMarcantonio - Signing"
(`SHA256:Aq5L+9C/…`). Copying that private key over also works; a fresh key is cleaner.

## 3. What is in the repository (nothing else is needed)

- 7 crates + desktop app; `crates/playback-desktop` is now a workspace member with `libmpv` **off by
  default**.
- `docs/production/` — baseline, roadmap, status, quality gates, test strategy, release process,
  platform support, security plan, agent operations, risk register, ADRs 0010–0012, manual protocol.
- `scripts/lab/` — live Ferrofin lab; `scripts/media/` — ffmpeg fixture generator.
- `deny.toml`, `.cargo/audit.toml`, `.github/workflows/{ci,security}.yml` (actions pinned to SHAs).

Do **not** copy: `target/`, `.lab/`, `.media/`, `.agent-worktrees/` (deleted). No secrets are in the
repository; no GitHub secrets are configured.

## 4. Current state

| Item | Value |
|---|---|
| HEAD / phase | `081a92c`, P0/P1 done, P2 done, P3 evidence in, P5-A merged, P6 gates live |
| Tests | 398 passing; clippy `-D warnings` clean |
| CI | `ci` and `security` green on `main` |
| Branch protection | PR required, signed commits required, checks `format + manifest policy`, `clippy + tests (linux)`, no force-push/deletion |
| Live server | Ferrofin **v1.5.3** (aarch64 macOS), verified endpoints recorded in `docs/production/PLATFORM_SUPPORT.md` |
| Playback | adapter merged and measured with `vo=null`; **E1**, licensing undecided (ADR-0012) |

Open issues to resume with:

- **#6 / ADR-0012** — libmpv licensing decision (blocks any playback claim or release candidate).
- **#14** — align API client + docs with measured Ferrofin behaviour (`ApiKey` in transcode URLs,
  legacy route aliases, image `tag`, `DeviceProfile`).
- **#15** — Continue Watching when the server does not persist progress (product choice).
- **#10** — drop the triaged `quick-xml 0.30` advisories by bumping wayland/zbus.

## 5. Lab on the new machine

```bash
bash scripts/lab/start.sh     # downloads+verifies Ferrofin v1.5.3, temp data under .lab/, prints creds
bash scripts/lab/seed.sh      # generates media with ffmpeg and creates a library
bash scripts/lab/stop.sh      # stops the server process
rm -rf .lab                   # full reset; nothing outside .lab/ is touched
```

Requires `ffmpeg` (media) and `gh` (release download). Docker is optional (`ghcr.io/mangoleaf/ferrofin`)
for Linux parity; the macOS binary is the default path.

## 6. Optional repository settings

- `ENABLE_MACOS_CI=true` re-enables the macOS CI job (test whether runners are allocated now that the
  repository is public — it was cancelled while private).
- `ENABLE_DEPENDENCY_REVIEW=true` re-enables the dependency-review job once the repository's dependency
  graph API responds (currently 403; RISK R15).
