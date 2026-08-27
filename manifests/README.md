# Compatibility manifests

`compatibility.example.json` is a schema and review fixture, not a release
manifest. Every component is disabled and placeholder hashes are intentionally
invalid for distribution.

A release pipeline must:

1. validate the upstream component on the Ubuntu 26.04 x86_64 reference image;
2. freeze an immutable official URL or full Git commit;
3. compute the downloaded artifact SHA-256;
4. increment `release_epoch` monotonically;
5. JCS-normalize the `manifest` object and sign it with the offline Ed25519 release
   key;
6. publish the envelope containing `manifest` and base64 `signature`.

The repository provides an offline signer. The private key must be owned by the
signing user and have no group/other permissions; existing outputs are never
overwritten:

```sh
cargo run -p air-manifest --bin air-manifest -- sign \
  release/compatibility.json \
  --private-key /secure/offline/compatibility-ed25519.key \
  --output release/compatibility.signed.json \
  --public-key-output release/compatibility-ed25519.pub
```

`packaging/debian/build-package.sh` verifies this envelope again before including
it in a release package. The signing tool does not generate or escrow release
keys.

Air APT packages continue to use APT Release signatures. The compatibility
manifest does not replace Debian repository verification.

## Ubuntu Codex and Claude release candidate

`ubuntu-26.04-amd64.release-candidate.json` is a valid, unsigned candidate that
pins the official Ubuntu x86_64 artifacts for the ChatGPT/Codex desktop app,
Codex CLI, and Claude Code. It intentionally omits provider credentials and
optional applications whose immutable Ubuntu artifacts have not been approved.
Missing or disabled optional components are reported as unavailable and do not
block installation.

Before packaging it, rerun the Ubuntu 26.04 reference-image validation, advance
the epoch if needed, then sign it with the offline command above. Do not ship the
unsigned JSON or substitute a mutable `latest` URL.
