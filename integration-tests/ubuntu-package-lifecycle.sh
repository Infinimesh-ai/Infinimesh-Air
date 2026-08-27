#!/bin/sh
set -eu

usage() {
    echo "usage: $0 PACKAGE.deb" >&2
    exit 2
}

[ "$#" -eq 1 ] || usage
package_input=$1
[ -f "$package_input" ] || { echo "package not found: $package_input" >&2; exit 1; }

for command in apt-get dpkg-query sha256sum stat systemctl; do
    command -v "$command" >/dev/null 2>&1 || {
        echo "required command is unavailable: $command" >&2
        exit 1
    }
done
command -v sudo >/dev/null 2>&1 || { echo "sudo is required" >&2; exit 1; }

package=$(CDPATH= cd -- "$(dirname -- "$package_input")" && pwd)/$(basename -- "$package_input")
package_name=infinimesh-air
identity=/var/lib/infinimesh-air/device/identity.pub
journal=/var/lib/infinimesh-air/update-journal
removed=false

restore_package() {
    if [ "$removed" = true ]; then
        echo "lifecycle test interrupted after removal; reinstalling Air" >&2
        sudo apt-get install -y "$package" >/dev/null 2>&1 || true
    fi
}
trap restore_package EXIT HUP INT TERM

require_installed() {
    dpkg-query -W -f='${db:Status-Abbrev}' "$package_name" 2>/dev/null | grep -q '^ii '
}

require_services() {
    systemctl is-enabled --quiet air-sysd.service
    systemctl is-active --quiet air-sysd.service
    systemctl is-enabled --quiet air-deviced.service
    systemctl is-active --quiet air-deviced.service
    systemctl --global is-enabled --quiet air-agentd.service
    systemctl --user is-active --quiet air-agentd.service
}

require_removed_services() {
    ! systemctl is-active --quiet air-sysd.service 2>/dev/null
    ! systemctl is-active --quiet air-deviced.service 2>/dev/null
    ! systemctl --global is-enabled --quiet air-agentd.service 2>/dev/null
    ! systemctl --user is-active --quiet air-agentd.service 2>/dev/null
}

tree_fingerprint() {
    target=$1
    sudo find "$target" -type f -print0 \
        | sort -z \
        | sudo xargs -0 -r sha256sum \
        | sha256sum \
        | cut -d' ' -f1
}

sudo apt-get install -y "$package" >/dev/null
require_installed
require_services
sudo test -f "$identity"
sudo test -d "$journal"

identity_before=$(sudo sha256sum "$identity" | cut -d' ' -f1)
journal_before=$(tree_fingerprint "$journal")

sudo apt-get install -y --reinstall "$package" >/dev/null
require_installed
require_services
test "$(sudo sha256sum "$identity" | cut -d' ' -f1)" = "$identity_before"
test "$(tree_fingerprint "$journal")" = "$journal_before"

sudo apt-get remove -y "$package_name" >/dev/null
removed=true
! require_installed
require_removed_services
sudo test -f "$identity"
sudo test -d "$journal"
test "$(sudo sha256sum "$identity" | cut -d' ' -f1)" = "$identity_before"
test "$(tree_fingerprint "$journal")" = "$journal_before"

sudo apt-get install -y "$package" >/dev/null
removed=false
require_installed
require_services
test "$(sudo sha256sum "$identity" | cut -d' ' -f1)" = "$identity_before"
test "$(tree_fingerprint "$journal")" = "$journal_before"
test "$(sudo stat -c %a /var/lib/infinimesh-air/device)" = 700
test "$(sudo stat -c %a /var/lib/infinimesh-air/device/identity.key)" = 600

health=$(sudo /usr/lib/infinimesh-air/air-sysd --check)
printf '%s' "$health" | grep -q '"dbus_ready":true'
printf '%s\n' "package lifecycle verification passed: $package"

trap - EXIT HUP INT TERM
