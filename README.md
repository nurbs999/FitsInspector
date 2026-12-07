# FitsInspector 🔭

<p align="center">
  <img src="assets/icon.png" alt="FitsInspector Logo" width="160" height="160" />
</p>

<p align="center">
  <b>Blazing-fast astronomical subframe inspector, debayering blink comparator, and quality filter for FITS & XISF.</b>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Language-Rust-orange.svg" alt="Rust" />
  <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-blue.svg" alt="Platform" />
  <img src="https://img.shields.io/badge/Format-FITS%20%7C%20XISF-cyan.svg" alt="Formats" />
  <img src="https://img.shields.io/badge/License-MIT-green.svg" alt="License" />
</p>

---

## 💡 Why FitsInspector?

Astrophotographers capturing hundreds of raw subframes across multiple nights face a common bottleneck during pre-processing:

* **PixInsight's SubframeSelector** generates detailed tables and charts, but its workflow is disconnected from visual inspection.
* **PixInsight's Blink tool** allows cycling through frames, but it **does not debayer** raw Color (OSC) frames on the fly, showing only raw mosaic patterns with false coloring and severe grid artifacts.
* **ZWO ASIFitsView / simple viewers** can debayer and display a basic histogram, but they lack batch inspection metrics, outlier detection, and session-wide statistics.
* **Crucially, existing tools don't organize your disk:** After spending time identifying subframes ruined by wind shake, clouds, satellites, or tracking loss, no tool prefixes or separates rejected files on disk. Without clean naming, it's cumbersome to select only the keepers when loading frames into your stacking software (PixInsight WBPP, Siril, DeepSkyStacker, APP)—often resulting in bad frames accidentally getting calibrated, debayered, and stacked, wasting gigabytes of SSD space and processing time.

**FitsInspector bridges this gap.** It combines instantaneous hardware-accelerated debayering and Screen Transfer Function (STF) stretching with synchronized star-quality analysis and **1-click safe file marking (`BAD_` prefix)** right on your storage, allowing you to load only the good frames into your stacking pipeline.

---

## ✨ Key Features

### 🚀 Blazing Performance & Instant Blinking
- **Zero-lag Subframe Blinking:** Multi-core parallel preloading fills a high-throughput RAM cache ahead of your navigation cursor. Flick between raw light frames using `Space` or `Arrow Keys`.
- **Pure-Rust FITS & XISF Parsers:** Memory-mapped (`memmap2`) reading decodes integer (8/16/32-bit) and floating-point (32/64-bit IEEE) astronomical data with native compression support (LZ4, Zlib, Byte Shuffling).
- **Asynchronous Background Processing:** Open a directory with hundreds of frames and start blinking immediately while star detection, FWHM calculation, and SNR extraction finish in the background with prioritized foreground decoding.

### 🎨 Quality OSC Debayering & STF Auto-Stretch
- **State-of-the-Art Debayering:** SIMD/AVX2-optimized **Malvar-He-Cutler (5×5)** demosaicing produces pristine star cores and accurate colors without interpolation artifacts (with ultra-fast Bilinear 2×2 fallback).
- **Screen Transfer Function (STF):** Non-linear Midtones Transfer Function (MTF) with 16-bit LUT acceleration stretches faint nebulae and galaxies in $<5\text{ ms}$.
- **Per-Filter Shared STF:** One stretch curve per filter, applied identically to all frames of that filter for truthful, unskewed cloud and sky gradient comparison. Pick any frame as the filter's reference via the stretch menu (**⋯ → Use this frame's stretch for all frames of this filter**).
- **Stretch Presets:** Soft (background $0.08$), Normal ($0.125$) and Hard ($0.20$). The target values can be adjusted in Settings.

### 📊 Subframe Quality Metrics
Every frame is measured on four metrics, shown next to the image and in the separate **Analyze** window:

1. **◎ Star FWHM:** Full Width at Half Maximum in pixels, derived from the median half-flux radius of the brightest stars — catches focus drift and poor seeing.
2. **★ Number of Stars:** Detected star count to catch passing clouds and haze.
3. **⬭ Elongation:** How elongated the stars look, from 0.1 (round) to 1 (line), including faint tails around a round core. Only a common elongation (tracking, wind, trailing) counts, not the random shapes of sharp, undersampled stars. The scale is absolute, so it also shows how well your tracking works in general.
4. **☁ Sky Background:** Median sky brightness (ADU) with stars and nebulae rejected — reveals twilight, moon glow and clouds.

In addition, a **star SNR** (aperture signal-to-noise with local nebula suppression) is computed in the background. It is not shown as a number; it only raises a 🟡 flag when the star signal is unusually weak — e.g. thin clouds, or double stars from a mount wobble that the other metrics miss.

Computed statistics are cached in your user cache directory (`~/.cache/fits-inspector` on Linux, `%LOCALAPPDATA%\FitsInspector\cache` on Windows, `~/Library/Caches/FitsInspector` on macOS), so re-opening a folder is instant. Only numbers are cached, never image data.

