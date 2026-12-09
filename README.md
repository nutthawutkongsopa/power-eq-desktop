# Power EQ — desktop preview

A small desktop preview (Rust + egui) of the [Power EQ Android equalizer](https://github.com/nutthawutkongsopa/power-eq-android). It uses the same filter math, curves, presets and controls, but doesn't process any audio. Formulas and values are documented in that repo's `MECHANICS.md`.

```
cargo run                                   # open the preview
cargo run -- --screenshot shot.png          # draw ~120 frames, save a picture, exit
```
