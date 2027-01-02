// Runs Echea's own effects on the browser's audio thread. They all share one copy of the code.
let echea;
class Effect extends AudioWorkletProcessor {
  constructor({ processorOptions: { code, kind, bpm, values } }) {
    super();
    echea ??= new WebAssembly.Instance(new WebAssembly.Module(code)).exports;
    this.effect = echea.effect_create(kind, sampleRate);
    // The newest value of each control that has moved since it last made sound.
    this.changes = new Map(values);
    this.bpm = bpm;
    this.at = 0;
    this.on = false;
    this.port.onmessage = ({ data }) => {
      if (data.set) this.changes.set(...data.set);
      if (data.at !== undefined) this.at = data.at;
      // It forgets what it heard the last time it was on.
      if (data.on && !this.on) echea.effect_reset(this.effect);
      if (data.on !== undefined) this.on = data.on;
    };
  }

  // Making another effect can move the memory, so the way into it is looked up again then.
  sides() {
    if (this.memory !== echea.memory.buffer) {
      this.memory = echea.memory.buffer;
      const side = (from, at) => new Float32Array(this.memory, from + at * 512, 128);
      const [input, output] = [echea.effect_input(this.effect), echea.effect_output(this.effect)];
      this.input = [side(input, 0), side(input, 1)];
      this.output = [side(output, 0), side(output, 1)];
    }
  }

  process([heard], [made]) {
    if (!this.on) return true;
    this.sides();
    for (const [control, value] of this.changes) echea.effect_set(this.effect, control, value);
    this.changes.clear();
    for (const side of [0, 1]) {
      if (heard[side]) this.input[side].set(heard[side]);
      else this.input[side].fill(0);
    }
    echea.effect_process(this.effect, this.bpm, (Math.max(0, currentTime - this.at) * this.bpm) / 60);
    for (const side of [0, 1]) made[side].set(this.output[side]);
    return true;
  }
}
registerProcessor('effect', Effect);
