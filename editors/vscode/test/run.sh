#!/bin/sh
set -eu
cd "$(dirname "$0")/../../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PATH="$PWD/target/debug:$PATH"
export STITCHFMT_HOST_RESULT="$work/passed"
code --disable-extensions --disable-gpu --user-data-dir="$work/user" --extensions-dir="$work/extensions" \
  --extensionDevelopmentPath="$PWD/editors/vscode" --extensionTestsPath="$PWD/editors/vscode/test/host.js" --new-window --wait
# The launcher can report success when the editor exits before loading the tests.
if [ ! -f "$STITCHFMT_HOST_RESULT" ]; then
  echo "VS Code exited without completing the extension host checks." >&2
  exit 1
fi
