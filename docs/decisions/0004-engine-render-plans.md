# 4. Immutable render plans

**Status:** accepted, December 2026

**Decision:** the document is the only source of truth. It is compiled into an immutable render plan and handed to the audio thread through a lock-free queue.

**Why:** the audio thread never waits for the interface, and the interface never sees half-updated audio state. The engine can also be tested without a window or a sound card.

**Alternatives:** sharing the document behind locks risks audible dropouts. Sending every edit as an individual message spreads graph logic across two threads.

**Cost:** structural edits rebuild a plan. Device state must be kept separate so that sound continues across a swap.
