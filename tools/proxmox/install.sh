#!/bin/sh
# Installs the ToroLights server into a Proxmox container. Run on the Proxmox host,
# from a folder holding torolights-server, torolights.service and the data files.
set -eu

CT="${1:-100}"
DATA=/var/lib/torolights
cd "$(dirname "$0")"

pct exec "$CT" -- sh -c 'id torolights >/dev/null 2>&1 ||
    useradd --system --no-create-home --shell /usr/sbin/nologin torolights'
pct exec "$CT" -- systemctl stop torolights 2>/dev/null || true

pct push "$CT" torolights-server /usr/local/bin/torolights-server --perms 0755
pct push "$CT" torolights.service /etc/systemd/system/torolights.service --perms 0644

pct exec "$CT" -- install -d -o torolights -g torolights -m 0700 "$DATA"
for file in secrets.toml scene.json timers.json; do
    [ -f "$file" ] || continue
    pct push "$CT" "$file" "$DATA/$file" --perms 0600
    pct exec "$CT" -- chown torolights:torolights "$DATA/$file"
done
# The host keeps no copy of the bulb keys or the token.
rm -f secrets.toml

pct exec "$CT" -- systemctl daemon-reload
pct exec "$CT" -- systemctl enable --now torolights
sleep 3
pct exec "$CT" -- systemctl is-active torolights
pct exec "$CT" -- journalctl -u torolights -n 20 --no-pager
