/** Runs the engine on the browser's audio thread. */
class SynthProcessor extends AudioWorkletProcessor {
  constructor({ processorOptions: { wasm, notes } }) {
    super();
    const { exports } = new WebAssembly.Instance(new WebAssembly.Module(wasm));
    this.engine = exports;
    this.synth = exports.synth_create(sampleRate);
    // The engine allocates only in `synth_create`, so its memory never moves after this.
    this.samples = new Float32Array(exports.memory.buffer, exports.synth_output(this.synth), 128);
    this.block = 0;
    // Waiting notes, in order. Notes from the page have no block, and play at once.
    this.notes = [...notes];
    this.port.onmessage = ({ data }) => this.notes.push(data);
  }

  process(_inputs, [output]) {
    while (this.notes.length > 0 && this.play(this.notes[0])) this.notes.shift();
    this.engine.synth_render(this.synth);
    for (const channel of output) channel.set(this.samples);
    this.block += 1;
    return true;
  }

  /** Returns false if the note must wait for a later block. */
  play({ block = 0, note, velocity }) {
    if (block > this.block) return false;
    const sent =
      velocity > 0
        ? this.engine.synth_note_on(this.synth, note, velocity)
        : this.engine.synth_note_off(this.synth, note);
    return sent !== 0;
  }
}

registerProcessor("synth", SynthProcessor);
