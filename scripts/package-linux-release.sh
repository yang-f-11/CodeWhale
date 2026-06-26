#!/usr/bin/env bash
# CodeWhale Linux binary distribution packager.
#
# Creates an offline-friendly tarball containing the prebuilt Linux binaries,
# npm wrapper files, example provider configs, and a small install script.

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

BIN_DIR="${CODEWHALE_BIN_DIR:-$ROOT/target/release}"
VERSION="$("$BIN_DIR/codewhale" --version | sed -E 's/^codewhale ([0-9][^ ]*).*/\1/')"
ARCH="${CODEWHALE_DIST_ARCH:-linux-x64}"
DIST_ROOT="$ROOT/dist"
PKG_NAME="codewhale-${ARCH}-v${VERSION}"
PKG_DIR="$DIST_ROOT/$PKG_NAME"

echo "==> Packaging CodeWhale ${VERSION} for ${ARCH}"
echo "==> Using binaries from ${BIN_DIR}"

for bin in codewhale codew codewhale-tui; do
  if [[ ! -x "$BIN_DIR/$bin" ]]; then
    echo "error: missing $BIN_DIR/$bin; set CODEWHALE_BIN_DIR or run cargo build --release first" >&2
    exit 1
  fi
done

rm -rf "$PKG_DIR"
mkdir -p "$PKG_DIR"/{bin,npm/codewhale,docs,examples,checksums}

install -m 0755 "$BIN_DIR/codewhale" "$PKG_DIR/bin/codewhale"
install -m 0755 "$BIN_DIR/codew" "$PKG_DIR/bin/codew"
install -m 0755 "$BIN_DIR/codewhale-tui" "$PKG_DIR/bin/codewhale-tui"

cp -R npm/codewhale/bin "$PKG_DIR/npm/codewhale/"
cp -R npm/codewhale/scripts "$PKG_DIR/npm/codewhale/"
cp npm/codewhale/package.json "$PKG_DIR/npm/codewhale/"
cp npm/codewhale/README.md "$PKG_DIR/npm/codewhale/"

cp README.md README.zh-CN.md LICENSE CHANGELOG.md config.example.toml "$PKG_DIR/"
cp docs/INSTALL.md docs/CONFIGURATION.md docs/PROVIDERS.md docs/SUBAGENTS.md "$PKG_DIR/docs/"
cp -R deploy/tencent-lighthouse/examples "$PKG_DIR/examples/service-env"

cat > "$PKG_DIR/examples/opencodego.env.example" <<'EOF'
# OpenCodeGo / OpenAI-compatible gateway example.
# Source this file before running CodeWhale, or translate the same values into
# ~/.codewhale/config.toml.

export CODEWHALE_PROVIDER=openai
export CODEWHALE_BASE_URL="http://127.0.0.1:8000/v1"
export CODEWHALE_MODEL="deepseek-v4-pro"
export OPENAI_API_KEY="replace-with-opencodego-or-gateway-key"

# Optional runtime behavior.
export CODEWHALE_ALLOW_SHELL=true
EOF

cat > "$PKG_DIR/examples/config.opencodego.toml" <<'EOF'
# ~/.codewhale/config.toml example for OpenCodeGo or any OpenAI-compatible gateway.

provider = "openai"
default_text_model = "deepseek-v4-pro"
allow_shell = true

[providers.openai]
base_url = "http://127.0.0.1:8000/v1"
api_key = "replace-with-opencodego-or-gateway-key"
model = "deepseek-v4-pro"
EOF

cat > "$PKG_DIR/install.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

PREFIX="${PREFIX:-$HOME/.local}"
BINDIR="${BINDIR:-$PREFIX/bin}"
ROOT="$(cd "$(dirname "$0")" && pwd)"

mkdir -p "$BINDIR"
install -m 0755 "$ROOT/bin/codewhale" "$BINDIR/codewhale"
install -m 0755 "$ROOT/bin/codew" "$BINDIR/codew"
install -m 0755 "$ROOT/bin/codewhale-tui" "$BINDIR/codewhale-tui"

echo "Installed CodeWhale binaries to $BINDIR"
if ! printf '%s' "$PATH" | tr ':' '\n' | grep -qx "$BINDIR"; then
  echo "Add this to your shell profile if needed:"
  echo "  export PATH=\"$BINDIR:\$PATH\""
fi
echo
"$BINDIR/codewhale" --version || true
echo
echo "Next:"
echo "  mkdir -p ~/.codewhale"
echo "  cp $ROOT/examples/config.opencodego.toml ~/.codewhale/config.toml"
echo "  # edit api_key/base_url/model, then run: codewhale doctor"
EOF
chmod 0755 "$PKG_DIR/install.sh"

cat > "$PKG_DIR/README.distribution.md" <<EOF
# CodeWhale Linux Binary Distribution

Version: ${VERSION}
Target: ${ARCH}

## Install

\`\`\`bash
tar xzf ${PKG_NAME}.tar.gz
cd ${PKG_NAME}
./install.sh
\`\`\`

By default binaries are installed to \`~/.local/bin\`. Override with:

\`\`\`bash
PREFIX=/opt/codewhale sudo -E ./install.sh
\`\`\`

## Configure OpenCodeGo / OpenAI-Compatible Gateway

Use either environment variables:

\`\`\`bash
source examples/opencodego.env.example
codewhale doctor
codewhale
\`\`\`

Or copy the TOML config:

\`\`\`bash
mkdir -p ~/.codewhale
cp examples/config.opencodego.toml ~/.codewhale/config.toml
\`\`\`

Then edit \`~/.codewhale/config.toml\` and set the OpenCodeGo base URL, API key,
and model.

## Included Files

- \`bin/codewhale\`, \`bin/codew\`, \`bin/codewhale-tui\`
- \`npm/codewhale\` wrapper package files
- \`examples/config.opencodego.toml\`
- \`examples/opencodego.env.example\`
- selected docs and service env examples
EOF

(
  cd "$PKG_DIR"
  sha256sum bin/codewhale bin/codew bin/codewhale-tui > checksums/codewhale-binaries-sha256.txt
)

(
  cd "$DIST_ROOT"
  tar czf "$PKG_NAME.tar.gz" "$PKG_NAME"
)
rm -rf "$PKG_DIR"

echo "==> Package created: $DIST_ROOT/$PKG_NAME.tar.gz"
