#!/bin/sh
set -eu

[ "$#" -eq 1 ] || { echo "usage: $0 PACKAGE.deb" >&2; exit 2; }
package=$1

dpkg-deb --info "$package" >/dev/null
temporary=$(mktemp -d "${TMPDIR:-/tmp}/infinimesh-air-verify.XXXXXX")
cleanup() {
    case "$temporary" in
        "${TMPDIR:-/tmp}"/infinimesh-air-verify.*) rm -rf -- "$temporary" ;;
    esac
}
trap cleanup EXIT HUP INT TERM

dpkg-deb --extract "$package" "$temporary/root"
dpkg-deb --control "$package" "$temporary/control"

for packaged_file in \
    usr/bin/air-agentd \
    usr/bin/airctl \
    usr/lib/infinimesh-air/air-deviced \
    usr/lib/infinimesh-air/air-sysd \
    usr/lib/systemd/system/air-sysd.service \
    usr/lib/systemd/system/air-network-rollback@.service \
    usr/lib/systemd/system/air-network-rollback@.timer \
    usr/lib/systemd/user/air-agentd.service \
    usr/lib/user-tmpfiles.d/infinimesh-air.conf \
    usr/lib/systemd/user/happy-infinimesh.service \
    usr/share/dbus-1/system.d/com.infinimesh.Air.System.conf \
    usr/share/polkit-1/actions/com.infinimesh.air.policy; do
    test -f "$temporary/root/$packaged_file"
done

for binary in \
    "$temporary/root/usr/bin/air-agentd" \
    "$temporary/root/usr/bin/airctl" \
    "$temporary/root/usr/lib/infinimesh-air/air-deviced" \
    "$temporary/root/usr/lib/infinimesh-air/air-sysd"; do
    file "$binary" | grep -q 'ELF 64-bit LSB.*x86-64'
done

test "$(stat -c %a "$temporary/control/postinst")" = 755
test "$(stat -c %a "$temporary/control/prerm")" = 755
test "$(stat -c %a "$temporary/control/postrm")" = 755
grep -q '^Architecture: amd64$' "$temporary/control/control"
grep -q '^Package: infinimesh-air$' "$temporary/control/control"
grep -q '^start_active_user_agents()' "$temporary/control/postinst"
grep -q 'systemctl --user start air-agentd.service' "$temporary/control/postinst"
grep -q '^stop_active_user_agents()' "$temporary/control/prerm"
grep -q 'systemctl --user stop air-agentd.service' "$temporary/control/prerm"

sysd_unit="$temporary/root/usr/lib/systemd/system/air-sysd.service"
rollback_unit="$temporary/root/usr/lib/systemd/system/air-network-rollback@.service"
deviced_unit="$temporary/root/usr/lib/systemd/system/air-deviced.service"
dbus_xml="$temporary/root/usr/share/dbus-1/interfaces/com.infinimesh.Air.System.xml"

grep -q '^RuntimeDirectory=infinimesh-air-sysd$' "$sysd_unit"
grep -q '^RuntimeDirectoryMode=0700$' "$sysd_unit"
grep -q '^ExecStart=/usr/lib/infinimesh-air/air-sysd --network-rollback %i$' "$rollback_unit"
! grep -q 'airctl network restore' "$rollback_unit"
grep -q '^RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6$' "$deviced_unit"
grep -q '<method name="RegisterOwner">' "$dbus_xml"
grep -q '<method name="GetOwner">' "$dbus_xml"
grep -q '<method name="GetNetworkState">' "$dbus_xml"
grep -q '<method name="ImportOpenVpn">' "$dbus_xml"

echo "package verification passed: $package"
