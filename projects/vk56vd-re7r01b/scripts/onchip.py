# One-off: histogram of 32-bit literal-pool constants in the on-chip area (0xFFFE0000+), by 4 KB page,
# for two images: which RAM / register pages the code points at.
import sys, struct, collections
for p in sys.argv[1:]:
    d=open(p,'rb').read()
    print(p.split('/')[-1], 'vectors', [hex(x) for x in struct.unpack('>2I', d[:8])])
    c=collections.Counter()
    for a in range(0, len(d)-3, 2):
        w=struct.unpack('>I', d[a:a+4])[0]
        if w>=0xFFFE0000: c[w & 0xFFFFF000]+=1
    for k in sorted(c): print(f'  {k:#010x} {c[k]}')