### 🚦 Automatic Pre-Marking ("don't make me think")
- **Flags, not chores:** Every frame is compared with all frames of the same filter and exposure time (across all nights). Frames that stand out are flagged automatically, with the reason in plain words, e.g. *"stars are bloated (FWHM 42% above median)"*.
- **Two levels:** 🟡 **Check** (one metric more than 2σ off) and 🔴 **Likely bad** (more than 3.5σ, or two metrics off). Only the bad direction counts: unusually sharp frames are never flagged. A weak star SNR alone is never more than 🟡 Check.
- **Elongation has fixed limits:** 🟡 from 0.35 and 🔴 from 0.48, independent of the other frames. This works for a single frame, and a series with poor tracking throughout is flagged as a whole. A frame with too few stars to measure is flagged 🟡.
- **You decide:** Flags never reject anything on their own. Press `K` (Keep) or `X` (Reject), jump to the next flagged frame with `N`, or reject all likely-bad frames with one click.
- **Session strip:** One bar per frame across the whole night shows at a glance where the outliers are.
- **Analyze window:** Opens in its own window (`A`): one large chart per metric with each night as a band, a draggable limit line per filter, and a sortable frame table. Selection and decisions stay in sync with the main window.

### 💾 Safe Disk Organization (`BAD_` Prefix)
- **Zero Data Loss:** FitsInspector **never** deletes your raw frames.
- **Instant Distinction:** Rejection tags prefix rejected files on disk as `BAD_<original_filename>.fits`.
- **Stack Only Good Frames:** When importing lights into your stacking program (PixInsight WBPP, Siril, AstroPixelProcessor, DeepSkyStacker), you can easily filter, sort, or select only the good frames without the `BAD_` prefix. This guarantees that **only good frames get calibrated, debayered, and stacked**—saving hours of wasted processing time and gigabytes of scratch disk space.
- **Nothing happens until you Apply:** Keep / Reject decisions stay in memory. **Apply** shows exactly which files will be renamed, and **Undo** reverses the last Apply.
- **Fully Reversible:** Files named `BAD_…` load as Rejected; keep one again and Apply to remove the prefix.

---

## ⌨️ Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Space` / `▼` | Next frame (within the selected filter) |
| `▲` | Previous frame |
| `K` | Keep |
| `X` / `Del` | Reject (renamed on Apply) |
| `N` | Next flagged frame |
| `A` | Open the Analyze window |
| `F` | Fit image to window |
| `1` | 100% pixel zoom |
| `Mouse Scroll` | Zoom in / out at the cursor |
| `Left Mouse Drag` | Pan the zoomed frame |

---

## 💻 Command Line

```text
fits-inspector [FOLDER] [--window-size WIDTHxHEIGHT]
```

| Option | Effect |
|---|---|
| `FOLDER` | Opens this folder right away (same as dropping a folder onto the executable). |
| `--window-size 1920x1080` | Main and Analyze windows open with exactly this content size in screen pixels (title bar not included) and cannot be resized — handy for screencasts. Your normal window sizes stay remembered. |

Example: `fits-inspector.exe "D:\Astro\M31" --window-size 1920x1080`

---

## 🛠️ Installation & Building

### Download

Ready-to-run builds are attached to each [release](../../releases):

| File | For |
|---|---|
| `fits-inspector-windows-x64.zip` | Windows, modern CPUs (AVX2: Intel 2013+, AMD 2015+) — fastest |
| `fits-inspector-windows-x64-legacy.zip` | Windows, any 64-bit CPU — use this if the version above does not start |
| `fits-inspector-linux-x64.tar.gz` | Linux x86-64 |

There is no prebuilt macOS version; build it from source as described below.

### Prerequisites
- [Rust toolchain](https://www.rust-lang.org/tools/install) (1.80+ recommended)
- Windows, Linux, or macOS

### Clone & Build

```bash
# Clone the repository
git clone https://github.com/nurbs999/FitsInspector.git
cd FitsInspector

# Build optimized release binary
cargo build --release
```

The compiled native executable will be located at:
* **Windows:** `target/release/fits-inspector.exe`
* **Linux / macOS:** `target/release/fits-inspector`

### Running Tests

```bash
# Run all unit and integration tests (FITS, XISF, cosmetic correction, SNR, flagging, decisions)
cargo test --release
```

---

## 📖 Quick Start Guide

1. **Open a folder:** Drop an imaging folder onto the window (or onto the executable), click the drop zone, or pick one of your recent folders.
2. **Blink:** Press `Space` / `▼` to step through your frames. Pick a filter at the top to blink one filter only.
3. **Check the flags:** Press `N` to jump to the next flagged frame. The banner and the right panel say what is wrong.
4. **Decide:** `K` keeps, `X` rejects — or click **Reject all likely bad frames**. Nothing is renamed yet.
5. **Fine-tune (optional):** Press `A` for the Analyze window and drag a limit line if the automatic rule is too strict or too loose.
6. **Apply:** Click **Apply N changes…**, check the list, and confirm. Rejected frames get the `BAD_` prefix; **Undo** is one click away.

---

## 📄 License

This project is licensed under the [MIT License](LICENSE).

