# Power EQ — desktop

A system-wide equalizer for Linux and Windows (Rust + egui). It uses the same formulas as the [Power EQ Android app](https://github.com/nutthawutkongsopa/power-eq-android), documented in that repo's `MECHANICS.md`:

- **The same curve:** biquads, graphic layout, Envelope/Cascade, tone, preamp and balance.
- **The same band layout as the Android `EqEngine`:** 300 bands with edges on the bins of a 4096-sample FFT, each band's gain averaged over its bins and rounded to 0.1 dB.
- **The same processing chain as Android's DynamicsProcessing:** input gain, FFT-block EQ, two-band compressor, then a linked limiter (ratio 768). Reverb isn't included.

![Equalizer tab](docs/equalizer.png)

## Install
**Linux x86_64:**
```
curl -fsSL https://raw.githubusercontent.com/nutthawutkongsopa/power-eq-desktop/main/install.sh | bash
```
This installs for your user, with no sudo, into `~/.local/bin/power-eq` (so `power-eq` runs from a terminal). It adds an app-menu entry and an icon, then starts Power EQ. Needs glibc 2.31+ (Ubuntu 20.04, Debian 11 or newer) and PipeWire or PulseAudio (`pactl`, `parec`, `pacat`).

**Windows 10/11 x64 (PowerShell):**
```
irm https://raw.githubusercontent.com/nutthawutkongsopa/power-eq-desktop/main/install.ps1 | iex
```
This installs for your user, with no admin, into `%LOCALAPPDATA%\Programs\Power EQ`. It adds a Start-menu shortcut and an entry in Settings > Apps, and puts the folder on your PATH (`power-eq` works in a new terminal), then starts Power EQ. You also need [VB-Audio Virtual Cable](https://vb-audio.com/Cable/); the script tells you if it's missing.

Run the same command again to update.

## Uninstall
**Windows:** Settings > Apps > Installed apps > **Power EQ** > Uninstall. (Installs made before this option existed get it the next time you run the install command.) Or from PowerShell, as below.

**Linux:**
```
curl -fsSL https://raw.githubusercontent.com/nutthawutkongsopa/power-eq-desktop/main/uninstall.sh | bash
```
**Windows (PowerShell):**
```
irm https://raw.githubusercontent.com/nutthawutkongsopa/power-eq-desktop/main/uninstall.ps1 | iex
```
This stops Power EQ, then removes what the installer added: the program, the app-menu or Start-menu entry, the icon, and on Windows the PATH entry and the Settings > Apps entry. Your settings and presets are kept, in case you reinstall. To remove them too, add `--purge` on Linux (`... | bash -s -- --purge`) or `-Purge` on Windows (`& ([scriptblock]::Create((irm <url>))) -Purge`). `--dry-run` / `-DryRun` only lists what would be removed.

On Windows, if **CABLE Input** is still your default playback device, switch it back to your speakers or headphones, or you'll hear nothing. VB-Audio Virtual Cable stays installed; remove it with its own setup if you don't need it.

## How audio is routed
- **Linux (PipeWire or PulseAudio):** on start, Power EQ creates a "Power EQ" output and makes it the default. It processes that audio and plays it on the output that was the default before. On exit, it puts the old default back. If the process is killed, a watchdog does the same within about 1 second. Needs `pactl`, `parec` and `pacat` (pipewire-pulse or pulseaudio-utils).
- **Windows:** install [VB-Audio Virtual Cable](https://vb-audio.com/Cable/) and set **CABLE Input** as the default playback device. Power EQ reads from CABLE Output and plays on your real device. That's the default device if it isn't CABLE, otherwise the first other device; choose one with `--output`. With more than one cable it listens to the CABLE Output that pairs with your default playback device; pick another input under **Devices → Input** or with `--input`. The input and the output must run at the same sample rate.

## Using it
![Volume tab](docs/volume.png)

- **Tabs:** Equalizer, Volume and Reverb, as on Android. Volume has preamp, balance, the limiter and the compressor, with Android's ranges. Reverb isn't available on desktop yet.
- **Presets:** **Save** stores the current sound as your own preset (a built-in name gets "(my)" added; saving under an existing name of yours overwrites it). **Delete** removes one of your presets.
- **Devices:** lists the outputs. **Play here** sends Power EQ to that output. **Assign current preset** binds the preset to that output; it loads whenever that output becomes active. On Linux, picking another output in the desktop's sound menu also moves Power EQ there.
- **Background and tray:** closing the window keeps the equalizer running, with an icon in the system tray. Click the icon (or launch Power EQ again) to bring the window back. The tray menu has **Show Power EQ**, **Equalizer on** and **Quit**. **Quit** (in the tray, in the window, or `power-eq --quit`) stops Power EQ and gives the output back. On Linux the tray icon needs a StatusNotifierItem tray: KDE has one; GNOME needs the AppIndicator extension.
- Settings, your presets and the device assignments are saved in `~/.config/power-eq/state.json` (`%APPDATA%\power-eq\state.json` on Windows).

## Build from source
```
cargo run --release                          # run the equalizer (or show the window of the running one)
cargo run --release -- --quit                # stop the running one
cargo run --release -- --output Headphones   # play to the device whose name contains "Headphones"
cargo run --release -- --input "CABLE Output (2-"  # Windows: listen to this capture device
cargo run -- --screenshot shot.png           # no audio: draw ~120 frames, save a picture, exit
cargo test                                   # curve + processor tests (a sine through the EQ)
```

Latency is about 43 ms of EQ (half the 4096-sample block, as on Android) plus about 50 ms of routing.

## License
Apache License 2.0 — see [LICENSE](LICENSE). You may use, modify and redistribute it, including commercially, as long as you keep the [NOTICE](NOTICE) file (credit to the original Power EQ project) and the license, and mark the files you changed.
