#!/bin/sh
# espresso installer — curl -fsSL https://raw.githubusercontent.com/thesnarkitecht/espresso/main/install.sh | sh
set -eu
REPO="${ESPRESSO_REPO:-thesnarkitecht/espresso}"
DIR="${ESPRESSO_INSTALL_DIR:-$HOME/.local/bin}"

os=$(uname -s); arch=$(uname -m)
case "$os" in Linux) os=linux ;; Darwin) os=macos ;; *) echo "espresso: unsupported OS $os" >&2; exit 1 ;; esac
case "$arch" in x86_64|amd64) arch=x86_64 ;; arm64|aarch64) arch=aarch64 ;; *) echo "espresso: unsupported arch $arch" >&2; exit 1 ;; esac
asset="espresso-$os-$arch"

printf '  ( (\n   ) )\n  ┌─────┐  pulling espresso (%s)…\n  └─────┘\n' "$asset"
mkdir -p "$DIR"
tmp=$(mktemp)
trap 'rm -f "$tmp"' EXIT
if curl -fsSL "https://github.com/$REPO/releases/latest/download/$asset" -o "$tmp"; then
  chmod +x "$tmp"
  mv "$tmp" "$DIR/espresso"
elif command -v cargo >/dev/null 2>&1; then
  echo "no prebuilt binary for $asset — building from source with cargo…"
  cargo install --git "https://github.com/$REPO" --root "$(dirname "$DIR")" --force
else
  echo "espresso: no release for $asset and no cargo to build from source" >&2; exit 1
fi

echo "  ✓ installed $("$DIR/espresso" --version) → $DIR/espresso"
case ":$PATH:" in *":$DIR:"*) ;; *) echo "  ! add $DIR to your PATH" ;; esac
echo "  next: espresso setup"
