// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Makes the alarms of the desktop app: WAV files, 16-bit mono PCM, computed from the notes
// below. After changing one, run the recipe and commit what it changes:
//
//     just sounds
//
// The sounds are original work, made only of the sine waves described here: no recording,
// sample or sound of anyone else is in them, so they have the project's license.

import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

/** Where the app embeds the sounds from (apps/desktop/src-tauri/src/alarm.rs). */
export const SOUNDS_FOLDER = fileURLToPath(
  new URL("../apps/desktop/src-tauri/sounds", import.meta.url),
);

/** Samples a second: more than twice the highest partial below, about 8.5 kHz. */
const RATE = 22_050;

/** A partial that keeps its volume until the note ends. */
const STEADY = Infinity;

/**
 * What a note is made of: sine waves, each `[ratio, volume, decay]`, with its frequency as a
 * multiple of the note's, its volume, and the seconds it takes to fall to 37 % of it.
 * `fadeIn` and `fadeOut`, in seconds, are how each note starts and ends without a click.
 */
const INSTRUMENTS = {
  // A small steel bell: its partials are far apart and not multiples of one frequency. The
  // pairs a little apart make it shimmer, the short ones on top are the hammer's strike, and
  // the one below the bell's own note is the clock's case.
  alarmBell: {
    partials: [
      [0.43, 0.22, 0.018],
      [1, 1, 0.13],
      [1.006, 0.45, 0.13],
      [1.73, 0.18, 0.06],
      [2.62, 0.6, 0.06],
      [2.637, 0.25, 0.06],
      [4.21, 0.4, 0.022],
    ],
    fadeIn: 0.0012,
    fadeOut: 0.1,
  },
  // A bigger brass bell with a felt hammer: lower, with less on top and a rounder start.
  softAlarmBell: {
    partials: [
      [0.5, 0.3, 0.05],
      [1, 1, 0.16],
      [1.005, 0.35, 0.16],
      [1.73, 0.16, 0.08],
      [2.62, 0.22, 0.05],
      [4.21, 0.06, 0.02],
    ],
    fadeIn: 0.004,
    fadeOut: 0.15,
  },
  chime: {
    partials: [
      [1, 1, 0.55],
      [2, 0.25, 0.3],
      [3, 0.08, 0.15],
    ],
    fadeIn: 0.008,
    fadeOut: 0.3,
  },
  // The partials of a church bell, which aren't multiples of one frequency: hum, prime,
  // minor third, fifth, octave and two above it. The pairs a little apart make it waver.
  bell: {
    partials: [
      [0.5, 0.5, 1.3],
      [1, 0.8, 0.9],
      [1.003, 0.3, 0.9],
      [1.2, 0.55, 0.7],
      [1.5, 0.25, 0.5],
      [2, 0.7, 0.55],
      [2.006, 0.25, 0.55],
      [2.67, 0.2, 0.25],
      [4.1, 0.1, 0.12],
    ],
    fadeIn: 0.004,
    fadeOut: 0.8,
  },
  // A marimba's bar is tuned so that its second partial is two octaves up.
  marimba: {
    partials: [
      [1, 1, 0.16],
      [4, 0.25, 0.05],
      [9.2, 0.06, 0.015],
    ],
    fadeIn: 0.003,
    fadeOut: 0.1,
  },
  digital: {
    partials: [
      [1, 1, STEADY],
      [3, 0.18, STEADY],
    ],
    fadeIn: 0.006,
    fadeOut: 0.02,
  },
};

/** `frequency` in hertz, `start` and `length` in seconds, `volume` relative to the other notes. */
const note = (frequency, start, length, volume = 1) => ({ frequency, start, length, volume });

/** Numbers from 0 to 1 that look random and are the same on every run (mulberry32). */
function random(seed) {
  let state = seed;
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let mixed = Math.imul(state ^ (state >>> 15), state | 1);
    mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), mixed | 61);
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 2 ** 32;
  };
}

/**
 * A hammer that strikes `bells` (their frequencies) in turn, `rate` times a second, from
 * `start` and for `seconds`, each strike ringing for `length`. As in a real clock, no two
 * strikes are quite the same: exact repeats would sound like a buzzer.
 */
function ring({ bells, rate, start, seconds, length, seed }) {
  const next = random(seed);
  return Array.from({ length: Math.round(seconds * rate) }, (_, i) => {
    const late = (next() * 0.06) / rate;
    const volume = 0.85 + 0.15 * next();
    return note(bells[i % bells.length], start + i / rate + late, length, volume);
  });
}

/** The two bells and the hammer of the classic alarm clock. */
const CLASSIC_CLOCK = { bells: [1900, 2020], rate: 22, length: 0.45 };

/**
 * The alarms: `seconds` long, with their loudest sample at `peak` of the most a file can
 * hold. The beeps, which don't fade, sound louder than the rest at the same peak.
 */
