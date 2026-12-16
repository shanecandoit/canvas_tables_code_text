# Bundled fonts

- `Inter-Regular.ttf` is a static regular instance of Inter 4.001, generated
  from `InterVariable.ttf` (SHA-256
  `4989b125924991b90d05b2d16e0e388c48f7d5bb8b30539bbf9c755278d0ccaf`)
  at its default axes: `wght=400`, `opsz=14`. It retains the original glyph
  coverage and default outlines. See `Inter-LICENSE.txt`.
- `JetBrainsMono-Regular.ttf` is JetBrains Mono Regular. See
  `JetBrainsMono-OFL.txt`.

The Inter instance was produced with FontTools 4.63.0 using
`python -m fontTools.varLib.instancer InterVariable.ttf wght=400 opsz=14 --static --update-name-table --no-recalc-timestamp -o Inter-Regular.ttf`.
The family, style, full and PostScript name records were then set to `Inter`,
`Regular`, `Inter Regular` and `Inter-Regular` respectively.
