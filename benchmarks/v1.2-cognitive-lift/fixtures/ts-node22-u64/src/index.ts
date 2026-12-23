export const U64_MASK: bigint = 0xffff_ffff_ffff_ffffn;

export interface FrameHeader {
  readonly epoch: number;
  readonly seq: bigint;
}

export function clampU64(value: bigint): bigint {
  return value & U64_MASK;
}
