#!/bin/sh
# espresso installer
#   curl -fsSL https://git.snarkitecht.coffee/thesnarkitecht/espresso/raw/branch/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/thesnarkitecht/espresso/main/install.sh | sh
set -eu
REPO="${ESPRESSO_REPO:-thesnarkitecht/espresso}"
GITEA="${ESPRESSO_GITEA:-https://git.snarkitecht.coffee}"
DIR="${ESPRESSO_INSTALL_DIR:-$HOME/.local/bin}"

os=$(uname -s); arch=$(uname -m)
case "$os" in Linux) os=linux ;; *) echo "espresso: unsupported OS $os" >&2; exit 1 ;; esac
case "$arch" in x86_64|amd64) arch=x86_64 ;; arm64|aarch64) arch=aarch64 ;; *) echo "espresso: unsupported arch $arch" >&2; exit 1 ;; esac
asset="espresso-$os-$arch"

printf '  ( (\n   ) )\n  ┌─────┐  pulling espresso (%s)…\n  └─────┘\n' "$asset"
mkdir -p "$DIR"
tmp=$(mktemp)
trap 'rm -f "$tmp"' EXIT
gitea_url() {
  curl -fsSL "$GITEA/api/v1/repos/$REPO/releases/latest" | tr ',' '\n' | grep '"browser_download_url"' | grep "/$asset\"\|name=$asset\|$asset" | head -1 | cut -d'"' -f4
}
fetched=""
if curl -fsSL "https://github.com/$REPO/releases/latest/download/$asset" -o "$tmp" 2>/dev/null; then
  fetched=github
else
  url=$(gitea_url 2>/dev/null || true)
  [ -n "$url" ] && curl -fsSL "$url" -o "$tmp" && fetched=gitea
fi
if [ -n "$fetched" ]; then
  chmod +x "$tmp"
  mv "$tmp" "$DIR/espresso"
elif command -v cargo >/dev/null 2>&1; then
  echo "no prebuilt binary for $asset — building from source with cargo…"
  cargo install --git "$GITEA/$REPO" --root "$(dirname "$DIR")" --force
else
  echo "espresso: no release for $asset and no cargo to build from source" >&2; exit 1
fi

echo "  ✓ installed $("$DIR/espresso" --version) → $DIR/espresso"
case ":$PATH:" in *":$DIR:"*) ;; *) echo "  ! add $DIR to your PATH" ;; esac
echo "  next: espresso setup"
