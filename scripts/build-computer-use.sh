#!/usr/bin/env bash
# Build a signed helper bundle without installing or launching it.
#
# macOS keeps a Screen Recording / Accessibility grant only while the helper's
# code identity stays the same. An ad-hoc signature's identity is its exact
# hash, so this script leaves an existing bundle untouched when nothing that
# goes into it changed (sources, version, architecture, identity): rebuilding
# Orbit then keeps your grants. Signing with a real certificate (for development,
# set ORBIT_DEV_SIGN_ID to an "Apple Development" identity) keeps them across
# helper changes too.
#
# Environment:
#   VERSION                     bundle version (default: crates/orbit-pi/Cargo.toml)
#   ORBIT_SIGN_NO_TIMESTAMP=1   skip the secure timestamp (offline development signing)
#   ORBIT_HELPER_ALPHA=1        development build: its own bundle id and name
#                               (dev.orbit.pi.alpha.computer-use, "Orbit Computer Use
#                               Alpha"), so macOS keeps its grants apart from the
#                               release helper's instead of one overwriting the other
set -euo pipefail

if (( $# < 2 || $# > 3 )) || [[ -z ${1:-} ]]; then
    echo "Usage: $0 DEST_DIRECTORY arm64|x86_64|universal [SIGN_ID]" >&2
    exit 2
fi
case "$2" in
    arm64|x86_64) slices=("$2") ;;
    universal) slices=(arm64 x86_64) ;;
    *) echo "Unsupported helper architecture: $2" >&2; exit 2 ;;
esac
identity=${3:--}
root=$(cd "$(dirname "$0")/.." && pwd -P)
src="$root/contrib/orbit-computer-use-helper"
ext="$root/contrib/orbit-computer-use-extension"
version=${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/crates/orbit-pi/Cargo.toml" | head -1)}
# CFBundleVersion is numbers and dots only: 0.3.0-beta.1 → 0.3.0.
build_number=${version%%[-+]*}
if [[ ! $build_number =~ ^[0-9]+(\.[0-9]+){0,2}$ ]]; then
    echo "Unusable helper version: $version" >&2
    exit 2
fi
mkdir -p -- "$1"
dest=$(cd -- "$1" && pwd -P)
name='Orbit Computer Use.app'
stamp="$dest/.Orbit Computer Use.stamp"

# Everything that ends up in the bundle or its signature. The stamp sits beside
# the bundle, never inside it, so it is not part of what gets signed.
timestamp=$([[ ${ORBIT_SIGN_NO_TIMESTAMP:-} == 1 ]] && echo none || echo secure)
if [[ ${ORBIT_HELPER_ALPHA:-} == 1 ]]; then
    bundle_id=dev.orbit.pi.alpha.computer-use bundle_name='Orbit Computer Use Alpha'
else
    bundle_id=dev.orbit.pi.computer-use bundle_name='Orbit Computer Use'
fi
fingerprint=$(
    {
        printf '%s\n' "arch=$2" "identity=$identity" "version=$version" "timestamp=$timestamp" "bundle=$bundle_id"
        cd "$root"
        for file in scripts/build-computer-use.sh "${src#"$root"/}"/Info.plist "${src#"$root"/}"/*.swift \
                    "${ext#"$root"/}"/index.js "${ext#"$root"/}"/relay.js "${ext#"$root"/}"/SKILL.md "${ext#"$root"/}"/package.json; do
            shasum -a 256 "$file"
        done
    } | shasum -a 256 | cut -d' ' -f1
)
if [[ -d $dest/$name && -f $stamp && $(<"$stamp") == "$fingerprint" ]] &&
   codesign --verify --strict --all-architectures "$dest/$name" 2>/dev/null; then
    exit 0
fi

stage=$(mktemp -d "$dest/.orbit-computer-use.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
app="$stage/$name"
exe="$app/Contents/MacOS/orbit-computer-use"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$src/Info.plist" "$app/Contents/Info.plist"
# The helper ships and updates with Orbit, so it carries Orbit's version.
plutil -replace CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$build_number" "$app/Contents/Info.plist"
plutil -replace CFBundleIdentifier -string "$bundle_id" "$app/Contents/Info.plist"
plutil -replace CFBundleName -string "$bundle_name" "$app/Contents/Info.plist"
cp "$ext/index.js" "$ext/relay.js" "$ext/SKILL.md" "$ext/package.json" "$app/Contents/Resources/"

for slice in "${slices[@]}"; do
    xcrun --sdk macosx swiftc -parse-as-library -swift-version 6 -warnings-as-errors \
        -module-cache-path "$stage/cache" -target "$slice-apple-macos13.0" \
        "$src"/*.swift -o "$stage/$slice"
done
if [[ $2 == universal ]]; then
    lipo -create "$stage/arm64" "$stage/x86_64" -output "$exe"
else
    mv "$stage/$2" "$exe"
fi

args=(--force --sign "$identity")
if [[ $identity != - ]]; then
    args+=(--options runtime)
    if [[ $timestamp == none ]]; then args+=(--timestamp=none); else args+=(--timestamp); fi
fi
codesign "${args[@]}" "$app"
codesign --verify --strict --all-architectures "$app"

# Cargo may reuse OUT_DIR. Replace just our bundle, after the build succeeds.
rm -f -- "$stamp"
rm -rf -- "$dest/$name"
mv "$app" "$dest/$name"
printf '%s\n' "$fingerprint" > "$stamp"
