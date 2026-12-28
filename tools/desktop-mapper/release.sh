#!/bin/bash
# Builds the programs a release publishes, from a Mac: a universal macOS app, zipped, and the
# Windows program, with a SHA256SUMS file over both, into the folder given (default dist/).
#
# Needs the Rust that rust-toolchain.toml names, with rustup's aarch64-apple-darwin,
# x86_64-apple-darwin and x86_64-pc-windows-gnu targets, mingw-w64 as the Windows linker, and
# cargo-about 0.9 (`cargo install cargo-about --features cli`).
#
# SIGN_IDENTITY, a "Developer ID Application" identity in the keychain, signs the app with the
# hardened runtime; NOTARY_PROFILE, a `xcrun notarytool store-credentials` profile, then notarizes
# and staples it. Without SIGN_IDENTITY the app is signed ad hoc, which macOS blocks on a download
# until the user opens it from Privacy & Security. The Windows program isn't signed.
set -euo pipefail
cd "$(dirname "$0")"

out="${1:-dist}"
name="Settings Mapper"
binary="desktop-mapper"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)"
target_dir="${CARGO_TARGET_DIR:-target}"

if grep -q '^pub const SEND_TO: Option<&str> = None;' src/send.rs; then
    echo "src/send.rs has no address for operators to email their runs to: set SEND_TO before a release." >&2
    exit 1
fi

# rustup picks the pinned toolchain by itself; a cargo that isn't rustup's, first on PATH, doesn't.
pinned="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
if [[ "$(rustc --version)" != "rustc $pinned "* ]]; then
    echo "A release is built with Rust $pinned, which rust-toolchain.toml names; this is $(rustc --version)." >&2
    exit 1
fi

fresh="$(mktemp)"
trap 'rm -f "$fresh"' EXIT
cargo about generate about.hbs -o "$fresh"
if ! diff -q <(tr -d '\r' < "$fresh") <(tr -d '\r' < assets/third-party-licenses.txt) >/dev/null; then
    echo "assets/third-party-licenses.txt is stale: run 'cargo about generate about.hbs -o assets/third-party-licenses.txt' and commit it." >&2
    exit 1
fi

cargo test --quiet

# A panic message names the source file it came from: a registry crate's under the builder's home
# folder, generated code's under the target folder. These flags rewrite those paths as the programs
# are compiled. They're joined by the unit separator, since a path can hold a space.
mkdir -p "$target_dir"
target_path="$(cd "$target_dir" && pwd)"
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
remap="--remap-path-prefix=$PWD=/desktop-mapper"
remap+=$'\x1f'"--remap-path-prefix=$target_path=/target"
remap+=$'\x1f'"--remap-path-prefix=$cargo_home=/cargo"
for target in aarch64-apple-darwin x86_64-apple-darwin x86_64-pc-windows-gnu; do
    CARGO_ENCODED_RUSTFLAGS="$remap" cargo build --quiet --release --target "$target"
done

# Stops the release if a program still names a folder on this computer.
no_local_paths() {
    if LC_ALL=C grep -q -a -F -e "$HOME" -e "$PWD" -e "$target_path" "$1"; then
        echo "$1 holds a path on this computer: check the --remap-path-prefix flags and the strip." >&2
        exit 1
    fi
}

rm -rf "$out"
mkdir -p "$out"
windows_exe="$name $version Windows.exe"
x86_64-w64-mingw32-strip -o "$out/$windows_exe" "$target_dir/x86_64-pc-windows-gnu/release/$binary.exe"
no_local_paths "$out/$windows_exe"

app="$out/$name.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create -output "$app/Contents/MacOS/$binary" \
    "$target_dir/aarch64-apple-darwin/release/$binary" "$target_dir/x86_64-apple-darwin/release/$binary"
# The linker's debug map names the standard library's object files by their path in the builder's
# toolchain folder, and cargo strips it only where the toolchain's own strip runs.
strip -S "$app/Contents/MacOS/$binary"
no_local_paths "$app/Contents/MacOS/$binary"
sed "s/@VERSION@/$version/g" assets/Info.plist > "$app/Contents/Info.plist"
cp assets/icon.icns "$app/Contents/Resources/icon.icns"
if [[ -n "${SIGN_IDENTITY:-}" ]]; then
    codesign --force --options runtime --timestamp -s "$SIGN_IDENTITY" "$app"
else
    codesign --force -s - "$app"
fi
codesign --verify --strict "$app"

mac_zip="$name $version macOS.zip"
ditto -c -k --keepParent "$app" "$out/$mac_zip"
if [[ -n "${SIGN_IDENTITY:-}" && -n "${NOTARY_PROFILE:-}" ]]; then
    xcrun notarytool submit "$out/$mac_zip" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$app"
    rm "$out/$mac_zip"
    ditto -c -k --keepParent "$app" "$out/$mac_zip"
fi

(cd "$out" && shasum -a 256 "$mac_zip" "$windows_exe" > SHA256SUMS)
echo "Built $name $version into $out:"
cat "$out/SHA256SUMS"
