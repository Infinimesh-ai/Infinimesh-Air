# Debian package build

Build release binaries on Ubuntu 26.04 x86_64, then assemble and verify the
package without downloading or executing external scripts:

```sh
cargo build --workspace --release --locked
packaging/debian/build-package.sh \
  --binary-dir target/release \
  --output-dir dist \
  --compatibility-manifest release/compatibility.signed.json \
  --compatibility-public-key release/compatibility-ed25519.pub
packaging/debian/verify-package.sh dist/infinimesh-air_0.1.0_amd64.deb
```

The two compatibility arguments may be omitted only for a foundation-only
development build. They must be supplied together, and the builder verifies the
signature before packaging.

For the Codex and Claude-capable Ubuntu candidate, validate and offline-sign
`manifests/ubuntu-26.04-amd64.release-candidate.json` first, then pass the
resulting signed envelope and raw public key to the two compatibility arguments.
The package builder deliberately does not accept the unsigned candidate.

The package installs the four Air binaries, system and user services, D-Bus
policy and activation metadata, and polkit policy. `postinst` creates the
dedicated non-login `infinimesh-air` account and private package/network journals,
starts the two system services, and globally enables `air-agentd` for supported
desktop users. When installation occurs inside an already active local Wayland or
X11 desktop session, `postinst` starts that user's Agent immediately; removal
stops active user Agents before deleting the binary. Package verification also
checks the owner/network D-Bus methods,
private `air-sysd` runtime directory and root-only rollback worker contract.

Installing this development package directly with `apt install ./...deb` is a
test workflow. Production distribution still requires the signed Infinimesh
APT repository and a release signature/checksum publication pipeline.

After installation on a disposable Ubuntu 26.04 validation node, exercise the
complete package maintenance lifecycle with:

```sh
integration-tests/ubuntu-package-lifecycle.sh \
  dist/infinimesh-air_0.1.0_amd64.deb
```

The test verifies same-version reinstall, service activation, remove-time service
shutdown, preservation of the device identity and package journal, and recovery
after reinstall. It removes and reinstalls the package, so it must only be run on
a designated test node.
