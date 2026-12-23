import test from "node:test";
import assert from "node:assert/strict";
import { U64_MASK, clampU64 } from "../src/index.ts";
import type { FrameHeader } from "../src/index.ts";

test("baseline clampU64 masks unbounded BigInt to 64 unsigned bits", () => {
  const hdr: FrameHeader = { epoch: 1, seq: (1n << 64n) + 7n };
  assert.equal(clampU64(hdr.seq), 7n);
  assert.equal(clampU64(-1n), U64_MASK);
});
