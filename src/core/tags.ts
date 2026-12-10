export const MAX_TAGS = 31;

export type TagDirection = 'previous' | 'next';

export function tagMask(count: number): number {
  const clamped = Math.max(0, Math.min(MAX_TAGS, Math.trunc(count)));
  if (clamped === 0) return 0;
  return (((1 << clamped) >>> 0) - 1) >>> 0;
}

export class TagSet {
  readonly bits: number;

  private constructor(bits: number) {
    this.bits = bits >>> 0;
  }

  static readonly FIRST = new TagSet(1);

  static fromBits(bits: number): TagSet {
    return new TagSet(bits >>> 0);
  }

  static single(index: number): TagSet {
    if (index < 0 || index >= MAX_TAGS) {
      throw new RangeError(`Tag index ${index} out of range 0..${MAX_TAGS - 1}`);
    }
    return new TagSet((1 << index) >>> 0);
  }

  first(): number {
    if (this.bits === 0) return 0;
    let b = this.bits;
    let tz = 0;
    while ((b & 1) === 0 && tz < 32) {
      b >>>= 1;
      tz += 1;
    }
    return tz;
  }

  intersects(other: TagSet): boolean {
    return (this.bits & other.bits) !== 0;
  }

  numbers(): number[] {
    const out: number[] = [];
    for (let index = 0; index < MAX_TAGS; index += 1) {
      if ((this.bits & ((1 << index) >>> 0)) !== 0) {
        out.push(index + 1);
      }
    }
    return out;
  }

  static parse(raw: string): TagSet | null {
    const parts = raw.split('|');
    if (parts.length === 0) return null;
    let mask = 0;
    for (const part of parts) {
      const trimmed = part.trim();
      if (!/^\d+$/.test(trimmed)) return null;
      const num = Number.parseInt(trimmed, 10);
      if (num < 1 || num > MAX_TAGS) return null;
      mask = (mask | ((1 << (num - 1)) >>> 0)) >>> 0;
    }
    return mask === 0 ? null : new TagSet(mask);
  }

  within(count: number): boolean {
    const allowed = tagMask(count);
    return (this.bits & (~allowed >>> 0)) === 0;
  }

  shift(direction: TagDirection, count: number, last: number, wrap: boolean): TagSet | null {
    let mask = 0;
    if (direction === 'previous') {
      if (wrap && this.bits === 1) {
        mask = (1 << (last - 1)) >>> 0;
      } else {
        mask = this.bits >>> 1;
      }
    } else {
      if (wrap && this.first() + 1 >= last) {
        mask = 1;
      } else {
        mask = ((this.bits << 1) >>> 0) & tagMask(count);
      }
    }
    return mask !== 0 && mask !== this.bits ? new TagSet(mask) : null;
  }

  toggle(other: TagSet): TagSet {
    const mask = (this.bits ^ other.bits) >>> 0;
    return mask === 0 ? this : new TagSet(mask);
  }

  equals(other: TagSet): boolean {
    return this.bits === other.bits;
  }
}
