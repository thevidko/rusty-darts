#!/usr/bin/env bash
# Releases a complete version of Rusty Darts, start to finish.
#
#   scripts/release.sh 0.2.0           # full release from develop, no questions
#   scripts/release.sh 0.2.0 --resume  # carry on after a failure or Ctrl+C
#   scripts/release.sh 0.2.0 --edit    # edit the generated notes first
#   scripts/release.sh 0.2.0 --notes F # use the notes in file F
#   scripts/release.sh 0.2.0 --draft   # stop before publishing
#
# Branches: work happens on `develop`. `master` only ever points at released
# versions; this script is the only thing that moves it (fast-forward to the
# release commit).
#
# Steps:
#   1. Checks: on develop, clean tree, in sync with origin, tools present,
#      the version is newer than the last one.
#   2. Release notes: written from the commit subjects since the last tag
#      (player-facing areas only, without the "App:" style prefixes), and
#      prepended to CHANGELOG.md. The app's update notice shows them.
#   3. Bumps the version in Cargo.toml (and Cargo.lock).
#   4. Runs the gate: fmt, clippy, tests.
#   5. Commits "Release vX", pushes develop and waits for CI to pass.
#   6. Tags vX, pushes the tag and fast-forwards master to it.
#   7. Waits for the Release workflow to build the draft (Linux + Windows).
#   8. Signs both files with your minisign key (asks for its password) and
#      uploads the signatures: `cargo xtask sign-release`.
#   9. Puts the notes on the draft and publishes it.
#
# The only thing you type is the minisign key password in step 8.
#
# --resume skips the steps already done: if the tag exists on GitHub it goes
# straight to step 7. Nothing here ever touches your secret key except
# minisign itself, on this machine.
set -euo pipefail

die() { printf '\n\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
step() { printf '\n\033[1;33m==> %s\033[0m\n' "$*"; }
ask() {
    $confirm || return 0
    local reply
    read -r -p "$1 [y/N] " reply
    [[ "$reply" == [yY]* ]]
}

usage() { sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'; exit "${1:-0}"; }

version=""
resume=false
edit=false
confirm=false
publish=true
notes_in=""
while [[ $# -gt 0 ]]; do
    case "$1" in
        --resume) resume=true ;;
        --edit) edit=true ;;
        --confirm) confirm=true ;;
        --draft) publish=false ;;
        --notes) shift; notes_in="${1:-}"; [[ -f "$notes_in" ]] || die "no notes file \"$notes_in\"" ;;
        -h|--help) usage ;;
        -*) usage 1 ;;
        *) [[ -z "$version" ]] || usage 1; version="${1#v}" ;;
    esac
    shift
done
[[ -n "$version" ]] || usage 1
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] \
    || die "\"$version\" is not a version like 0.2.0 or 0.2.0-rc.1"
tag="v$version"

cd "$(git rev-parse --show-toplevel)"

# ---------------------------------------------------------------- 1. checks
step "Checking"
for tool in git gh cargo minisign; do
    command -v "$tool" >/dev/null || die "$tool is not installed"
done
gh auth status >/dev/null 2>&1 || die "gh is not logged in (gh auth login)"
[[ -f "$HOME/.minisign/minisign.key" || -n "${MINISIGN_SECRET_KEY:-}" ]] \
    || echo "note: no ~/.minisign/minisign.key; sign-release will ask for --secret-key"

git fetch --quiet --tags origin
tag_on_remote=false
git ls-remote --exit-code --tags origin "refs/tags/$tag" >/dev/null 2>&1 && tag_on_remote=true

if $tag_on_remote; then
    $resume || die "$tag already exists on GitHub. Use --resume to finish that release."
    echo "$tag is on GitHub; resuming at the build."
