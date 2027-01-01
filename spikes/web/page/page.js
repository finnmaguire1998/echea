import { LIMIT_DB, differenceDb, readScore } from "./compare.js";

const [start, volume, keys, comparison, problem] = [
  "start", "volume", "keys", "comparison", "problem",
].map((id) => document.getElementById(id));

async function load(path) {
  const response = await fetch(path);
  if (!response.ok) throw new Error(`${path} is missing. Run build.sh first.`);
  return response;
}

function report(error) {
  problem.textContent = `Something went wrong: ${error.message || "the audio thread stopped"}`;
}

/** Adds the engine to an audio context. `notes` play at set times. */
async function addSynth(context, notes = []) {
  const wasm = await (await load("synth.wasm")).arrayBuffer();
  await context.audioWorklet.addModule("worklet.js");
  const synth = new AudioWorkletNode(context, "synth", {
    numberOfInputs: 0,
    outputChannelCount: [1],
    processorOptions: { wasm, notes },
  });
  synth.onprocessorerror = report;
  return synth;
}

/** Plays a second of notes silently, and compares it with the native engine. */
async function compare() {
  const context = new OfflineAudioContext(1, 48_000, 48_000);
  const notes = readScore(await (await load("score.txt")).text());
  (await addSynth(context, notes)).connect(context.destination);
  const samples = (await context.startRendering()).getChannelData(0);
  const reference = new Float32Array(await (await load("reference.f32")).arrayBuffer());
  const difference = differenceDb(samples, reference);
  const size = difference === -Infinity ? "none" : `${difference.toFixed(1)} dB`;
  comparison.textContent =
    `${difference < LIMIT_DB ? "Passed" : "Failed"}: difference from the native engine: ` +
    `${size}. The limit is ${LIMIT_DB} dB.`;
}

let context;
let synth;
const held = new Set();

async function begin() {
  start.disabled = true;
  problem.textContent = "";
  if (!context) {
    context = new AudioContext({ latencyHint: "interactive" });
    // Browsers only allow sound that starts during a click, so do not wait first.
    const running = context.resume();
    const gain = new GainNode(context, { gain: volume.valueAsNumber });
    volume.oninput = () => gain.gain.setTargetAtTime(volume.valueAsNumber, gain.context.currentTime, 0.02);
    synth = await addSynth(context);
    synth.onprocessorerror = (error) => {
      report(error);
      reset();
    };
    synth.connect(gain).connect(context.destination);
    context.onstatechange = showState;
    await running;
  } else {
    await context.resume();
  }
  showState();
}

/** Forgets the synth after a failure, so that Start makes a new one. */
function reset() {
  releaseAll();
  if (context) {
    context.onstatechange = null;
    context.close();
  }
  context = undefined;
  synth = undefined;
  showState();
}

/** The system can pause the sound, for example during a call. */
function showState() {
  const running = context?.state === "running";
  start.disabled = running;
  start.textContent = running ? "Running" : "Start";
  for (const key of keys.children) key.disabled = !running;
  if (!running) releaseAll();
}

function press(note) {
  // The synth arrives a little after the context starts running.
  if (!synth || context.state !== "running" || held.has(note)) return;
  held.add(note);
  synth.port.postMessage({ note, velocity: 100 });
  keys.children[note - 60].classList.add("down");
}

function release(note) {
  if (!held.delete(note)) return;
  synth.port.postMessage({ note, velocity: 0 });
  keys.children[note - 60].classList.remove("down");
}

function releaseAll() {
  for (const note of [...held]) release(note);
}

const names = ["C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B", "C"];
const letters = "awsedftgyhujk";
names.forEach((name, i) => {
  const key = document.createElement("button");
  key.className = name.endsWith("♯") ? "sharp" : "";
  key.disabled = true;
  key.append(name, Object.assign(document.createElement("small"), { textContent: letters[i] }));
  key.onpointerdown = (event) => {
    // A context menu would hide the release.
    if (event.button !== 0 || event.ctrlKey) return;
    // Keeps the release coming here, even if the pointer moves off the key.
    key.setPointerCapture(event.pointerId);
    press(60 + i);
  };
  key.onlostpointercapture = () => release(60 + i);
  keys.append(key);
});

/** Goes by the key's position, because Option changes the letter it types. */
function noteOf(event) {
  const i = [...letters].findIndex((letter) => event.code === `Key${letter.toUpperCase()}`);
  return i >= 0 ? 60 + i : undefined;
}

addEventListener("keydown", (event) => {
  // macOS does not say when letters are released while Command is down.
  if (event.key === "Meta") releaseAll();
  const note = noteOf(event);
  if (note && !event.repeat && !event.metaKey && !event.ctrlKey && !event.altKey) press(note);
});
addEventListener("keyup", (event) => {
  release(noteOf(event));
});
addEventListener("blur", releaseAll);

start.onclick = () =>
  begin().catch((error) => {
    report(error);
    if (synth) showState();
    else reset();
  });
compare().catch((error) => {
  comparison.textContent = "Failed: the comparison did not finish.";
  report(error);
});
