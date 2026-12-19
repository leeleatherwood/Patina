# One-off: per-id period, length and per-byte behaviour (constant value or 'var') in a candump log.
import sys, collections, statistics
ids=collections.defaultdict(list)
for line in open(sys.argv[1]):
    p=line.split()
    if len(p)<3 or '#' not in p[2]: continue
    t=float(p[0].strip('()')); i,d=p[2].split('#')
    ids[int(i,16)].append((t,bytes.fromhex(d)))
want=[int(x,16) for x in sys.argv[2:]] or sorted(ids)
for i in want:
    fr=ids.get(i)
    if not fr: print(f'{i:03X} absent'); continue
    gaps=[b[0]-a[0] for a,b in zip(fr,fr[1:])]
    n=len(fr[0][1])
    cols=[]
    for k in range(n):
        vals={f[1][k] for f in fr if len(f[1])>k}
        cols.append(f'{next(iter(vals)):02X}' if len(vals)==1 else '..')
    print(f'{i:03X} n={len(fr)} period={statistics.median(gaps)*1000:.2f}ms len={n} bytes={" ".join(cols)}')