const SOUNDS = {
  alarm_clock: {
    seconds: 2.4,
    peak: 0.6,
    instrument: INSTRUMENTS.alarmBell,
    notes: ring({ ...CLASSIC_CLOCK, start: 0, seconds: 1.95, seed: 1 }),
  },
  alarm_clock_double: {
    seconds: 2.6,
    peak: 0.6,
    instrument: INSTRUMENTS.alarmBell,
    notes: [
      ...ring({ ...CLASSIC_CLOCK, start: 0, seconds: 0.82, seed: 1 }),
      ...ring({ ...CLASSIC_CLOCK, start: 1.3, seconds: 0.82, seed: 2 }),
    ],
  },
  alarm_clock_soft: {
    seconds: 2.6,
    peak: 0.6,
    instrument: INSTRUMENTS.softAlarmBell,
    notes: ring({ bells: [1080, 1150], rate: 15, length: 0.6, start: 0, seconds: 2, seed: 3 }),
  },
  chime: {
    seconds: 2.2,
    peak: 0.6,
    instrument: INSTRUMENTS.chime,
    // E5, G sharp 5, B5
    notes: [note(659.26, 0, 1.6), note(830.61, 0.22, 1.6), note(987.77, 0.44, 1.76)],
  },
  bell: {
    seconds: 3,
    peak: 0.6,
    instrument: INSTRUMENTS.bell,
    notes: [note(523.25, 0, 3)], // C5
  },
  marimba: {
    seconds: 1.3,
    peak: 0.6,
    instrument: INSTRUMENTS.marimba,
    // G4, C5, E5, G5
    notes: [
      note(392, 0, 0.7),
      note(523.25, 0.16, 0.7),
      note(659.26, 0.32, 0.7),
      note(783.99, 0.48, 0.82),
    ],
  },
  digital: {
    seconds: 1,
    peak: 0.5,
    instrument: INSTRUMENTS.digital,
    // A5, in two pairs
    notes: [
      note(880, 0, 0.12),
      note(880, 0.18, 0.12),
      note(880, 0.6, 0.12),
      note(880, 0.78, 0.12),
    ],
  },
};

/** From 0 to 1, with no corner at either end, as `position` goes from 0 to 1. */
function smooth(position) {
  const inside = Math.min(Math.max(position, 0), 1);
  return (1 - Math.cos(Math.PI * inside)) / 2;
}

/** A sound's samples, from -1 to 1. */
function render({ seconds, peak, instrument, notes }) {
  const samples = new Float64Array(Math.round(seconds * RATE));
  for (const { frequency, start, length, volume: noteVolume } of notes) {
    const first = Math.round(start * RATE);
    const count = Math.min(Math.round(length * RATE), samples.length - first);
    for (let i = 0; i < count; i += 1) {
      const time = i / RATE;
      const left = (count - 1 - i) / RATE;
      const volume =
        noteVolume * smooth(time / instrument.fadeIn) * smooth(left / instrument.fadeOut);
      for (const [ratio, partialVolume, decay] of instrument.partials) {
        samples[first + i] +=
          volume *
          partialVolume *
          Math.exp(-time / decay) *
          Math.sin(2 * Math.PI * frequency * ratio * time);
      }
    }
  }
  const loudest = samples.reduce((most, sample) => Math.max(most, Math.abs(sample)), 0);
  return samples.map((sample) => (sample * peak) / loudest);
}

/** A WAV file, 16-bit mono PCM, with `samples` from -1 to 1. */
function wav(samples) {
  const data = Buffer.alloc(samples.length * 2);
  samples.forEach((sample, i) => data.writeInt16LE(Math.round(sample * 32_767), i * 2));

  const header = Buffer.alloc(44);
  header.write("RIFF", 0, "latin1");
  header.writeUInt32LE(header.length - 8 + data.length, 4);
  header.write("WAVEfmt ", 8, "latin1");
  header.writeUInt32LE(16, 16); // Size of the format
  header.writeUInt16LE(1, 20); // PCM
  header.writeUInt16LE(1, 22); // Channels
  header.writeUInt32LE(RATE, 24);
  header.writeUInt32LE(RATE * 2, 28); // Bytes a second
  header.writeUInt16LE(2, 32); // Bytes a sample
  header.writeUInt16LE(16, 34); // Bits a sample
  header.write("data", 36, "latin1");
  header.writeUInt32LE(data.length, 40);
  return Buffer.concat([header, data]);
}

/** Every sound's file: `[name, content]`. */
export function soundFiles() {
  return Object.entries(SOUNDS).map(([name, sound]) => [`${name}.wav`, wav(render(sound))]);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  mkdirSync(SOUNDS_FOLDER, { recursive: true });
  for (const [name, content] of soundFiles()) {
    writeFileSync(join(SOUNDS_FOLDER, name), content);
  }
}
