# VK56VD 7AT

A stock 2011 Infiniti QX56: the direct-injected VK56VD 5.6 L V8 with Nissan's 7-speed
automatic, the RE7R01B (Jatco's JR711E) [W].

This is a Patina project (Patina's `projects/README.md`). It is tracked in Patina's repository
and stands alone: everything it uses is in it.

## What is here

| Path | What |
|---|---|
| `images/` | `ecm-11LS2E.bin`, the stock ECM image read from the vehicle, and `ecm-11LS2E.txt`, the transcript of its read. No TCU image: the TCU has not been read |
| [`captures/`](captures/README.md) | a candump of the bus with the key on, and the transcripts of the diagnostic requests |
| [`FINDINGS.md`](FINDINGS.md) | everything learned so far: bus, modules, the ECM read, the TCM investigation |
| `notes/` | working notes (local only, not in the repository) |

Everything in `images/` and `captures/` is published with the repository.

## What Patina knows, and does not

| | In Patina | Missing |
|---|---|---|
| Transmission | `re7r01b`: ratios, with an invented shift calibration [I] | ratios from the service manual |
| TCU | `nissan-tcu-re7r01b`: a simulated TCU on the 5-speed's messages (`nissan-legacy-pt`), which the vehicle's TCU sends with the key on [O]; its calibration id `GH0572` [O] | its messages while driving, its processor, and a way to read it |
| Engine | nothing: `vk56de` is the earlier port-injected engine | a VK56VD definition |
| ECM | its image, read with the `nissan-ncs-can` method's read (no security access) [O]: software `11LS2E` on an SH7059 [I] | a controller definition, its tables and enhanced data |

So this project has no vehicle definition yet: one must name an engine and an ECM that exist.
The vehicle is a stock one, so its definition will go in Patina's `defs/vehicles/`.

## Next steps

Done: the bus logged with the key on, the modules' calibration ids read, the ECM read in full.
[`FINDINGS.md`](FINDINGS.md) has the results and what comes next; in short:

1. Log the bus idling and in each gear: shaft speeds, forward gear codes and the torque-cut
   exchange are still unseen ([Monitor a CAN bus](../../site/src/howto/monitor-can.md)).
2. Work out the ECM's tables, messages and enhanced data against the 9GC4B's, and bring it up
   on the emulated board ([Bring up a controller](../../site/src/howto/bring-up.md)).
3. Find the TCU's read path from a reference (a Consult-III trace or an image of its hardware),
   not by probing the vehicle.
