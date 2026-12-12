# GENORYN Exchange SDK (beta)

Accept and pay out GNR on an exchange's **own** node and wallet: deposits credited by
memo reference after N confirmations (fail-closed, reorganisation-aware), withdrawals with
payment proofs, verification of customers' payment proofs, and an optional off-chain
sender check. Wallets stay private; GENORYN is not changed in any way.

Status: beta, not production-ready until an independent security review.
Licence: MIT OR Apache-2.0.

- [Quick start and API](docs/README.md)
- [Security report](docs/SECURITY.md)
- [Compatibility](docs/COMPATIBILITY.md)
- [Privacy threat model](docs/PRIVACY-THREAT-MODEL.md)
- [Limitations](docs/LIMITATIONS.md)

This folder is its own Cargo workspace; the GENORYN workspace does not build it, and
deleting it changes nothing in GENORYN.
