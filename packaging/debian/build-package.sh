#!/bin/sh
set -eu

usage() {
    echo "usage: $0 --binary-dir DIRECTORY --output-dir DIRECTORY [--version VERSION] [--compatibility-manifest FILE --compatibility-public-key FILE]" >&2
    exit 2
}

binary_dir=
output_dir=
version=
compatibility_manifest=
compatibility_public_key=

while [ "$#" -gt 0 ]; do
    case "$1" in
        --binary-dir)
            [ "$#" -ge 2 ] || usage
            binary_dir=$2
            shift 2
            ;;
        --output-dir)
            [ "$#" -ge 2 ] || usage
            output_dir=$2
            shift 2
            ;;
        --version)
            [ "$#" -ge 2 ] || usage
            version=$2
            shift 2
            ;;
        --compatibility-manifest)
            [ "$#" -ge 2 ] || usage
            compatibility_manifest=$2
            shift 2
            ;;
        --compatibility-public-key)
            [ "$#" -ge 2 ] || usage
            compatibility_public_key=$2
            shift 2
            ;;
        *) usage ;;
    esac
done

[ -n "$binary_dir" ] || usage
[ -n "$output_dir" ] || usage
if { [ -n "$compatibility_manifest" ] && [ -z "$compatibility_public_key" ]; } || \
   { [ -z "$compatibility_manifest" ] && [ -n "$compatibility_public_key" ]; }; then
    echo "the signed compatibility manifest and public key must be supplied together" >&2
    exit 1
fi
command -v cargo >/dev/null 2>&1 || { echo "cargo is required" >&2; exit 1; }
command -v dpkg-deb >/dev/null 2>&1 || { echo "dpkg-deb is required" >&2; exit 1; }
command -v dpkg >/dev/null 2>&1 || { echo "dpkg is required" >&2; exit 1; }

repo_root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
binary_dir=$(CDPATH= cd -- "$binary_dir" && pwd)
mkdir -p "$output_dir"
output_dir=$(CDPATH= cd -- "$output_dir" && pwd)

architecture=$(dpkg --print-architecture)
[ "$architecture" = amd64 ] || {
    echo "Infinimesh Air packages can only be built for amd64; detected $architecture" >&2
    exit 1
}

if [ -z "$version" ]; then
    version=$(cargo pkgid --manifest-path "$repo_root/Cargo.toml" -p air-sysd | sed 's/.*[@#]//')
fi
case "$version" in
    ''|*[!0-9A-Za-z.+:~_-]*) echo "invalid Debian version: $version" >&2; exit 1 ;;
esac

for binary in air-agentd air-deviced air-sysd airctl; do
    [ -x "$binary_dir/$binary" ] || {
        echo "missing executable: $binary_dir/$binary" >&2
        exit 1
    }
done

stage=$(mktemp -d "${TMPDIR:-/tmp}/infinimesh-air-package.XXXXXX")
cleanup() {
    case "$stage" in
        "${TMPDIR:-/tmp}"/infinimesh-air-package.*) rm -rf -- "$stage" ;;
    esac
}
trap cleanup EXIT HUP INT TERM

install -d -m 0755 \
    "$stage/DEBIAN" \
    "$stage/usr/bin" \
    "$stage/usr/lib/infinimesh-air" \
    "$stage/usr/lib/systemd/system" \
    "$stage/usr/lib/systemd/user" \
    "$stage/usr/lib/user-tmpfiles.d" \
    "$stage/usr/share/dbus-1/system.d" \
    "$stage/usr/share/dbus-1/system-services" \
    "$stage/usr/share/dbus-1/interfaces" \
    "$stage/usr/share/polkit-1/actions" \
    "$stage/usr/share/polkit-1/rules.d" \
    "$stage/usr/share/infinimesh-air/compatibility" \
    "$stage/usr/share/doc/infinimesh-air"

