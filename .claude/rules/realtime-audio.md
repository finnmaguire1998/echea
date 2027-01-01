---
paths:
  - "crates/fq-engine/**"
  - "crates/fq-platform/**"
  - "crates/fq-dsp/**"
  - "crates/fq-devices/**"
---

# Real-time audio code

These rules cover everything reachable from the audio callback or a render worker, including `Drop` code. A block that finishes late is an audible click, so the worst case matters, not the average. Setup code such as `prepare` runs on other threads and may allocate.

**Memory**
- Do not allocate: no `Box::new`, `format!`, `collect`, `to_vec`, or growth of a `Vec`, `String` or map. `push` is only acceptable where the capacity was reserved earlier and is checked first.
- Do not free. Dropping a `Vec`, `Box` or the last `Arc` frees memory. Send old plans and buffers back through the return queue. If that queue is full, keep the value and retry on a later block.
- Thread-local values may allocate on first use.

**Waiting**
- No locks, channels from `std::sync::mpsc`, file or network access, logging or `println!`.
- No unbounded loops. Limit how many messages are handled per block, and never spin without a limit.
- The project owner approved two exceptions, only in `crates/fq-engine/src/workers.rs`. They must be documented beside the code, and workers must run at the same real-time priority as the audio callback.
  - The audio thread may wait without a fixed limit for a render worker to finish a node it has already claimed, because the worker is still using that memory.
  - Any rendering thread may wait without a fixed limit for another to fill a place it has just handed out in the ready list.

**Panics**
- No `unwrap`, `expect` or `assert!`.
- Indexing, `copy_from_slice`, integer division and integer overflow can all panic. Prefer iterators, `get` and explicit wrapping or saturating arithmetic. Index only where the bound was validated earlier, and say where in a comment.
- Validate sizes when a plan is compiled or prepared, not while rendering.

**Sharing between threads**
- Publish data with a `Release` store and read it with an `Acquire` load. `Relaxed` is only for values that stand alone, such as counters and meters.
- Explain each ordering in a comment, and each `unsafe` block with `// SAFETY:`.

**Numbers**
- Denormals, which are numbers extremely close to zero, can make processing many times slower. Turn on flush-to-zero for every audio thread. WebAssembly has no such switch, so feedback paths such as filters and reverbs must also clear tiny values themselves.
- Do not let a NaN or infinity persist in filter or delay state.

**Proof**
- Cover new real-time code with a test that runs it under the allocation guard or RealtimeSanitizer, once those exist in the crate.
