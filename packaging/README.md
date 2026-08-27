# Packaging boundary

These files implement the Debian/systemd/polkit boundary and can assemble a
reproducible unsigned development `.deb`. They are not yet a signed APT release.

- `air-deviced` runs as the dedicated `infinimesh-air` non-root user.
- `air-agentd` and Happy are user services.
- `air-sysd` is the only root service and exposes structured D-Bus methods.
- polkit refuses inactive and remote subjects and never grants a persistent
  allow-always decision.
- the rollback unit provides a 120-second fail-safe window for future protected
  network activation; activation remains unavailable until its adapter is present.

Build and verification instructions are in `debian/README.md`. The development
package has been installed on Ubuntu 26.04 amd64 and verified to create the
dedicated account, activate the two system services, expose D-Bus health, and
enable the user agent for `graphical-session.target`.

The current `air-sysd` binary owns the production system D-Bus name. The Ubuntu
package, signed third-party component, self-removal, `air_deviced`, and `v2raya`
service operations are connected to transactional workers. Safe NetworkManager
OpenVPN import, read-only network state and the root-only rollback executor are
connected. Protected-route activation and Air nftables rule creation continue to
fail closed with `NotSupported` until the authenticated v2rayA adapter is shipped;
D-Bus reachability and each partial backend are reported separately from overall
mutation readiness.
