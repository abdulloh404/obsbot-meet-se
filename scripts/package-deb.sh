#!/bin/sh
set -eu
umask 022

if [ "$#" -ne 3 ]; then
    printf 'Usage: %s SOURCE_DIR VERSION OUTPUT_DIR\n' "$0" >&2
    exit 2
fi

source_dir=$1
version=$2
output_dir=$3
package_name=obsbot-meet-se
app_id=io.github.obsbot_meet_se
binary="$source_dir/target/release/$package_name"
architecture=$(dpkg --print-architecture)
dpkg --validate-version "$version"

case "$architecture" in
    amd64) expected_machine='Advanced Micro Devices X86-64' ;;
    arm64) expected_machine=AArch64 ;;
    *)
        printf 'Unsupported package architecture: %s\n' "$architecture" >&2
        exit 1
        ;;
esac

elf_header=$(LC_ALL=C readelf -h -- "$binary")
machine=$(printf '%s\n' "$elf_header" | sed -n 's/^[[:space:]]*Machine:[[:space:]]*//p')
if [ "$machine" != "$expected_machine" ]; then
    printf 'ELF architecture %s does not match package architecture %s\n' "$machine" "$architecture" >&2
    exit 1
fi

mkdir -p -- "$output_dir"
work_dir=$(mktemp -d -- "$output_dir/.package-deb.XXXXXXXX")
trap 'rm -rf -- "$work_dir"' EXIT
trap 'exit 1' HUP INT TERM
package_root="$work_dir/package"
icon_dir=/usr/share/icons/hicolor
icon_path="$icon_dir/scalable/apps/$app_id.svg"

install -d "$work_dir/debian" "$package_root/DEBIAN" "$package_root/usr/share/applications"
install -Dm755 "$binary" "$package_root/usr/bin/$package_name"
install -Dm644 "$source_dir/assets/icon/icon.svg" "$package_root$icon_path"
install -Dm644 "$source_dir/assets/icon/icon.png" "$package_root$icon_dir/512x512/apps/$app_id.png"
install -Dm644 "$source_dir/README.md" "$package_root/usr/share/doc/$package_name/README.md"
sed -e "s|^Exec=.*|Exec=/usr/bin/$package_name|" -e "s|^Icon=.*|Icon=$icon_path|" \
    "$source_dir/$app_id.desktop" > "$package_root/usr/share/applications/$app_id.desktop"

printf 'Source: %s\n\nPackage: %s\nArchitecture: any\n' "$package_name" "$package_name" > "$work_dir/debian/control"
substvars=$(cd "$work_dir" && dpkg-shlibdeps -O "-epackage/usr/bin/$package_name")
dependencies=${substvars#shlibs:Depends=}
if [ -z "$dependencies" ] || [ "$dependencies" = "$substvars" ]; then
    printf 'Could not determine shared library dependencies for %s\n' "$package_name" >&2
    exit 1
fi
if [ -f "$source_dir/frontend/package-lock.json" ]; then
    dependencies="$dependencies, ffmpeg"
fi

cat > "$package_root/DEBIAN/control" <<EOF
Package: $package_name
Version: $version
Architecture: $architecture
Maintainer: abdulloh404 <119023620+abdulloh404@users.noreply.github.com>
Section: video
Priority: optional
Depends: $dependencies, hicolor-icon-theme, librsvg2-common
Homepage: https://github.com/abdulloh404/obsbot-meet-se
Description: Desktop settings for the OBSBOT Meet SE camera
 Adjust camera settings through V4L2 and the OBSBOT UVC extension in a
 desktop application with system tray support.
EOF

archive="${package_name}_${version}_${architecture}.deb"
dpkg-deb --root-owner-group --build "$package_root" "$work_dir/$archive"
mv -- "$work_dir/$archive" "$output_dir/$archive"
