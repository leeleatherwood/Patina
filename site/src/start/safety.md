# Safety and the law

Changing a controller's software changes how a vehicle behaves. A mistake can stop an engine,
damage a transmission or leave a controller unable to start. This page says what Patina
checks for you, what it leaves to you, and the law you need to know.

> [!CAUTION]
> Patina has never written to a real controller. Until it has, and has been tested on your
> controller, treat any image it builds as untested. You are responsible for what you write
> to a vehicle and how you drive it.

## What Patina checks

**Buses are listen-only unless you say otherwise.** Every CAN and J1850 channel opens
receiving only. Patina sends nothing on a bus until the
[channel URI](../reference/channel-uris.md) says `mode=normal`. An adapter that cannot listen only, such as
a CANable with its stock firmware, is refused until you say so: it acknowledges other modules'
frames whenever it is open.

**Your original image is kept.** A [tune project](../concepts/tune-projects.md) stores the
image it started from and never rewrites it. Every version you save is kept, so you can
always build the original again.

**Values stay inside a table's limits.** Every table has limits. An edit outside them is
refused, never clamped, whether a person or an AI made it. Each table also knows its
resolution: Patina rounds an edit to what the controller can store, so the value you see is
the value that gets written.

**Every built image is checked.** Building an image from a version runs four checks:

- decoding the stock image and writing it back changes nothing;
- decoding the new image gives exactly the values you edited;
- no byte outside the known tables, their axes and their checksums differs from the stock
  image;
- every checksum is valid.

**Patches only fit the software they were made for.** A patch is refused unless the image
is that exact software and every byte it changes is what the patch expects to find.

**Reflashing checks before, during and after.** When Patina reflashes a controller (today
only on a simulated one):

- the image must be the one you confirmed, by its SHA-256 hash;
- it must be the software the flash method is for, with every checksum the controller checks
  holding;
- the controller's current image is read and kept as a backup before anything is erased;
- after writing, the controller is read back and compared.

**What an AI was allowed to do is what runs.** Clearing trouble codes and writing to a
controller are their own tools. Your AI client can be set to ask you
before each. The call carries exactly what it will do, and Patina refuses it if anything
differs from what you approved. See [Permissions and tool tiers](../concepts/permissions.md).

## What Patina leaves to you

- **Whether a change is safe for your engine and transmission.** Patina checks that a value
  fits the table, not that it is a good idea.
- **The vehicle's state while writing.** Keep the battery supply steady, the engine off and
  the vehicle still.
- **A way back.** Before you write anything, know how to put the original back on that
  controller, and test on a spare controller first if you can.
- **Turning the key.** Key off and key on are physical. When a step needs one, the person at
  the vehicle does it.

## Immobilizers and security

Patina does not defeat immobilizers or theft-deterrent systems. When it simulates a
controller, it may hold the controller's own record of a valid key in simulated memory so the
simulated engine runs. That changes nothing in the image and nothing on a vehicle.

The only immobilizer work in Patina's scope is registering parts you own, such as pairing a
replacement engine controller after a swap. Patina has no tool for it yet.

## Your data

A controller's image can hold the vehicle's VIN and immobilizer data. Tune projects stay on
your computer. Patina keeps their history with git, but never pushes a project anywhere:
copying or sharing one is your own decision.

## The law

In the United States, the Clean Air Act forbids removing or making inoperative any emissions
control on a vehicle used on public roads, and the EPA enforces this against people who
tune, sell tunes or sell tuning tools. Many other countries have similar rules. Changing
calibrations, turning off diagnostic monitors or clearing codes before an inspection can all
fall under these rules. Know the rules where you live before you change a road vehicle.

Patina is free software under the GNU General Public License, version 3 or later. It comes
with no warranty.
