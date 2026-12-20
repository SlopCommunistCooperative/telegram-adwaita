#!/bin/bash
set -euo pipefail
umask 022
version=$(dpkg-parsechangelog -S Version)
arch=$(dpkg --print-architecture)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
pkg=$tmp/telegram-adwaita
lib=$pkg/usr/lib/telegram-adwaita
doc=$pkg/usr/share/doc/telegram-adwaita
bin=$pkg/usr/bin/telegram-adwaita

meson install -C _build --no-rebuild --destdir "$pkg"
# Rebuild the installed bundle with libadwaita's dark and high-contrast variants.
python3 debian/styles.py "$tmp"
glib-compile-resources "$tmp/resources.gresource.xml" --sourcedir="$tmp" \
    --sourcedir=_build/data/resources --sourcedir=data/resources \
    --target="$pkg/usr/share/telegram-adwaita/resources.gresource"
install -d "$lib" "$doc" "$pkg/DEBIAN" dist
install -m644 "$LOCAL_TDLIB_PATH/lib/libtdjson.so.1.8.61" "$lib/"
ln -s libtdjson.so.1.8.61 "$lib/libtdjson.so"
strip --strip-unneeded "$bin" "$lib/libtdjson.so.1.8.61"
patchelf --set-rpath /usr/lib/telegram-adwaita "$bin"
patchelf --remove-rpath "$lib/libtdjson.so.1.8.61"
install -m644 COPYING "$doc/copyright"
install -m644 /usr/share/common-licenses/BSL-1.0 "$doc/TDLib-license"
gzip -9nc debian/changelog > "$doc/changelog.Debian.gz"

dpkg-shlibdeps -l"$lib" -S"$pkg" -T"$tmp/substvars" "$bin" "$lib/libtdjson.so.1.8.61"
dpkg-gencontrol -P"$pkg" -T"$tmp/substvars" -f"$tmp/files"
dpkg-deb --root-owner-group --build "$pkg" "dist/telegram-adwaita_${version}_${arch}.deb"
