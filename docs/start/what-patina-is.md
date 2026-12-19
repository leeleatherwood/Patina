# What Patina is

Patina is an open-source suite for tuning engine and transmission controllers, and for
making controllers that were never meant to meet work together, such as an engine
controller from one vehicle and a transmission from another.

It does the jobs of a tuning suite: read a controller's image, edit its calibration tables,
keep every version, build a new image and check it. Around that it adds two things most
tuning tools do not have:

- **An AI can do the work with you.** Claude Code, VS Code or Claude Desktop connect to
  Patina and use the same operations you use in the desktop app. You watch the AI's edits
  appear in your tables as it makes them, each with the reason it gave.
- **Controllers can be run before they are trusted.** Patina can run a controller's own
  software on a simulated board, turning a simulated engine, so you can see what a change
  does before anything touches a vehicle.

> [!WARNING]
> Patina has never written to a real controller. See [What works today](what-works-today.md).

## The ideas behind it

**Your tune is never a loose file.** Patina keeps each controller's original image untouched
and saves every change as a version in a [tune project](../concepts/tune-projects.md). You
can always go back, compare or rebuild.

**Tables mean the same thing everywhere.** Patina stores every table in a
[standard form](../concepts/standard-tables.md), with one meaning and one unit, whatever
controller it came from. Spark advance is `spark.base` in degrees before top dead centre,
fuel targets are lambda, temperatures are °C.

**Predict, then check.** A write an AI plans must say what it should do, and an AI's edit
must say why it was made. The next log can then confirm or refute it.

**Every fact carries its evidence.** What Patina knows about a controller is marked with how
it is known: from a manual, observed, inferred, derived or from an unverified web source. See
[Evidence grades](../concepts/evidence-grades.md).

**Your AI client decides what the AI may do.** Patina does not have its own permission
system. It gives each kind of risk its own tool, so the permission settings you already use
in Claude Code or VS Code can allow reading and ask before anything is written. See
[Permissions and tool tiers](../concepts/permissions.md).

**Software, not hardware.** Patina reprograms the controllers a vehicle already has. It adds
no modules to the vehicle.

## Three ways to use it

| You want to | Use |
|---|---|
| tune by hand, see tables as grids and 3D surfaces, keep versions | the desktop app |
| have an AI read, analyse or edit for you | your AI client, connected over MCP |
| script a job or check something quickly | the `patina` command |

All three work on the same session: an edit made from one shows in the others. See
[How Patina fits together](../concepts/architecture.md).

## Where to start

1. [Build and run Patina](../tutorials/build-and-run.md).
2. [Your first tune project](../tutorials/first-tune-project.md), with a demo image that ships
   with Patina.
3. [Connect your AI client](../tutorials/connect-ai.md).
