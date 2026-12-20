#!/bin/bash
# Use the same TDLib version as tdlib-rs's default download feature.
set -euo pipefail
case "$(dpkg --print-architecture)" in
    amd64) cpu=x86_64; sha=997069633f54306ada33776d2c4a530017d2e7325a22e0f12701d52438c37383 ;;
    arm64) cpu=aarch64; sha=1c9ef54dd34ca5a4053e22853aad763eda80b4188e5a2b22beaa1fa715efbc0a ;;
    *) exit 1 ;;
esac
archive="tdlib-1.8.61-linux-$cpu.zip"
curl --fail --location --retry 4 -o "$archive" \
    "https://github.com/FedericoBruzzone/tdlib-rs/releases/download/v1.4.0/$archive"
echo "$sha  $archive" | sha256sum --check -
mkdir -p "$LOCAL_TDLIB_PATH/lib/pkgconfig"
cd "$LOCAL_TDLIB_PATH/lib"
unzip -p "$OLDPWD/$archive" tdlib/lib/libtdjson.so.1.8.61 > libtdjson.so.1.8.61
ln -sf libtdjson.so.1.8.61 libtdjson.so
echo 'Version: 1.8.61' > pkgconfig/tdjson.pc
readelf -d libtdjson.so.1.8.61 | grep -E 'SONAME|NEEDED'
