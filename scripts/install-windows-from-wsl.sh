#!/usr/bin/env bash
# From WSL, builds Libreta for Windows, for Windows apps that can't reach WSL. Page edits need a rerun.
# Needs the MinGW compiler (`sudo apt install gcc-mingw-w64-x86-64`) and `rustup target add x86_64-pc-windows-gnu`.
# Usage: scripts/install-windows-from-wsl.sh [windows-folder], defaulting to %USERPROFILE%\dev.
set -euo pipefail

repository="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"

export PATH="${PATH}:${HOME}/.cargo/bin"

if [[ $# -gt 0 ]]; then
  target="$(wslpath -u "$1")"
else
  target="$(wslpath -u "$(cmd.exe /c 'echo %USERPROFILE%' 2>/dev/null | tr -d '\r')")/dev"
fi

# A running Libreta.exe, such as Claude Desktop's, can't be overwritten.
powershell.exe -NoProfile -Command "Get-Process Libreta -ErrorAction SilentlyContinue |
  Where-Object { \$_.Path -like '$(wslpath -w "${target}/libreta")\\*' } | Stop-Process -Force -PassThru |
  Wait-Process -Timeout 10 -ErrorAction SilentlyContinue; exit 0"

(cd "${repository}" && cargo build --release --package libreta-cli --target x86_64-pc-windows-gnu)
mkdir -p "${target}/libreta"
rm -rf "${target}/libreta/interface"
cp -r "${repository}/interface" "${target}/libreta/interface"
cp "${repository}/target/x86_64-pc-windows-gnu/release/libreta.exe" "${target}/libreta/Libreta.exe"
"${target}/libreta/Libreta.exe" --help >/dev/null

echo
echo "Installed $(wslpath -w "${target}/libreta")\\Libreta.exe"
echo "Add $(wslpath -w "${target}/libreta") to the Windows PATH to run libreta from any directory."
