#!/usr/bin/env bash
#
# Build a signed, notarized and stapled Orbit for pre-release testing on other
# Macs, verify it the way Gatekeeper will, and set it apart from release
# artifacts. Nothing is published: no appcast, no GitHub release, no upload
# other than Apple's notary service.
#
# Usage:
#   NOTARY_PROFILE=orbit-notary ./scripts/make-prerelease.sh            # arm64
#   NOTARY_PROFILE=orbit-notary ./scripts/make-prerelease.sh universal
#   NOTARY_PROFILE=orbit-notary ./scripts/make-prerelease.sh both
#   NOTARY_PROFILE=orbit-notary ./scripts/make-prerelease.sh --check    # preflight only
#
# One-time setup of the notary profile (stores an app-specific password in your
# login keychain; the script never sees it):
#   xcrun notarytool store-credentials orbit-notary \
#       --apple-id <you@example.com> --team-id <TEAMID>
#
# Env:
#   NOTARY_PROFILE  required: the notarytool keychain profile
#   SIGN_ID         Developer ID identity (default: make-dmg.sh's default)
#   SKIP_BUILD=1    package prebuilt release binaries (see make-dmg.sh)
#
# Output: dist/prerelease/<version>-pre.<yyyymmdd>.<commit>[-dirty]/
#   the DMG(s), the updater .tar.gz(s), SHA256SUMS and BUILD-INFO.txt.
# The bundle keeps the plain Cargo version (macOS and the updater compare
# numeric versions); only the folder and the file names carry the pre tag.
#
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$(pwd)"

info() { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m!!>\033[0m %s\n' "$*"; }
die()  { printf '\033[1;31mXX>\033[0m %s\n' "$*" >&2; exit 1; }

CHECK_ONLY=0
TARGET="arm64"
for arg in "$@"; do
  case "$arg" in
    --check) CHECK_ONLY=1 ;;
    arm64|universal|both) TARGET="$arg" ;;
    -h|--help) sed -n '2,30p' "$0"; exit 0 ;;
    *) die "unknown argument '$arg' (expected arm64, universal, both or --check)" ;;
  esac
done

APP_NAME="Orbit Pi"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/orbit-pi/Cargo.toml | head -1)"
[[ -n "$VERSION" ]] || die "could not read the version from crates/orbit-pi/Cargo.toml"
# The identity make-dmg.sh would use, so both scripts always agree.
DEFAULT_SIGN_ID="$(sed -n 's/^  SIGN_ID="\${SIGN_ID:-\(.*\)}"$/\1/p' scripts/make-dmg.sh | head -1)"
SIGN_ID="${SIGN_ID:-$DEFAULT_SIGN_ID}"

# --- preflight: everything that would fail after a 10-minute build ---------
[[ "${SIGNING:-1}" != "0" ]] || die "SIGNING=0 builds are ad-hoc and cannot be notarized"
[[ -n "$SIGN_ID" ]] || die "no signing identity: set SIGN_ID"
[[ "$SIGN_ID" == "Developer ID Application:"* ]] \
  || die "notarization needs a 'Developer ID Application' identity, not: $SIGN_ID"
security find-identity -v -p codesigning | grep -qF "\"$SIGN_ID\"" \
  || die "identity not in the keychain: $SIGN_ID"
TEAM="$(sed -n 's/.*(\([A-Z0-9]\{10\}\))$/\1/p' <<<"$SIGN_ID")"
[[ -n "$TEAM" ]] || die "could not read the team id from: $SIGN_ID"

[[ -n "${NOTARY_PROFILE:-}" ]] \
  || die "NOTARY_PROFILE is unset; create one with: xcrun notarytool store-credentials <name> --apple-id <id> --team-id $TEAM"
info "Checking notary profile '$NOTARY_PROFILE'…"
xcrun notarytool history --keychain-profile "$NOTARY_PROFILE" >/dev/null 2>&1 \
  || die "notarytool cannot use profile '$NOTARY_PROFILE' (missing, wrong password, or offline)"

