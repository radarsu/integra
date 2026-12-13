#!/usr/bin/env python3
"""Print the exact sRGB8 thresholds in crates/math/src/color/srgb8.rs (stdlib only)."""

from decimal import Decimal, localcontext
import struct


def thresholds(precision):
    with localcontext() as context:
        context.prec = precision
        result = []
        for byte in range(1, 256):
            encoded = (Decimal(byte) - Decimal("0.5")) / 255
            linear = (
                encoded / Decimal("12.92")
                if encoded <= Decimal("0.04045")
                else ((encoded + Decimal("0.055")) / Decimal("1.055")) ** Decimal("2.4")
            )
            bits = struct.unpack("<I", struct.pack("<f", float(linear)))[0]
            rounded = struct.unpack("<f", struct.pack("<I", bits))[0]
            if Decimal.from_float(rounded) < linear:
                bits += 1
            # Certify the adjacent f32 values straddle the decision boundary.
            below = struct.unpack("<f", struct.pack("<I", bits - 1))[0]
            above = struct.unpack("<f", struct.pack("<I", bits))[0]
            assert Decimal.from_float(below) < linear <= Decimal.from_float(above)
            result.append(bits)
        return result


if __name__ == "__main__":
    values = thresholds(100)
    assert values == thresholds(160)
    print("const THRESHOLDS: [u32; 255] = [")
    for start in range(0, len(values), 8):
        print("    " + ", ".join(f"0x{bits:08x}" for bits in values[start : start + 8]) + ",")
    print("];")
