/* The wallet's sounds, drawn with WebAudio (no audio files): a payment received, a payment
   sent, a swap or purchase done, a vault opened, and an error. Short and quiet; all of them,
   or each one, can be turned off under Settings. */

export const SOUNDS = ["received", "sent", "swap", "vault", "error"];
let prefs = { on: true, received: true, sent: true, swap: true, vault: true, error: true };
let ctx = null;

export function setSoundPrefs(p) { prefs = Object.assign({}, prefs, p || {}); }
export const soundPrefs = () => Object.assign({}, prefs);

function audio() {
  if (!ctx) {
    try { ctx = new AudioContext(); } catch (e) { return null; }
  }
  if (ctx.state === "suspended") ctx.resume().catch(() => {});
  return ctx;
}
// The browser lets a page make sound once the person has interacted with it.
for (const type of ["pointerdown", "keydown"]) {
  addEventListener(type, (ev) => { if (ev.isTrusted && prefs.on && (!ctx || ctx.state === "suspended")) audio(); }, { capture: true, passive: true });
}

/* One soft note: frequency glide f0 -> f1, at time t (s from now), for d seconds. */
function note(c, out, { f0, f1 = f0, t = 0, d = 0.18, type = "sine", gain = 0.18, attack = 0.012 }) {
  const o = c.createOscillator(), g = c.createGain(), at = c.currentTime + t;
  o.type = type;
  o.frequency.setValueAtTime(f0, at);
  if (f1 !== f0) o.frequency.exponentialRampToValueAtTime(f1, at + d);
  g.gain.setValueAtTime(0.0001, at);
  g.gain.exponentialRampToValueAtTime(gain, at + attack);
  g.gain.exponentialRampToValueAtTime(0.0001, at + d);
  o.connect(g).connect(out);
  o.start(at);
  o.stop(at + d + 0.05);
}

const SHAPES = {
  // The same rising and falling intervals as the desktop wallet.
  received: (c, o) => {
    note(c, o, { f0: 659.25, d: .26 });
    note(c, o, { f0: 987.77, t: .085, d: .34, gain: .15 });
    note(c, o, { f0: 1318.51, t: .185, d: .54, gain: .12 });
    note(c, o, { f0: 659.25, t: .185, d: .5, gain: .07 });
  },
  sent: (c, o) => {
    note(c, o, { f0: 783.99, d: .24 });
    note(c, o, { f0: 587.33, t: .085, d: .28, gain: .15 });
    note(c, o, { f0: 392, t: .17, d: .44, gain: .16 });
    note(c, o, { f0: 783.99, t: .17, d: .4, gain: .07 });
  },
  // A bright three-note chord rising.
  swap: (c, o) => { [523.25, 659.25, 783.99, 1046.5].forEach((f, i) => note(c, o, { f0: f, t: i * 0.075, d: 0.36 - i * 0.03, gain: 0.12 })); },
  // A low lock opening: two soft clicks and a warm tone.
  vault: (c, o) => { note(c, o, { f0: 220, d: 0.07, type: "square", gain: 0.05 }); note(c, o, { f0: 330, t: 0.08, d: 0.07, type: "square", gain: 0.05 }); note(c, o, { f0: 392, t: 0.16, d: 0.42, gain: 0.14 }); },
  // Two low falling notes, never harsh.
  error: (c, o) => { note(c, o, { f0: 196, d: 0.16, type: "triangle", gain: 0.16 }); note(c, o, { f0: 164.81, t: 0.15, d: 0.26, type: "triangle", gain: 0.16 }); },
};

/* Plays a sound if sounds are on (`force`: the preview under Settings plays it anyway). */
export function sound(name, force) {
  if (!SHAPES[name]) return;
  if (!force && (!prefs.on || prefs[name] === false)) return;
  if (document.hidden && !force) return;
  const c = audio();
  if (!c) return;
  const out = c.createGain();
  out.gain.value = 0.9;
  out.connect(c.destination);
  try { SHAPES[name](c, out); } catch (e) {}
}
