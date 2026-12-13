#!/bin/sh
# Buduje dist/IgorBrowser-Setup.exe (Linux: apt install mingw-w64 nsis; rustup target add x86_64-pc-windows-gnu)
set -eu
cd "$(dirname "$0")"
T=x86_64-pc-windows-gnu
cargo build --release --target $T
mkdir -p dist
cp target/$T/release/igor-browser.exe dist/IgorBrowser.exe
cp "$(ls -t target/$T/release/build/webview2-com-sys-*/out/x64/WebView2Loader.dll | head -1)" dist/
makensis -V2 -INPUTCHARSET UTF8 installer/igor.nsi
