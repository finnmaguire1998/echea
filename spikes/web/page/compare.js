/** The browser must match the native engine more closely than this. */
export const LIMIT_DB = -120;

/** Reads `score.txt` into the notes that the worklet plays. */
export function readScore(text) {
  const lines = text.trim().split("\n").filter((line) => !line.startsWith("#"));
  return lines.map((line) => {
    const [block, note, velocity] = line.split(" ").map(Number);
    return { block, note, velocity };
  });
}

/** The largest difference between two sounds, compared with the loudest sample. */
export function differenceDb(samples, reference) {
  if (samples.length !== reference.length) throw new Error("the lengths differ");
  let peak = 0;
  let difference = 0;
  for (let i = 0; i < reference.length; i++) {
    peak = Math.max(peak, Math.abs(reference[i]));
    difference = Math.max(difference, Math.abs(samples[i] - reference[i]));
  }
  if (!(peak > 0)) throw new Error("the reference is silent");
  if (!Number.isFinite(difference)) throw new Error("some samples are not numbers");
  return 20 * Math.log10(difference / peak);
}