else
    [[ "$(git branch --show-current)" == develop ]] || die "switch to develop first"
    [[ -z "$(git status --porcelain)" ]] || die "the working tree is not clean"
    if git rev-parse --verify --quiet origin/develop >/dev/null; then
        [[ -z "$(git rev-list HEAD..origin/develop)" ]] \
            || die "origin/develop has commits you do not have (git pull)"
    fi

    current="$(cargo xtask version 2>/dev/null)"
    last_tag="$(git describe --tags --abbrev=0 --match 'v*' 2>/dev/null || true)"
    already_bumped=false
    if [[ "$current" == "$version" ]]; then
        # A resumed run that bumped and committed but did not tag yet.
        git log -1 --format=%s | grep -qx "Release $tag" && already_bumped=true
        $already_bumped || [[ -z "$last_tag" ]] \
            || die "Cargo.toml is already at $version without a release commit"
    fi
    newest="$(printf '%s\n%s\n' "${last_tag#v}" "$version" | sort -V | tail -1)"
    if [[ -n "$last_tag" && ( "$newest" != "$version" || "${last_tag#v}" == "$version" ) ]]; then
        die "$version is not newer than the last release $last_tag"
    fi
    echo "Releasing $tag (Cargo.toml: $current, last release: ${last_tag:-none})"
    ask "Continue?" || exit 1

    notes_file="$(mktemp --suffix=.md)"
    trap 'rm -f "$notes_file"' EXIT

    if ! $already_bumped; then
        # ----------------------------------------------------- 2. notes
        step "Release notes"
        if [[ -n "$notes_in" ]]; then
            cp "$notes_in" "$notes_file"
        else
            range="${last_tag:+$last_tag..}HEAD"
            # Player-facing areas only; the area prefix ("App: ") is dropped.
            git log --no-merges --reverse --format='%s' "$range" \
                | grep -E '^(App|Core|Voice|Caller|Bot|Bots|Statistics|Stats|Storage|Update|Installer|Download): ' \
                | sed -E 's/^[A-Za-z]+: //; s/^(.)/\U\1/; s/^/- /' \
                | awk '!seen[$0]++' > "$notes_file" || true
            [[ -s "$notes_file" ]] || echo "- Maintenance and small fixes." > "$notes_file"
        fi
        if $edit; then
            # $EDITOR may carry arguments (Omarchy: "omarchy-launch-editor --inline").
            read -r -a editor <<< "${VISUAL:-${EDITOR:-nano}}"
            "${editor[@]}" "$notes_file"
        fi
        sed -i -e '/<!--/,/-->/d' "$notes_file"
        sed -i -e '/./,$!d' "$notes_file"
        [[ -s "$notes_file" ]] || die "the release notes are empty"
        echo "---"; cat "$notes_file"; echo "---"

        {
            echo "# Changelog"
            echo
            echo "## $tag ($(date +%Y-%m-%d))"
            echo
            cat "$notes_file"
            echo
            if [[ -f CHANGELOG.md ]]; then
                sed '1{/^# Changelog$/d}' CHANGELOG.md | sed '/./,$!d'
            fi
        } > CHANGELOG.md.new
        mv CHANGELOG.md.new CHANGELOG.md

        # ----------------------------------------------------- 3. version
        step "Version $current -> $version"
        sed -i "/^\[workspace.package\]/,/^\[/ s/^version = \".*\"/version = \"$version\"/" Cargo.toml
        cargo metadata --format-version 1 >/dev/null  # refreshes Cargo.lock
        [[ "$(cargo xtask version)" == "$version" ]] || die "the version bump did not take"

        # ----------------------------------------------------- 4. gate
        step "Gate: fmt, clippy, tests"
        cargo fmt --check
        cargo clippy --workspace --all-targets -- -D warnings
        cargo test --workspace

        # ----------------------------------------------------- 5. commit
        step "Commit and push develop"
        git add Cargo.toml Cargo.lock CHANGELOG.md
        git commit --quiet -m "Release $tag"
    fi

    git push --quiet origin develop
    sha="$(git rev-parse HEAD)"
    echo "Waiting for CI on ${sha:0:7} (Linux and Windows)..."
    run_id=""
    for _ in $(seq 1 60); do
        run_id="$(gh run list --workflow ci.yml --commit "$sha" --limit 1 \
            --json databaseId --jq '.[0].databaseId // empty')"
        [[ -n "$run_id" ]] && break
        sleep 5
    done
    [[ -n "$run_id" ]] || die "no CI run appeared for $sha"
    gh run watch "$run_id" --exit-status >/dev/null \
        || die "CI failed: gh run view $run_id --log-failed. Fix it on develop, then run this again."
    echo "CI passed."

    # --------------------------------------------------------- 6. tag
    step "Tag $tag and move master"
    if git rev-parse --verify --quiet "refs/tags/$tag" >/dev/null; then
        [[ "$(git rev-parse "$tag^{commit}")" == "$sha" ]] \
            || die "a local tag $tag points elsewhere (git tag -d $tag)"
    else
        git tag -a "$tag" -m "Rusty Darts $version" "$sha"
    fi
    # A plain push: GitHub refuses it unless it is a fast-forward, so master
    # can only ever move forward to a release commit.
    git push --quiet origin "$sha:refs/heads/master"
    git push --quiet origin "$tag"
    git fetch --quiet origin master

    # Keep the notes for step 9 across a resume.
    mkdir -p target/release-notes
    awk -v t="## $tag " 'index($0, t) == 1 {on=1; next} on && /^## v/ {exit} on' \
        CHANGELOG.md | sed '/./,$!d' > "target/release-notes/$tag.md"
fi

# ------------------------------------------------------------- 7. build
step "Waiting for the Release workflow to build $tag"
run_id=""
for _ in $(seq 1 60); do
    run_id="$(gh run list --workflow release.yml --branch "$tag" --limit 1 \
        --json databaseId --jq '.[0].databaseId // empty')"
    [[ -n "$run_id" ]] && break
    sleep 5
done
[[ -n "$run_id" ]] || die "no Release workflow run appeared for $tag"
gh run watch "$run_id" --exit-status >/dev/null \
    || die "the release build failed: gh run view $run_id --log-failed. Fix it, delete the tag (git push origin :$tag; git tag -d $tag), and release again."
gh release view "$tag" --json isDraft --jq .isDraft | grep -qx true \
    || die "$tag is not a draft release (already published?)"

# ------------------------------------------------------------- 8. sign
step "Signing with your minisign key"
cargo xtask sign-release "$tag"

# ------------------------------------------------------------- 9. publish
step "Publish"
notes="target/release-notes/$tag.md"
if [[ ! -s "$notes" ]]; then
    awk -v t="## $tag " 'index($0, t) == 1 {on=1; next} on && /^## v/ {exit} on' \
        <(git show "$tag:CHANGELOG.md") | sed '/./,$!d' > "$notes"
fi
[[ -s "$notes" ]] && gh release edit "$tag" --notes-file "$notes" >/dev/null
gh release view "$tag" | head -20
echo
prerelease=()
[[ "$version" == *-* ]] && prerelease=(--prerelease)
if $publish && ask "Publish $tag now? Installed apps will offer it within 24 hours."; then
    gh release edit "$tag" --draft=false "${prerelease[@]}" >/dev/null
    echo
    echo "Released: $(gh release view "$tag" --json url --jq .url)"
else
    echo "Left as a draft. Publish later with: gh release edit $tag --draft=false"
fi