sed "s/@VERSION@/$version/g" "$repo_root/packaging/debian/control.in" >"$stage/DEBIAN/control"
install -m 0755 "$repo_root/packaging/debian/postinst" "$stage/DEBIAN/postinst"
install -m 0755 "$repo_root/packaging/debian/prerm" "$stage/DEBIAN/prerm"
install -m 0755 "$repo_root/packaging/debian/postrm" "$stage/DEBIAN/postrm"

install -m 0755 "$binary_dir/air-agentd" "$stage/usr/bin/air-agentd"
install -m 0755 "$binary_dir/airctl" "$stage/usr/bin/airctl"
install -m 0755 "$binary_dir/air-deviced" "$stage/usr/lib/infinimesh-air/air-deviced"
install -m 0755 "$binary_dir/air-sysd" "$stage/usr/lib/infinimesh-air/air-sysd"

install -m 0644 "$repo_root/packaging/systemd/air-deviced.service" "$stage/usr/lib/systemd/system/air-deviced.service"
install -m 0644 "$repo_root/packaging/systemd/air-sysd.service" "$stage/usr/lib/systemd/system/air-sysd.service"
install -m 0644 "$repo_root/packaging/systemd/air-network-rollback@.service" "$stage/usr/lib/systemd/system/air-network-rollback@.service"
install -m 0644 "$repo_root/packaging/systemd/air-network-rollback@.timer" "$stage/usr/lib/systemd/system/air-network-rollback@.timer"
install -m 0644 "$repo_root/packaging/systemd/air-agentd.service" "$stage/usr/lib/systemd/user/air-agentd.service"
install -m 0644 "$repo_root/packaging/systemd/happy-infinimesh.service" "$stage/usr/lib/systemd/user/happy-infinimesh.service"
install -m 0644 "$repo_root/packaging/tmpfiles/infinimesh-air.conf" "$stage/usr/lib/user-tmpfiles.d/infinimesh-air.conf"

if [ -n "$compatibility_manifest" ]; then
    "$binary_dir/airctl" manifest verify "$compatibility_manifest" \
        --public-key "$compatibility_public_key" --minimum-epoch 0 >/dev/null
    install -m 0644 "$compatibility_manifest" \
        "$stage/usr/share/infinimesh-air/compatibility/compatibility.signed.json"
    install -m 0644 "$compatibility_public_key" \
        "$stage/usr/share/infinimesh-air/compatibility/compatibility-ed25519.pub"
fi

install -m 0644 "$repo_root/packaging/dbus/com.infinimesh.Air.System.conf" "$stage/usr/share/dbus-1/system.d/com.infinimesh.Air.System.conf"
install -m 0644 "$repo_root/packaging/dbus/com.infinimesh.Air.System.service" "$stage/usr/share/dbus-1/system-services/com.infinimesh.Air.System.service"
install -m 0644 "$repo_root/packaging/dbus/com.infinimesh.Air.System.xml" "$stage/usr/share/dbus-1/interfaces/com.infinimesh.Air.System.xml"
install -m 0644 "$repo_root/packaging/polkit/com.infinimesh.air.policy" "$stage/usr/share/polkit-1/actions/com.infinimesh.air.policy"
install -m 0644 "$repo_root/packaging/polkit/50-infinimesh-air.rules" "$stage/usr/share/polkit-1/rules.d/50-infinimesh-air.rules"
install -m 0644 "$repo_root/README.md" "$stage/usr/share/doc/infinimesh-air/README.md"
install -m 0644 "$repo_root/docs/implementation-status.md" "$stage/usr/share/doc/infinimesh-air/implementation-status.md"

if [ -n "${SOURCE_DATE_EPOCH:-}" ]; then
    find "$stage" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
fi

package="$output_dir/infinimesh-air_${version}_${architecture}.deb"
dpkg-deb --root-owner-group -Zxz --build "$stage" "$package"
(cd "$output_dir" && sha256sum "$(basename "$package")") >"$package.sha256"
printf '%s\n' "$package"
