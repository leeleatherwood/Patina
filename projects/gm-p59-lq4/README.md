# GM P59, LQ4

The stock image of a 2004 GM 2500 pickup's P59 PCM (operating system 12587603, LQ4, 4L80E,
2wd), which Patina runs on its emulated MC68336 board, and the community's TunerPro files for
GM LS-engine controllers.

This is a Patina project (Patina's `projects/README.md`). It is tracked in Patina's repository
and stands alone: everything it uses is in it.

## What is here

| Path | What |
|---|---|
| `images/lq4-12587603.bin` | the stock P59 image |
| `reference/LS_Based_Engine_Repository/` | BoredTruckOwner's LS repository (BINs and XDFs), an upstream clone with its own history |
| `.patina/ecus/lq4-12587603/` | the emulated PCM's saved RAM between runs |

Patina's own definitions cover this PCM (`gm-pcm-p01`, `gm-pcm-p59`), the LQ4, the 4L80E and
the stock truck (`gm-2500-2004-lq4`): nothing here is specific to one build yet.

Patina's tests that need the P59 image find it here by its software (12587603), with nothing
to set.
