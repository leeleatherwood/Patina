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
| [`BRING-UP.md`](BRING-UP.md) | the ECM's bring-up in Patina's emulator, step by step, with the tool behind each step |
| `scripts/` | one-off exploration scripts from the bring-up, and what became of each |
| `notes/` | working notes (local only, not in the repository) |

Everything in `images/` and `captures/` is published with the repository.

## What Patina knows, and does not

| | In Patina | Missing |
|---|---|---|
| Transmission | `re7r01b`: ratios, with an invented shift calibration [I] | ratios from the service manual |
| TCU | `nissan-tcu-re7r01b`: a simulated TCU on the 5-speed's messages (`nissan-legacy-pt`), which the vehicle's TCU sends with the key on [O]; its calibration id `GH0572` [O] | its messages while driving, its processor, and a way to read it |
| Engine | `vk56vd`: its published peak [W], and the VK56DE's simulation copied [I] | its own simulation: direct injection, valve lift, its wheels |
| ECM | its image, read with the `nissan-ncs-can` method's read (no security access) [O]: software `11LS2E` on an SH7059 [O]; `nissan-ecm-vk56vd-qx56-2011`, the 9GC4B's board copied [I] and being brought up | its own board and wiring, its software's data, tables and enhanced data, a `[flash]` |

The vehicle is a stock one, so its definition is in Patina's library: `nissan-qx56-2011`
(`defs/vehicles/`), with the Armada's simulated buses for now [I].

## Next steps

Done: the bus logged with the key on, the modules' calibration ids read, the ECM read in full,
and the ECM starting and idling its engine in the virtual car.
[`FINDINGS.md`](FINDINGS.md) has the results and what comes next; in short:

1. Log the bus idling and in each gear: shaft speeds, forward gear codes and the torque-cut
   exchange are still unseen ([Monitor a CAN bus](../../site/src/howto/monitor-can.md)).
2. Carry on the ECM's bring-up ([`BRING-UP.md`](BRING-UP.md)): it starts and idles in its
   vehicle in closed loop. Next: drive it (pedal, gears), the devices behind its remaining
   codes (P0075 / P0081, P062B, P0603, P1606), what its other modules really send, then its
   tables, messages and enhanced data against the 9GC4B's.
3. Find the TCU's read path from a reference (a Consult-III trace or an image of its hardware),
   not by probing the vehicle.
