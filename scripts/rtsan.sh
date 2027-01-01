#!/usr/bin/env bash
# Renders with the audio engine under RealtimeSanitizer, which reports calls that
# could make an audio thread wait, such as asking for memory or waiting for a
# lock. Such a wait is heard as a dropout. Run it when crates/fq-engine changes.
# It does not catch everything: on Linux, a lock that happens to be free and a
# short sleep pass.
set -euo pipefail
cd "$(dirname "$0")/.."
# Apps started before Rust was installed may not have it on their PATH.
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"

# Rust carries its own copy of the sanitizer, which saves downloading another,
# but the linker expects a different name for it.
case $(uname -s) in
  Linux) ours=librustc-stable_rt.rtsan.a theirs=libclang_rt.rtsan_linux_$(uname -m).a ;;
  Darwin) ours=librustc-stable_rt.rtsan.dylib theirs=libclang_rt.rtsan_osx_dynamic.dylib ;;
  *) echo "Nothing was checked: RealtimeSanitizer needs Linux or a Mac." >&2 && exit 1 ;;
esac
runtime=$(rustc --print target-libdir)/$ours
if [ ! -f "$runtime" ]; then
  echo "Nothing was checked: this Rust has no RealtimeSanitizer ($runtime)." >&2
  exit 1
fi
build=$PWD/target/rtsan
mkdir -p "$build"
cp "$runtime" "$build/$theirs"

# On Linux the sanitizer needs a symbolizer to name the functions in what it
# finds. Without one it cannot tell the allowed calls below from any other. Some
# systems, GitHub's among them, only have it under its LLVM version.
symbolizer=
if [ "$(uname -s)" = Linux ]; then
  symbolizer=$(command -v llvm-symbolizer ||
    find /usr/bin /usr/lib/llvm-*/bin -name 'llvm-symbolizer*' 2>/dev/null | sort -V | tail -1) || true
  if [ -z "$symbolizer" ]; then
    echo "Nothing was checked: llvm-symbolizer is missing. It comes with LLVM." >&2
    exit 1
  fi
fi

# The two calls that the audio threads are meant to make: giving up their turn
# after waiting for a worker, and waking a worker that is asleep.
printf '%s\n' 'function-name-matches:sched_yield' 'call-stack-contains:futex_wake' >"$build/allowed.txt"

render() {
  RTSAN_ENABLE=1 RTSAN_LIB_PATH=$build/$theirs RTSAN_OPTIONS=suppressions=$build/allowed.txt${symbolizer:+:external_symbolizer_path=$symbolizer} \
    cargo test -p fq-engine --features rtsan --locked --target-dir "$build" --test realtime
}

echo "== Rendering"
if ! render; then
  echo "== Failed. RealtimeSanitizer found a call that could cause a dropout, or could not run." >&2
  exit 1
fi

# A check that cannot fail proves nothing, so now ask for memory on purpose.
echo "== Asking for memory in the audio code on purpose. This must be reported."
if report=$(FQ_RTSAN_FAULT=1 render 2>&1); then
  echo "Nothing was checked: RealtimeSanitizer let the request through." >&2
  exit 1
fi
if ! grep -q 'unsafe function `malloc`' <<<"$report"; then
  printf '%s\n' "$report" >&2
  echo "Nothing was checked: it failed without reporting the request." >&2
  exit 1
fi
echo "Reported, as it should be."
echo "RealtimeSanitizer found no problems."
