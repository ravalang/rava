# Install Rava

Rava is a release candidate. It is qualified on macOS with Apple silicon, and nothing else is
supported yet.

## With the installer

```sh
curl -fsSL https://ravalang.org/install.sh | sh
```

The installer checks your platform, downloads the release and its checksum from this site, refuses
to continue if they do not match, and installs into `~/.local/share/rava`. It links `rava` and
`rava-lsp` into `~/.local/bin` and prints the line to add to your `PATH`; it changes none of your
shell files. It needs no administrator rights, and running it again is safe. To install a particular
release, add `-s -- --version 0.0.3-rc-5` after `sh`.

You can read the installer first at [install.sh](/install.sh). Until releases are signed, the
checksum protects against a corrupted or tampered download in transit, but not against a
compromised server.

## By hand

Download the archive and its checksum below, then check and unpack the archive:

```sh
shasum -a 256 -c rava-0.0.3-rc-5-aarch64-apple-darwin.tar.gz.sha256
mkdir -p ~/.local/share/rava/versions/0.0.3-rc-5
tar -xzf rava-0.0.3-rc-5-aarch64-apple-darwin.tar.gz -C ~/.local/share/rava/versions/0.0.3-rc-5
```

The archive holds one folder, `rava-0.0.3-rc-5-aarch64-apple-darwin`, with `bin/rava`, `bin/rava-lsp`
and a `SHA256SUMS` file for everything inside it.
