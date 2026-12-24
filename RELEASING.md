# Releasing Rusty Darts

The app updates itself from GitHub Releases (`crates/update`). It installs a
file only if its minisign signature verifies with the public key built into
the app. CI builds and drafts the release; **you sign it on your own machine
and publish it**. The secret key is never in the repository or in CI.

Tools: `gh` (logged in with `gh auth login`) and `minisign`
(`pacman -S minisign`, or https://jedisct1.github.io/minisign/). `rsign`
from `cargo install rsign2` also works: pass `--tool rsign`.

## Once: the signing key

1. Generate a key pair with a good password:

   ```sh
   minisign -G
   ```

   This writes the secret key to `~/.minisign/minisign.key` and the public
   key to `./minisign.pub`.

2. Keep the secret key safe:
   - Only on your machine, never in the repository, CI secrets, cloud
     notes or chat.
   - Keep one offline backup, for example on a USB stick in a drawer,
     together with the password in your password manager. If you lose both,
     installed copies can no longer update automatically (see "Rotating the
     key").

3. Put the public key into the app. It is the second line of
   `minisign.pub`: it starts with `RW` for an Ed25519 key (minisign 0.12)
   or `U0` for a post-quantum SLH-DSA key (Minisign 2, rsign 0.7); the app
   accepts both. Replace the placeholder in
   `crates/update/src/lib.rs`:

   ```rust
   pub const PUBLIC_KEY: &str = "RWQ...your key...";
   ```

   That is the only change. `cargo test -p darts-update` checks that it
   parses. Commit it. You can also commit `minisign.pub` itself; it is
   public.

   While the placeholder is there, the app checks for updates and shows the
   notice with a link, but never downloads or installs anything.
   `xtask sign-release` refuses to run.

4. Make the repository public before the first release that should update.
   The app asks the GitHub API without a token, and the download links only
   work for public releases. While the repository is private, the check gets
   "404" and the app quietly treats it as "up to date".

## Branches

- **develop**: all work. CI runs on every push.
- **master**: only released versions. It moves only by fast-forward to a
  release commit, and only through `scripts/release.sh`. Never commit to it
  directly.

## Every release: one command

```sh
git switch develop
scripts/release.sh 0.2.0
```

It asks nothing except the minisign key password when it signs. Options:
`--edit` opens the generated notes in `$EDITOR` first, `--notes FILE` uses
your own, `--draft` stops before publishing, `--confirm` asks before the
big steps. The script does everything in the steps below, in order, and
stops at the first problem:

1. checks: on develop, a clean tree, in sync with GitHub, `gh` logged in,
   `minisign` installed, the version newer than the last tag;
2. writes the release notes from the commit subjects since the last tag
   (player-facing areas such as `App:`, `Voice:`, `Bot:`, without the
   prefix); they are prepended to `CHANGELOG.md` and become the text users
   see under "What's new";
3. bumps the version in `Cargo.toml` and `Cargo.lock`;
4. runs the gate (fmt, clippy, tests);
5. commits "Release v0.2.0", pushes develop and waits for CI on Linux and
   Windows;
6. tags `v0.2.0`, pushes the tag and fast-forwards master to it;
7. waits for the Release workflow to build the draft;
8. runs `cargo xtask sign-release v0.2.0` (minisign asks for your key
   password);
9. puts the notes on the draft and publishes it.

If anything fails after the tag is pushed (a build, signing, a lost
connection), fix it and run `scripts/release.sh 0.2.0 --resume`: it picks up
at the build. If a build fails because of the code, delete the tag
(`git push origin :v0.2.0 && git tag -d v0.2.0`), fix it on develop and
release again.

## Every release, by hand

What the script does, step by step, if you ever need to do it yourself.


1. **Version.** Set `version` in `[workspace.package]` in `Cargo.toml`
   (semver: `0.2.0`, or `0.3.0-rc.1` for a pre-release). Run the checks and
   commit:

   ```sh
   cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
   git commit -am "Release 0.2.0"
   ```

2. **Tag and push:**

   ```sh
   git tag -a v0.2.0 -m "Rusty Darts 0.2.0"
   git push origin develop v0.2.0
   git push origin "v0.2.0^{commit}:refs/heads/master"
   ```

3. **Wait for CI.** The Release workflow builds
   `rusty-darts-0.2.0-linux-x86_64.tar.gz` and
   `rusty-darts-0.2.0-windows-x86_64-setup.exe` and attaches them, with
   `SHA256SUMS.txt`, to a **draft** release. The tag must match the
   `Cargo.toml` version, or the workflow stops.

4. **Sign:**

   ```sh
   cargo xtask sign-release v0.2.0
   ```

   It downloads both files from the draft, asks for your key password (once
   per file), signs each with the trusted comment the app requires, checks
   each signature with the app's public key, and uploads
   `<file>.minisig` next to each file. Options: `--secret-key <path>` if the
   key is not in `~/.minisign/`, `--tool rsign`, `--no-upload` to try it
   without changing the release.

   The trusted comment is `rusty-darts <version> <platform> <file name>`,
   for example
   `rusty-darts 0.2.0 windows-x86_64 rusty-darts-0.2.0-windows-x86_64-setup.exe`.
   The app rejects a signature whose comment names another version,
   platform or file, so an old signed installer cannot be passed off as a
   new one.

5. **Check the draft** on GitHub: four files plus `SHA256SUMS.txt`, and the
   release notes. The notes are what the app shows under "What's new";
   edit them there.

6. **Publish:**

   ```sh
   gh release edit v0.2.0 --draft=false
   ```

   Installed copies find it at their next start (at most once a day) or
   with "Check for updates" in settings. Do not mark a normal release as a
   pre-release: stable copies ignore pre-releases. Copies running a
   pre-release are offered both newer pre-releases and stable releases.

7. Try it: update an installed copy of the previous version (see "Testing
   an update" below).

If CI fails, fix it, delete the tag and the draft
(`gh release delete v0.2.0 --cleanup-tag`) and start again from step 2.
Never replace the files of a published release; make a new version instead.

## What the app does

- **Check:** at startup, at most once every 24 hours (and on demand), on a
  background thread: `GET https://api.github.com/repos/thevidko/rusty-darts/releases/latest`
  with User-Agent `rusty-darts-updater`, no token, no user data. Offline,
  it says nothing.
- **Windows (installed):** downloads the installer and its `.minisig` to
  `%TEMP%\rusty-darts-update`, verifies both, runs the installer with
  `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /NOCANCEL
  /AUTOUPDATE=1` and `/CURRENTUSER` or `/ALLUSERS`, and exits. The installer
  starts the new version. An all-users install (Program Files) shows a UAC
  prompt. Keep the `AppId` in `packaging/windows/rusty-darts.iss`
  unchanged forever.
- **Linux (unpacked archive in a folder you can write to):** downloads the
  `.tar.gz` and its `.minisig`, verifies both, unpacks next to the current
  folder, swaps the folders (the old one is kept as `<folder>.old` until the
  next start) and restarts.
- **Anything else** (a folder you cannot write to, a portable Windows
  folder, `cargo run`): only the notice with a link to the release. A build
  is only ever replaced if `cargo xtask dist` marked it as a release
  (`resources/RELEASE`).
- **Database:** before a new version migrates the database, it writes a
  copy, `darts.db.bak-v<old schema>-<time>`, beside it and keeps the
  newest five.

## Testing an update

Do this at least once before relying on it, on a real Windows machine
(this has not been tested automatically):

1. With the real public key in the app, release and publish version N as
   above. Install it on Windows (per user, the default) and start it once.
2. Release, sign and publish version N+1.
3. Start version N. Within a few seconds the home screen should offer
   N+1 (or use "Check for updates" in settings). Choose Update.
4. Expect a progress bar, then the app closes, and N+1 starts by itself
   within about half a minute. Its About shows N+1.
5. If not, read `%TEMP%\rusty-darts-update\*.log` (the installer's log).
6. Repeat with an all-users install (choose "Install for all users" on the
   installer's first page): a UAC prompt should appear during the update.
   Decline it once: nothing should change and N should still start.

On Linux: unpack version N's archive into, say, `~/Apps/`, run it, publish
N+1, update, and check that the folder now holds N+1 and that
`<folder>.old` disappears after the next start.

## Rotating the key

If the secret key is lost or may have leaked:

1. Generate a new pair (`minisign -G -s ~/.minisign/new.key -p new.pub`).
2. Put the new public key into `PUBLIC_KEY` and release that version,
   **signed with the old key** if you still have it and trust it, so that
   installed copies update to it automatically. From then on, sign with the
   new key.
3. If the old key is lost (or leaked and must not be used), installed
   copies cannot verify anything signed with the new key: users must
   download and install the new version by hand once. Say so in the release
   notes and on the repository page. After a leak, also delete the
   releases' old `.minisig` files you no longer trust.