COMMIT="$(git rev-parse --short=8 HEAD)"
DIRTY=""
if [[ -n "$(git status --porcelain --untracked-files=no)" ]]; then
  DIRTY="-dirty"
  warn "the working tree has uncommitted changes; the build includes them and is tagged -dirty"
fi
TAG="${VERSION}-pre.$(date +%Y%m%d).${COMMIT}${DIRTY}"
OUT="$ROOT/dist/prerelease/$TAG"

info "Pre-release $TAG"
info "  identity: $SIGN_ID"
info "  notary:   $NOTARY_PROFILE"
info "  target:   $TARGET"
if [[ "$CHECK_ONLY" == "1" ]]; then
  info "Preflight passed (--check: nothing built)."
  exit 0
fi

# --- build, sign, notarize and staple (make-dmg.sh does the work) ----------
stamp="$(mktemp)"
trap 'rm -f "$stamp"' EXIT
SIGN_ID="$SIGN_ID" NOTARY_PROFILE="$NOTARY_PROFILE" scripts/make-dmg.sh "$TARGET"

# --- verify what Gatekeeper will check on another Mac ----------------------
labels=()
case "$TARGET" in
  arm64) labels=(arm64) ;;
  universal) labels=(universal) ;;
  both) labels=(arm64 universal) ;;
esac

team_of() { codesign -dv "$1" 2>&1 | sed -n 's/^TeamIdentifier=//p'; }

for label in "${labels[@]}"; do
  app="$ROOT/target/package/$label/$APP_NAME.app"
  helper="$app/Contents/Helpers/Orbit Computer Use.app"
  dmg="$ROOT/dist/$APP_NAME-$VERSION-$label.dmg"
  tarball="$ROOT/dist/Orbit-Pi-$VERSION-$label.tar.gz"
  [[ -d "$app" && -f "$dmg" && -f "$tarball" ]] || die "make-dmg.sh did not produce the $label artifacts"
  for file in "$dmg" "$tarball"; do
    [[ "$file" -nt "$stamp" ]] || die "$file is older than this run (left over from an earlier build?)"
  done

  info "Verifying $label…"
  codesign --verify --deep --strict "$app" || die "$label: the .app signature does not verify"
  [[ "$(team_of "$app")" == "$TEAM" ]] || die "$label: the .app is signed by team '$(team_of "$app")', expected $TEAM"
  if [[ -d "$helper" ]]; then
    # The helper only serves the Orbit that ships it, signed by the same team.
    [[ "$(team_of "$helper")" == "$TEAM" ]] \
      || die "$label: the computer-use helper is signed by team '$(team_of "$helper")', the app by $TEAM"
  else
    warn "$label: no computer-use helper in the bundle (built without Xcode?)"
  fi
  spctl --assess --type execute "$app" || die "$label: Gatekeeper rejects the .app"
  xcrun stapler validate "$app" >/dev/null || die "$label: no notarization ticket stapled to the .app"
  spctl --assess --type open --context context:primary-signature "$dmg" || die "$label: Gatekeeper rejects the DMG"
  xcrun stapler validate "$dmg" >/dev/null || die "$label: no notarization ticket stapled to the DMG"

  # Move this run's artifacts out of dist/, whose *.dmg glob the release
  # workflow uploads, under names that carry the pre-release tag.
  mkdir -p "$OUT"
  mv "$dmg" "$OUT/$APP_NAME-$TAG-$label.dmg"
  mv "$tarball" "$OUT/Orbit-Pi-$TAG-$label.tar.gz"
done

(cd "$OUT" && shasum -a 256 -- *.dmg *.tar.gz > SHA256SUMS)
{
  echo "version:   $VERSION (bundle version; the tag is not in the app)"
  echo "tag:       $TAG"
  echo "commit:    $(git rev-parse HEAD)${DIRTY}"
  echo "branch:    $(git branch --show-current)"
  echo "built:     $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "identity:  $SIGN_ID"
  echo "notarized: yes (stapled; verified with spctl and stapler)"
  echo "targets:   ${labels[*]}"
} > "$OUT/BUILD-INFO.txt"

info "Pre-release ready: $OUT"
ls -1 "$OUT"
