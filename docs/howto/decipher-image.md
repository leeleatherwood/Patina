# Decipher an image with no definition

**Status:** Works; tried on real Nissan and GM images

Most controllers have no complete public definition. Patina's analysis tools let your AI (or
you, through it) work one out from the image itself: its checksums, the tables its code looks
up, and the CAN messages it sends and reads. This guide is the order to work in.

The code tools read Renesas SH-2 and SH-2A images and Motorola CPU32 images (GM's P01 and
P59 family). Each settles the CPU from its `cpu` argument, else from the definition that
identifies the image, else from the image's vector table, and says which in `cpu_reason`. On
CPU32 images the code is found by following it from the vector table, tables of code
addresses and calls, so code reached only through computed jumps is missed: each result
reports its `coverage`. The CAN tools, `port_definition` and `compare_images` read SH-2 images
only and refuse others.

None of these tools touches a vehicle. The analysis tools read the image file only and are in
the analyze tier; `create_project` and `update_definition` write a project folder and are in
the draft tier. The suggested permissions allow both.

## Before you start

- The image file: the controller's whole flash image.
- Your AI client connected to Patina: [Connect your AI client](../tutorials/connect-ai.md).
- Optional but valuable: an image of a related controller that already has a definition, as
  a tune project.

## 1. First look

Ask your AI for an overview of the image. `inspect_image` gives its size, how much is empty,
the CPU it is for, and every run of text that looks like an ID. On a Nissan 9GC4B engine controller image it
finds the boot loader (`LOADER80`), the chip (`SH705828N`) and the software ID (`9GC4B` at
`0x7000`), among others.

## 2. Find the checksums

`find_checksums` finds every checksum that holds on the image, from the stored values alone:
32-bit sum and exclusive-or pairs over the whole image or a range, and a pair that leaves out
the word where two 16-bit sums meet (Nissan's ECMs use it). It says where each is stored and
what it covers. A build cannot be trusted
until the checksums are known.

## 3. Find the tables

`find_tables` finds the routines the code uses to look up tables, by how they are called, and
then every table looked up through them, with its axes, element size and the values it is
looked up with. Narrow it with `from` and `to` addresses. This is the start of a definition.
On a CPU32 image the lookup routines are found as the routines most of whose calls pass a
pointer into the data, and tables read by the CPU's own table instructions are listed too.
`decode_lookup` then works out one table's size and axes by running the image's own code.

What a table *means* is not in the code. Its axes' inputs, its neighbours and, best of all,
live data confirm it.

## 4. Start from a related image, if you have one

If a sibling controller (another software version, or another vehicle with the same family of
controller) has a definition, `port_definition` carries it over: each table and axis is found
again by identical bytes, by the same lookup, or by its place between tables already found.
Checksums come from the new image. Tables it cannot place are left out, with the reason.

`compare_images` lists the tables one image's code uses that have no counterpart in the
other: what a newer calibration adds.

## 5. Check and start a project

1. `check_definition` checks a definition against the image the way a tune project checks its
   stock image: size, checksums, every table decoded, and the round trip back to the same
   bytes.
2. `create_project` starts a tune project from the image and the definition.
3. `update_definition` corrects the project's definition later (names, scalings, added
   tables). It is refused unless the definition still describes stock and reads every saved
   version.

Everything found this way is a lead, graded as unverified, until it is confirmed against live
data.

## Going further: the code itself

| To find | Tool |
|---|---|
| the instructions at an address | `disassemble` (SH-2 / SH-2E and SH-2A; `cpu` picks) |
| every use of an address or range: reads, writes, calls, with the routine and how the address is formed; for a routine, its callers with the argument values at each call | `find_references` (SH-2E and CPU32) |
| what a RAM variable is computed from, and who reads it | `trace_variable` |
| raw values at an address, in rows | `read_image` |
| what a routine does when run with given inputs | `run_routine` |
| the table behind a call to a lookup routine; the value the code computes from it for given inputs | `decode_lookup`; `evaluate_lookup` (CPU32 images) |

For deep decompilation, use a general reverse-engineering tool alongside Patina, such as a
Ghidra-based MCP server. Patina's tools stay with the calibration: tables, checksums and
definitions.

## Going further: the CAN messages

These read SH-2 images only.

| To find | Tool |
|---|---|
| which CAN messages the image sends and receives, and how long each is | `find_can_messages` (with `other_image`, compared with another image) |
| where each received byte goes in memory and what it is compared with; what fills each sent message | `find_can_messages` with `trace` |

These are how Patina compares what two controllers expect of each other before a swap. See
[Plan a drivetrain swap](plan-swap.md).

## Related

- [MCP tools: analyze tier](../reference/mcp-tools.md#analyze-tier)
- [Evidence grades](../concepts/evidence-grades.md)
