#!/bin/sh
# Install a Rava release (https://ravalang.org/docs/latest/getting-started/install).
#
#   curl -fsSL https://ravalang.org/install.sh | sh
#   curl -fsSL https://ravalang.org/install.sh | sh -s -- --version 0.0.3-rc-7
#
# It asks ravalang.org for the latest version, downloads that release's archive and checksum from
# GitHub Releases, refuses to continue if they differ, unpacks the archive into
# ~/.local/share/rava/versions/<version>/, checks every file against the release's SHA256SUMS and
# runs the new rava once. Only then does it point ~/.local/share/rava/current at it and write the
# rava and rava-lsp commands into ~/.local/bin. It needs no administrator rights, changes none of
# your shell files and can be run again.
#
# Options:
#   --version VERSION   install this release instead of the latest
#   --base URL          where to read the latest version (default https://ravalang.org)
#   --releases URL      where to download releases (default
#                       https://github.com/ravalang/rava/releases/download)
#   --home DIR          install under DIR instead of $HOME
#
# Both addresses must use https, except for a server on this machine (http://127.0.0.1 or
# http://localhost), which the tests use.

set -eu

base="https://ravalang.org"
releases="https://github.com/ravalang/rava/releases/download"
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
        --releases) [ "$#" -ge 2 ] || fail "--releases needs a value"; releases="${2%/}"; shift 2 ;;
        --home) [ "$#" -ge 2 ] || fail "--home needs a value"; home="$2"; shift 2 ;;
        -h | --help) printf 'usage: install.sh [--version VERSION] [--base URL] [--releases URL] [--home DIR]\n'; exit 0 ;;
        *) fail "unknown option $1" ;;
    esac
done

[ -n "$home" ] || fail "HOME is not set; use --home DIR"

# Prints the curl options for an address, or fails when the address is not https or local.
transport_for() {
    case "$1" in
        https://*) printf '%s' "--proto =https --proto-redir =https" ;;
        http://127.0.0.1 | http://127.0.0.1:* | http://127.0.0.1/* | http://localhost | http://localhost:* | http://localhost/*) printf '' ;;
        *) fail "the download address must start with https:// (got $1)" ;;
    esac
}
transport_for "$base" >/dev/null
transport_for "$releases" >/dev/null

# The platforms that have a qualified release.
os="$(uname -s)"
machine="$(uname -m)"
case "$os/$machine" in
    Darwin/arm64) target="aarch64-apple-darwin" ;;
    *) fail "there is no qualified release for $os on $machine yet. Supported: macOS on Apple silicon (Darwin/arm64)." ;;
esac

fetch() {
    # fetch URL FILE
    transport="$(transport_for "$1")"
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
    # The site writes the current release on one line, because every Rava release is still a
    # pre-release, which GitHub's own "latest" leaves out.
    fetch "$base/install/latest" "$work/latest" || fail "cannot read $base/install/latest"
    version="$(head -n 1 "$work/latest" | tr -d ' \r\n')"
    [ -n "$version" ] || fail "cannot find the latest release in $base/install/latest"
fi
case "$version" in
    *[!A-Za-z0-9._-]* | "") fail "invalid version: $version" ;;
esac

name="rava-$version-$target"
archive="$name.tar.gz"
printf 'Installing Rava %s for %s\n' "$version" "$target"
fetch "$releases/v$version/$archive" "$work/$archive" || fail "cannot download $releases/v$version/$archive"
fetch "$releases/v$version/$archive.sha256" "$work/$archive.sha256" || fail "cannot download the checksum for $archive"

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
answer="$("$release/bin/rava" --version 2>&1)" \
    || fail "the new rava does not start ($answer); the release was left in $release but not activated"

ln -sfn "$release" "$root/current"
# Each command in ~/.local/bin is a small script that starts the active release by its own path,
# because rava looks for its runtime next to the path it was started from and a link would hide it.
# The script is written beside the command and moved over it, which replaces an older link instead
# of writing through it into the release.
for program in rava rava-lsp; do
    [ -e "$release/bin/$program" ] || continue
    quoted="'$(printf '%s' "$root/current/bin/$program" | sed "s/'/'\\\\''/g")'"
    next="$home/.local/bin/.$program.installing"
    printf '#!/bin/sh\n# Written by the Rava installer. It starts the active Rava release.\nexec %s "$@"\n' "$quoted" >"$next"
    chmod 755 "$next"
    mv -f "$next" "$home/.local/bin/$program"
done

printf 'Installed Rava %s in %s\n%s\n' "$version" "$release" "$answer"
# Rava builds programs with Clang, which macOS installs with its command-line tools.
if [ "$os" = Darwin ] && ! xcrun --find clang >/dev/null 2>&1; then
    printf 'Rava needs Clang to build programs. Install it with: xcode-select --install\n'
fi
# The PATH line is printed as written, so that $HOME expands in the reader's shell profile.
# shellcheck disable=SC2016
case ":${PATH:-}:" in
    *":$home/.local/bin:"*) printf 'Run: rava --version\n' ;;
    *) printf 'Add this line to your shell profile, then open a new terminal:\n  export PATH="$HOME/.local/bin:$PATH"\n' ;;
esac
