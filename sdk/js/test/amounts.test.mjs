import assert from "node:assert/strict";
import test from "node:test";
import { COIN, formatAmount, parseAmount } from "../dist/krypton.js";

test("signed history amounts have one leading minus and eight fractional digits", () => {
  assert.equal(formatAmount(-1n), "-0.00000001");
  assert.equal(formatAmount(-COIN), "-1.00000000");
  assert.equal(formatAmount(-125_000_000), "-1.25000000");
  assert.equal(formatAmount(-9_223_372_036_854_775_808n), "-92233720368.54775808");
});

test("nonnegative amounts still round trip exactly", () => {
  assert.equal(formatAmount(-0), "0.00000000");
  assert.equal(formatAmount(125_000_000n), "1.25000000");
  for (const v of [0n, 1n, COIN - 1n, COIN, COIN + 1n, 21_000_000n * COIN]) {
    assert.equal(parseAmount(formatAmount(v)), v);
  }
});

test("signed amounts and excess precision cannot be used as payment input", () => {
  for (const value of ["-0.00000001", "-1.25000000", "+1", "1e3", "0.000000001"]) {
    assert.throws(() => parseAmount(value), /invalid amount/);
  }
});
