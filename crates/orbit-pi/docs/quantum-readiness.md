# Quantum readiness: update signing and TLS

Orbit is a desktop Rust app with no servers and no infrastructure-as-code. The
owned cryptographic surface is therefore small:

1. the release signing key that the in-app updater trusts, and
2. the TLS stack used by `zed-reqwest` for the handful of outbound requests the
   app makes (update feed, artifact download, GitHub metadata, avatars).

This note records what was verified for the "Quantum Readiness Audit (RSA &
Elliptic-Curve Cryptography)" findings, what changed, and what could not be
changed from inside this repository.

## Post-quantum update signatures (findings 1 and 2)

**Verified.** `scripts/appcast.py` signs every release artifact with Ed25519 over
the artifact bytes, and `crates/orbit-pi/src/updater.rs` verifies it against the
public key `build.rs` compiles in. A key compiled into a shipped binary cannot be
rotated for that binary, so an attacker who could forge Ed25519 signatures could
forge an update for every build already installed.

**Changed.** Signing is now hybrid. Every artifact still must carry the Ed25519
signature — that half is unchanged, and old releases keep working — and a build
may additionally trust an ML-DSA-65 (FIPS 204) key:

| Piece | Where |
|---|---|
| Verifier, hybrid policy | `updater.rs` (`verify_artifact_bytes`, `verify_mldsa_bytes`) |
| Compiled-in PQ key | `build.rs` → `ORBIT_UPDATE_MLDSA_PUBLIC_KEY` |
| Feed attribute | `<enclosure … orbit:mldsaSignature="…">` |
| Signer | `scripts/appcast.py` (`openssl pkeyutl`, ML-DSA-65) |

The policy is in one function and is covered by tests:

- Ed25519 is always required.
- If this build trusts an ML-DSA key, the ML-DSA signature is **also** required.
  A feed entry without it is rejected rather than verified with Ed25519 alone, so
  an attacker cannot downgrade a release by stripping the stronger signature.
- If no ML-DSA key is compiled in, verification is exactly what it was before.

An unusable compiled-in ML-DSA key leaves the updater dormant instead of quietly
falling back to Ed25519 alone.

### Provisioning a key

```sh
# Once, on a machine that holds the release keys.
openssl genpkey -algorithm mldsa65 -out orbit-mldsa.pem

# The compiled-in public key is the raw 1952-byte ML-DSA-65 key: the SPKI DER
# wrapper minus its 22-byte header, i.e. its last 1952 bytes.
openssl pkey -in orbit-mldsa.pem -pubout -outform DER | tail -c 1952 | base64
```

Build with `ORBIT_UPDATE_MLDSA_PUBLIC_KEY` set (or add `ORBITMLDsaPublicKey` to
the bundled `Info.plist`), and sign releases with
`ORBIT_UPDATE_MLDSA_PRIVATE_KEY` set (or `--mldsa-key-file`). Signing needs
OpenSSL 3.5+; without an ML-DSA key the script writes an Ed25519-only feed, as
before.

**Order matters.** Sign with ML-DSA *before* shipping a build that trusts the
key. A build with the public key refuses an Ed25519-only feed — that is the
downgrade protection working, and it means a release pipeline that has not been
updated yet will have its updates refused rather than silently accepted.

### What this does not fix

The public key is still compiled into the binary, so it still cannot be rotated
for an already-installed build. Hybrid signing removes the "forge an update with
a quantum computer" path going forward; it does not make a compromised signing
key recoverable. Rotating a trust anchor remains "ship a build that trusts the
new key", which is the same constraint every signed desktop updater has.

## TLS key exchange (finding 3)

**Verified, and not actionable in this repo.** The finding asked to confirm the
provider and move to aws-lc-rs (or rustls 0.23.48+). Both halves were checked
against the pinned dependency graph:

- `Cargo.lock` resolves `rustls 0.23.46` with the **ring** provider and no
  `aws-lc-rs` in the tree at all.
- In rustls 0.23.46 the hybrid ML-KEM groups (`X25519MLKEM768`, and the
  `prefer-post-quantum` default that selects it) live in
  `crypto::aws_lc_rs::kx_group`. They are **not available with ring**, so
  bumping the rustls patch version alone cannot enable post-quantum key
  exchange.
- The provider is not Orbit's to choose. `gpui_http_client` — part of the pinned
  `gpui 0.2.2` — depends on `zed-reqwest` with `rustls-tls-native-roots`, which
  expands to `__rustls-ring`. Feature unification puts ring in the graph
  regardless of what `crates/orbit-pi/Cargo.toml` asks for.
- `zed-reqwest 0.12.15-zed` exposes **no** aws-lc-rs feature; every rustls
  feature it has selects ring.

Switching would mean either forking the `reqwest` that gpui mandates or adding a
second HTTP client, both of which the project rules forbid (one `reqwest`, on
gpui's version). The workable path is the gpui upgrade already tracked in #219;
after it, this finding should be re-checked against whatever TLS stack that
release resolves.

Worth stating plainly: with ring the transport uses classical ECDHE
(X25519/P-256), so an adversary recording update traffic today could decrypt it
later with a quantum computer. Artifact *authenticity* does not depend on the
transport — it is the signature chain above — so that exposure is the metadata
and any future non-signed payload, not the ability to substitute a release.

## Re-checking

```sh
cargo tree -p orbit-pi -i ring          # provider still ring, no aws-lc-rs
rg -n "aws-lc|rustls" crates/orbit-pi/Cargo.toml Cargo.lock
cargo test -p orbit-pi --bin orbit-pi post_quantum
node --test contrib/...                 # unaffected by this change
```
