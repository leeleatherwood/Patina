# Find trouble-code tables: runs of fixed-stride records whose 16-bit field at `at` is a
# plausible OBD code (P0xxx-P3xxx, U0xxx, B/C rare), long runs first.
import sys
img = open(sys.argv[1], 'rb').read()
ref = open(sys.argv[2], 'rb').read() if len(sys.argv) > 2 else None
if ref:
    pat = ref[0x122E4:0x122E4 + 36]
    i = img.find(pat)
    print("9GC4B's first 3 entries found at", hex(i) if i >= 0 else None)
def ok(c):
    t = c >> 14; d = c & 0x3FFF
    if c == 0: return False
    hexd = all(((d >> s) & 0xF) <= 9 for s in (0, 4, 8))   # decimal-looking digits
    return hexd and t in (0, 3) and (d >> 12) <= 3
best = []
for stride in (4, 6, 8, 10, 12, 16):
    for at in range(0, stride, 2):
        start = 0x8000
        while start < len(img) - stride:
            n = 0; p = start
            while p + stride <= len(img) and ok((img[p + at] << 8) | img[p + at + 1]):
                n += 1; p += stride
            codes = {(img[start+k*stride+at]<<8)|img[start+k*stride+at+1] for k in range(n)}
            if n >= 40 and len(codes) >= 0.6 * n:
                best.append((n, stride, at, start - at if False else start))
                start = p
            else:
                start += 2
best.sort(reverse=True)
for n, stride, at, s in best[:8]:
    codes = [(img[s + k*stride + at] << 8) | img[s + k*stride + at + 1] for k in range(6)]
    print(f"{n} records, stride {stride}, code at +{at}, from {s:#x}: " + " ".join(f"{'PCBU'[c>>14]}{c&0x3fff:04X}" for c in codes))
