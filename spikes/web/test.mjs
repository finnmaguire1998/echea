// Runs the page's audio code outside a browser. Run `build.sh` first.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";

const site = new URL("../../target/web/", import.meta.url);
const wasm = await readFile(new URL("synth.wasm", site));
const reference = new Float32Array(
  new Uint8Array(await readFile(new URL("reference.f32", site))).buffer,
);

// The parts of a browser's audio thread that the worklet uses.
let Processor;
globalThis.sampleRate = 48_000;
globalThis.AudioWorkletProcessor = class {
  port = {};
};
globalThis.registerProcessor = (_name, processor) => (Processor = processor);
await import(new URL("worklet.js", site));
const { LIMIT_DB, differenceDb, readScore } = await import(new URL("compare.js", site));

function render(processor, blocks) {
  const samples = new Float32Array(blocks * 128);
  for (let block = 0; block < blocks; block++) {
    const output = samples.subarray(block * 128, (block + 1) * 128);
    assert.equal(processor.process([], [[output]]), true);
  }
  return samples;
}

test("the engine needs nothing from the browser", () => {
  assert.deepEqual(WebAssembly.Module.imports(new WebAssembly.Module(wasm)), []);
});

test("one second matches the native engine", async (t) => {
  const notes = readScore(await readFile(new URL("score.txt", site), "utf8"));
  const samples = render(new Processor({ processorOptions: { wasm, notes } }), 375);
  const difference = differenceDb(samples, reference);
  t.diagnostic(`largest difference: ${difference.toFixed(1)} dB`);
  assert.ok(difference < LIMIT_DB);
});

test("keys pressed while audio is paused all arrive", () => {
  const processor = new Processor({ processorOptions: { wasm, notes: [] } });
  const send = (note, velocity) => processor.port.onmessage({ data: { note, velocity } });
  // Far more than the engine can queue for one block.
  for (let i = 0; i < 500; i++) {
    send(60, 100);
    send(60, 0);
  }
  send(72, 100);
  assert.ok(render(processor, 100).subarray(-128).some((sample) => sample !== 0));
  send(72, 0);
  assert.ok(render(processor, 100).subarray(-128).every((sample) => sample === 0));
});

test("the comparison notices problems", () => {
  const tone = Float32Array.from({ length: 100 }, (_, i) => Math.sin(i));
  const at = (gain) => differenceDb(tone.map((s) => s * gain), tone);
  assert.equal(at(1), -Infinity);
  assert.ok(Math.abs(at(1.001) + 60) < 0.1);
  assert.throws(() => differenceDb(tone.subarray(1), tone));
  assert.throws(() => differenceDb(tone.fill(0), tone));
  assert.throws(() => differenceDb(Float32Array.of(NaN), Float32Array.of(1)));
});
