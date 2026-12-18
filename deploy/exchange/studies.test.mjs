import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const { build, csv } = createRequire(import.meta.url)("../../design/assets/market-studies.js");
const candle = (close, time, volume = 2) => ({time, open: close, high: close, low: close, close, volume});
const sequence = (n, close = i => i + 1) => Array.from({length: n}, (_, i) => candle(close(i), i * 60));
const near = (a, b) => assert.ok(Math.abs(a - b) < 1e-9, String(a) + " ≠ " + b);

test("SMA and two-sigma bands use the last 20 observed closes and population deviation", () => {
  const bars = build(sequence(21), 60);
  assert.equal(bars[18].sma20, null);
  assert.equal(bars[19].sma20, 10.5);
  assert.equal(bars[20].sma20, 11.5);
  near(bars[19].bbUpper, 10.5 + 2 * Math.sqrt(33.25));
  near(bars[19].bbLower, 10.5 - 2 * Math.sqrt(33.25));
});

test("EMA and MACD use simple-mean seeds and a 9-point signal", () => {
  const bars = build(sequence(35), 60);
  assert.equal(bars[10].ema12, null);
  assert.equal(bars[11].ema12, 6.5);
  assert.equal(bars[24].ema26, null);
  assert.equal(bars[25].ema26, 13.5);
  assert.equal(bars[24].macd, null);
  assert.equal(bars[25].macd, 7);
  assert.equal(bars[32].signal, null);
  assert.equal(bars[33].signal, 7);
  assert.equal(bars[34].histogram, 0);
  const jump = build(sequence(35, i => i < 34 ? 1 : 28), 60).at(-1);
  near(jump.macd, 54 / 13 - 2);
  near(jump.signal, jump.macd / 5);
  near(jump.histogram, .8 * jump.macd);
});

test("Wilder RSI warms after 14 changes, distinguishing rising, flat and falling closes", () => {
  for (const [getClose, expected] of [[i=>i+1,100], [()=>50,50], [i=>80-i,0]]) {
    const bars = build(sequence(16, getClose), 60);
    assert.equal(bars[13].rsi14, null);
    assert.equal(bars[14].rsi14, expected);
  }
  const mixed = build(sequence(16, i => i < 15 ? i + 1 : 13), 60);
  near(mixed.at(-1).rsi14, 100 * 13 / 15);
});

test("Wilder ATR includes the previous close across gaps and the first candle range", () => {
  const rows = sequence(15, () => 20).map(b => ({...b, high: 21, low: 19}));
  rows[14] = candle(30, 14 * 60);
  const bars = build(rows, 60);
  assert.equal(bars[12].atr14, null);
  assert.equal(bars[13].atr14, 2);
  near(bars[14].atr14, (13 * 2 + 10) / 14);
});

test("VWAP weights HLC3, does not invent zero-volume prices and resets at UTC midnight", () => {
  const input = [candle(6, 86220, 0), {...candle(9, 86280, 3), low: 6, high: 15},
                 candle(18, 86340, 1), candle(17, 86400, 0), candle(4, 86460, 1)];
  assert.deepEqual(build(input,60).map(b=>b.vwap),[null,10,12,null,4]);
});

test("sparse data stays sparse, sorted and immutable with no synthetic observations", () => {
  const input = sequence(20);
  input[19].time = 86400;
  input.reverse();
  const expected = structuredClone(input);
  const bars = build(input, 60);
  assert.deepEqual(input, expected);
  assert.equal(bars.length, 20);
  assert.equal(bars[0].time, 0);
  assert.equal(bars[19].gap, true);
  assert.equal(bars[19].sma20, 10.5);
  assert.equal(bars[19].vwap, 20);
});

test("invalid or duplicated buckets never enter the chart", () => {
  const a = candle(9, 120);
  const rows = [null, {}, a, {...a}, candle(7,60), candle(NaN,180), candle(8,-1),
    candle(4,240,-4), candle(0,300), candle(22,360,Infinity), {...candle(33,420), high:10}];
  assert.deepEqual(build(rows,60).map(b=>b.time),[60]);
  for (const bad of [0, -1, NaN, "60", .5]) assert.throws(()=>build(rows,bad),RangeError);
  assert.throws(()=>build(new Array(20001),60),RangeError);
  assert.deepEqual(build([],60),[]);
});

test("CSV uses fixed ASCII fields, finite numbers only and blanks for unavailable indicators", () => {
  const lines = csv([...build(sequence(2),60), {time: "=foo()", close: "https://invalid", volume: Infinity}]).trimEnd().split("\r\n");
  assert.equal(lines.length,4);
  assert.match(lines[0],/^time,open,high,low,close,volume,/);
  assert.equal(lines[1].split(",")[6],"");
  for (const line of lines.slice(1)) {
    assert.equal(line.split(",").length, lines[0].split(",").length);
    assert.ok(line.split(",").every(x=>!x || String(Number(x)) === x));
  }
  assert.doesNotMatch(csv([{high:"=1+1", close:"<script>", open:NaN}]), /script|[=]|NaN/);
});
