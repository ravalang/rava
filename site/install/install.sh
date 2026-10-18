#!/bin/sh
# Install a Rava release (https://ravalang.org/install/).
#
#   curl -fsSL https://ravalang.org/install.sh | sh
#   curl -fsSL https://ravalang.org/install.sh | sh -s -- --version 0.0.3-rc-1
#
# It downloads the release archive and its checksum, refuses to continue if they differ, unpacks
# the archive into ~/.local/share/rava/versions/<version>/, points ~/.local/share/rava/current at
# it and links rava and rava-lsp into ~/.local/bin. It needs no administrator rights, changes none
# of your shell files and can be run again.
#
# Options:
#   --version VERSION   install this release instead of the latest
#   --base URL          the site to download from (default https://ravalang.org); it must use
#                       https, except for a server on this machine (http://127.0.0.1 or localhost)
#   --home DIR          install under DIR instead of $HOME

set -eu

base="https://ravalang.org"
version=""
home="${HOME:-}"

fail() {
    printf 'rava installer: %s\n' "$1" >&2
    exit 1
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --version) [ "$#" -ge 2 ] || fail "--version needs a value"; version="$2"; shift 2 ;;
        --base) [ "$#" -ge 2 ] || fail "--base needs a value"; base="${2%/}"; shift 2 ;;
        --home) [ "$#" -ge 2 ] || fail "--home needs a value"; home="$2"; shift 2 ;;
        -h | --help) printf 'usage: install.sh [--version VERSION] [--base URL] [--home DIR]\n'; exit 0 ;;
        *) fail "unknown option $1" ;;
    esac
done

[ -n "$home" ] || fail "HOME is not set; use --home DIR"

case "$base" in
    https://*) transport="--proto =https --proto-redir =https" ;;
    http://127.0.0.1 | http://127.0.0.1:* | http://localhost | http://localhost:*) transport="" ;;
    *) fail "the download address must start with https:// (got $base)" ;;
esac

# The platforms that have a qualified release.
os="$(uname -s)"
machine="$(uname -m)"
case "$os/$machine" in
    Darwin/arm64) target="aarch64-apple-darwin" ;;
    *) fail "there is no qualified release for $os on $machine yet. Supported: macOS on Apple silicon (Darwin/arm64)." ;;
esac

fetch() {
    # fetch URL FILE
    if command -v curl >/dev/null 2>&1; then
        # shellcheck disable=SC2086
        curl -fsSL $transport -o "$2" "$1"
    elif command -v wget >/dev/null 2>&1; then
        wget -q -O "$2" "$1"
    else
        fail "curl or wget is needed"
    fi
}

sha256_of() {
    if command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d ' ' -f 1
    elif command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        fail "shasum or sha256sum is needed"
    fi
}

work="$(mktemp -d "${TMPDIR:-/tmp}/rava-install.XXXXXX")"
trap 'rm -rf "$work"' EXIT INT TERM

if [ -z "$version" ]; then
    fetch "$base/versions.json" "$work/versions.json" || fail "cannot read $base/versions.json"
    # The newest release is the one named under "latest".
    version="$(tr -d '\n ' <"$work/versions.json" | sed -n 's/.*"latest":{"release":"\([^"]*\)".*/\1/p')"
    [ -n "$version" ] || fail "cannot find the latest release in $base/versions.json"
fi
case "$version" in
    *[!A-Za-z0-9._-]* | "") fail "invalid version: $version" ;;
esac

name="rava-$version-$target"
archive="$name.tar.gz"
printf 'Installing Rava %s for %s\n' "$version" "$target"
fetch "$base/releases/$version/$archive" "$work/$archive" || fail "cannot download $base/releases/$version/$archive"
fetch "$base/releases/$version/$archive.sha256" "$work/$archive.sha256" || fail "cannot download the checksum for $archive"

expected="$(cut -d ' ' -f 1 <"$work/$archive.sha256" | head -n 1)"
actual="$(sha256_of "$work/$archive")"
[ -n "$expected" ] && [ "$expected" = "$actual" ] || fail "the checksum of $archive does not match; nothing was installed"

root="$home/.local/share/rava"
destination="$root/versions/$version"
mkdir -p "$destination" "$home/.local/bin"
tar -xzf "$work/$archive" -C "$destination"
release="$destination/$name"
[ -x "$release/bin/rava" ] || fail "the archive does not contain bin/rava"
( cd "$release" && if command -v shasum >/dev/null 2>&1; then shasum -a 256 -c SHA256SUMS >/dev/null; else sha256sum -c SHA256SUMS >/dev/null; fi ) \
    || fail "an installed file does not match SHA256SUMS; the release was left in $release but not activated"

ln -sfn "$release" "$root/current"
for program in rava rava-lsp; do
    [ -e "$release/bin/$program" ] && ln -sfn "$root/current/bin/$program" "$home/.local/bin/$program"
done

printf 'Installed Rava %s in %s\n' "$version" "$release"
# The PATH line is printed as written, so that $HOME expands in the reader's shell profile.
# shellcheck disable=SC2016
case ":${PATH:-}:" in
    *":$home/.local/bin:"*) printf 'Run: rava --version\n' ;;
    *) printf 'Add this line to your shell profile, then open a new terminal:\n  export PATH="$HOME/.local/bin:$PATH"\n' ;;
esac
