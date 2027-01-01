# 6. Few dependencies, each justified

**Status:** accepted, December 2026

**Decision:** we write everything that makes this a music studio: engine, sound processing, devices, document, file format and widgets. We use a library only for:

1. bindings to an operating system
2. hardware abstraction, such as the GPU
3. standards where a home-made version would serve users worse, such as international text, compressed audio decoding and screen reader support

**To add one:** state in the pull request what it does, why we should not write it, its licence, and how many further dependencies it brings.

**Enforcement:** `scripts/check.sh` rejects licences incompatible with GPL-3.0-or-later. The current list is in the [architecture](../architecture.md#dependencies).
