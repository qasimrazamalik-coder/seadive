#!/bin/sh
# SeaDive installer for macOS and Linux.
#   curl -fsSL https://raw.githubusercontent.com/qasimrazamalik-coder/seadive/main/install.sh | sh
# Options:  SEADIVE_CONNECT="claude-code,codex"   also wire up these AI tools
#           SEADIVE_DIR=/mnt/data/seadive         install there and keep all data in $SEADIVE_DIR/data
#                                                 (default: binary in ~/.local/bin, data in the usual places)
set -eu

repo="qasimrazamalik-coder/seadive"
prefix="${SEADIVE_DIR:-$HOME/.local}"
bin="$prefix/bin"
mkdir -p "$bin"
if [ -n "${SEADIVE_DIR:-}" ]; then
  data="$prefix/data"
  mkdir -p "$data"
  for rc in "$HOME/.profile" "$HOME/.zshrc"; do
    [ -f "$rc" ] || [ "$rc" = "$HOME/.profile" ] || continue
    grep -q "SEADIVE_HOME=" "$rc" 2>/dev/null || echo "export SEADIVE_HOME=\"$data\"" >> "$rc"
  done
  export SEADIVE_HOME="$data"
fi

say() { printf '  \033[36m%s\033[0m\n' "$1"; }

os="$(uname -s)"
arch="$(uname -m)"
case "$os-$arch" in
  Darwin-arm64)   target="aarch64-apple-darwin" ;;
  Darwin-x86_64)  target="x86_64-apple-darwin" ;;
  Linux-x86_64)   target="x86_64-unknown-linux-gnu" ;;
  *)              target="" ;;
esac

installed=0
if [ -n "$target" ] && command -v curl >/dev/null 2>&1; then
  url="$(curl -fsSL "https://api.github.com/repos/$repo/releases/latest" 2>/dev/null \
        | grep -o "https://[^\"]*$target\.tar\.gz" | head -n 1 || true)"
  if [ -n "$url" ]; then
    say "Downloading $url"
    tmp="$(mktemp -d)"
    curl -fsSL "$url" -o "$tmp/seadive.tar.gz"
    if curl -fsSL "${url%/*}/SHA256SUMS" -o "$tmp/sums" 2>/dev/null; then
      want="$(grep "$target" "$tmp/sums" | cut -d' ' -f1)"
      if command -v sha256sum >/dev/null 2>&1; then got="$(sha256sum "$tmp/seadive.tar.gz" | cut -d' ' -f1)"
      else got="$(shasum -a 256 "$tmp/seadive.tar.gz" | cut -d' ' -f1)"; fi
      if [ "$want" != "$got" ]; then
        echo "The download does not match its published checksum. Nothing was installed." >&2
        exit 1
      fi
      say "Checksum matches."
    fi
    tar -xzf "$tmp/seadive.tar.gz" -C "$tmp"
    install -m 755 "$tmp/seadive" "$bin/seadive"
    rm -rf "$tmp"
    installed=1
  fi
fi

if [ "$installed" = 0 ]; then
  if ! command -v cargo >/dev/null 2>&1; then
    echo "No prebuilt release for $os $arch and no Rust toolchain. Install Rust from https://rustup.rs and run this again." >&2
    exit 1
  fi
  if [ "$os" = "Linux" ]; then
    say "Linux needs X11 headers to build: sudo apt install libx11-dev libxtst-dev libxi-dev libasound2-dev libxkbcommon-dev (or your distro's equivalent)"
  fi
  say "Building from source with cargo (a few minutes)..."
  cargo install --locked --git "https://github.com/$repo" --root "$prefix"
fi

case ":$PATH:" in
  *":$bin:"*) ;;
  *)
    # The file the terminal of this system reads when it opens.
    case "$os" in Darwin) rc="$HOME/.zprofile" ;; *) rc="$HOME/.profile" ;; esac
    say "Add $bin to your PATH by pasting: echo 'export PATH=\"$bin:\$PATH\"' >> $rc   (then open a new terminal)" ;;
esac

"$bin/seadive" doctor || true

if [ -n "${SEADIVE_CONNECT:-}" ]; then
  echo "$SEADIVE_CONNECT" | tr ',' '\n' | while read -r c; do
    [ -n "$c" ] && "$bin/seadive" connect "$c" --apply
  done
  "$bin/seadive" skill --install all
fi

if [ "$os" = "Darwin" ]; then
  say "macOS: allow Screen Recording and Accessibility for your terminal in System Settings > Privacy & Security."
fi

printf '\n  \033[32mSeaDive is ready.\033[0m Try:\n'
echo '    seadive app'
echo '    seadive run "open the browser and search for sea turtles"'
