# SidFind

Finds which [HVSC](https://hvsc.c64.org/) tune is used in a C64 `.prg` file (a demo, intro, game, ...) or in a
[VICE](https://vice-emu.sourceforge.io/) snapshot (`.vsf`) of one that is running.
It is a cross-platform alternative to Wilfred Bos's excellent [SID Known](https://csdb.dk/release/?id=262621).

It comes in two forms that share the same matching code: a small **command line tool** (`sidfind`) and a
**desktop app** (`sidfind-gui`) for those who prefer not to use a terminal.

It comes with **no warranty of any kind**, and everyone uses it at their own risk.
See [Disclaimer](#disclaimer) and [License](#license).

## Download

Prebuilt binaries are attached to each [release](../../releases) (no Rust needed):

| Platform | File |
|---|---|
| Windows (64-bit) | `sidfind-<version>-x86_64-pc-windows-msvc.zip` |
| Linux (64-bit Intel/AMD) | `sidfind-<version>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux (64-bit ARM) | `sidfind-<version>-aarch64-unknown-linux-gnu.tar.gz` |
| macOS (Apple silicon) | `sidfind-<version>-aarch64-apple-darwin.tar.gz` |
| macOS (Intel) | `sidfind-<version>-x86_64-apple-darwin.tar.gz` |

Each archive contains the command line tool `sidfind`, this README and the license. Apart from the Intel Mac archive,
it also contains the desktop app `sidfind-gui` (on macOS as `SidFind.app`, which you can drag into Applications).
The Intel Mac archive has the command line tool only: the desktop app is not built for Intel Macs. Use the
command line tool there, or build the app yourself (see [Building](docs/building.md)).

`SHA256SUMS.txt` lets you verify the downloads. `sidfind` is a command line tool: unpack it and run it from a
terminal (see [Usage](#usage)). `sidfind-gui` starts from the file manager or a terminal.

### Important note on macOS

If macOS says that **SidFind is damaged and can't be opened**, the app is not broken. The message appears because the
download is quarantined and the app is not signed by Apple. Do not move it to the Bin. Remove the quarantine flag
once in Terminal, then open the app as usual:

```
xattr -dr com.apple.quarantine /Applications/SidFind.app     # or the path where you put SidFind.app
```

For the command line tool, use `xattr -d com.apple.quarantine sidfind` (no `-r`, that is only for the app bundle).

The binaries are not code-signed, so your OS may warn about them. On Windows choose "More info" and then "Run anyway" in
SmartScreen. Or build it yourself, as described below.


## Usage

You need a copy of HVSC (the folder that contains `DEMOS`, `GAMES` and `MUSICIANS`). Download it from
<https://hvsc.c64.org/downloads>, or let SidFind fetch and update it for you (see
[Updating HVSC](#updating-hvsc)). You need it for every scan, with the desktop app and the command line tool alike.

### The desktop app

Start `sidfind-gui` (no installation needed).

![The desktop app on macOS, dark theme, after a scan](docs/screenshots/main-window.png)

1. **First run:** the Settings window opens. Choose your **HVSC folder**, or click **Update HVSC** to download it.
   Settings are saved and remembered the next time. You can open them again with the gear icon.
2. **Choose the file to examine:** click **Browse**, or drag a `.prg` or `.vsf` file onto the window. The trash icon
   clears it.
3. **Choose how to scan** (next to the file, on the main window):
   - *On the fly*: reads HVSC for every scan. It needs no preparation and takes a few seconds (a progress bar shows it).
   - *Indexed*: much faster (a fraction of a second), but it needs an index file, which you build once in Settings
     with **Build index** (about 170 MB of disk space; the same index as the command line tool's, see
     [Option 2](#option-2-build-an-index-once-optional-about-170-mb-of-disk-space)). Rebuild it after you update HVSC.
4. Press **Find SID**. The best matches are listed with a bar, a percentage of the tune that was found, the tune's
   path in HVSC and a score. See [Reading the output](#reading-the-output) for what these mean, and check a match
   manually.

The half-circle icon opens the **Appearance** menu: follow the system, light or dark (on Windows a change applies the
next time the app starts). On Linux the menu has no effect: the GTK toolkit takes the look from your desktop. To get
dark mode, choose a dark GTK theme in your desktop settings, or start the app with
`GTK_THEME=<name of an installed dark GTK theme>`. (`SIDFIND_THEME=light|dark|system` also sets the look, but it is
meant for testing.)

The app and the command line tool use the same matching code and give the same results. Their settings are
separate, but both understand `SIDFIND_HVSC` and `SIDFIND_INDEX` (see
[Environment variables](#environment-variables)): the app uses them when nothing has been saved in Settings, and a saved
setting wins over them.

### The command line tool

There are two ways to use it, and you choose.

![The command line tool showing a scan](docs/screenshots/cli-tool.png)

#### Option 1: read HVSC on every run (no setup)

```sh
sidfind --hvsc /path/to/C64Music demo.prg [more.prg ...]
```

This needs no preparation and always uses the HVSC you point it at. It takes about 4 seconds per run on a multi-core
laptop (a run with 16 PRGs took about 7 seconds). Several PRGs in one run share a single pass over HVSC, so that is
faster than running the tool once per file.

#### Option 2: build an index once (optional, about 170 MB of disk space)

```sh
sidfind --build-index hvsc.idx --hvsc /path/to/C64Music      # once, about 5 seconds
sidfind --index hvsc.idx demo.prg                            # then: about 0.2 seconds
```

The index holds a sample of the fingerprints of every HVSC tune, plus their paths, so `--hvsc` is not needed when
you use it. Nothing is created unless you ask for it, and you can delete the file at any time to get the disk space
back. Rebuild it after you update HVSC: the index is a snapshot and does not notice changes.

- **Where it is written:** exactly the path you give to `--build-index`; there is no default location and nothing is
  cached automatically. While building, SidFind writes `<file>.tmp` next to it and renames it when done, so a failed
  build never leaves a broken index.
- **Size and accuracy:** `--sampling <N>` (with `--build-index`) trades one for the other. The default of 40 gives about
  170 MB. 64 gives about 105 MB, 32 about 210 MB, and 16 about 400 MB. A tune that shares at least
  `window + N - 1` bytes with the PRG (51 with the default settings) is found, unless that region is mostly zero runs or
  fill bytes, which are ignored. The *score* of weaker matches is estimated from the sample, so a PRG that only partly
  contains a tune can be ranked differently than with option 1. On the 16 example PRGs both options pick the same
  tune. If a result from the index looks doubtful, repeat it with `--hvsc`.
- **Compatibility:** an index written by a different version of SidFind may be rejected. SidFind then says so and asks
  you to build it again.

### Updating HVSC

SidFind can download the latest HVSC release into your HVSC folder, or replace an old copy with it: **Update HVSC** in
the desktop app's Settings, or on the command line:

```sh
sidfind --sync --hvsc ~/C64Music          # download the latest release (about 80 MB)
sidfind --sync --check --hvsc ~/C64Music  # only compare the local and the latest release
```

SidFind downloads the full `HVSC_<n>-all-of-them.7z` archive (7z, smaller than the RAR one, and it unpacks the same way on
every platform), checks every SID file against the release's own `Songlengths.md5` and then replaces the folder. A failed
or cancelled update leaves the old folder untouched. The folder must be empty, missing or already an HVSC. The archives
come from the location the HVSC version API <https://hvsc.de/api/v2/version/> names, together with the latest release number (asked at most once a day; the answer is kept in your cache folder, `~/Library/Caches/sidfind` on macOS, `~/.cache/sidfind` on Linux, `%LOCALAPPDATA%\sidfind` on Windows, or only in memory while the program runs when there is none; `--force-check` asks again now). Download `HVSC_<n>-all-of-them.7z` from another folder with `--mirror <URL>` or `SIDFIND_HVSC_MIRROR`. Rebuild
your index afterwards.

The check detects a corrupt or incomplete download. It cannot detect a mirror that serves a consistent but forged
collection: HVSC publishes no signatures or checksums, and the manifest comes from the same archive.

The small `HVSC_Update_<n>.7z` scripts are not used: applying them was slower than the full download on a fast
connection and needs a copy of the whole collection.

> **Note:** after every sync SidFind rebuilds `DOCUMENTS/Songlengths.txt`, the old-format song lengths that some players
> need, from `Songlengths.md5` (the conversion is a port of HVSC's `ConvertMd5ToSldbTxt.py`, which produces the same file).

The result matches a full download.

### Environment variables

Instead of the options you can set `SIDFIND_HVSC` (HVSC folder) or `SIDFIND_INDEX` (index file) once:

```sh
export SIDFIND_INDEX=~/hvsc.idx                  # macOS, Linux
setx SIDFIND_INDEX "C:\C64Music\hvsc.idx"        # Windows (takes effect in new terminals)
```

If several are given, `--index` wins, then `--hvsc`, then `SIDFIND_INDEX`, then `SIDFIND_HVSC`. So an option on the
command line always overrides the environment.

### All options

| Option | Default | Meaning |
|---|---|---|
| `--hvsc <DIR>` | `$SIDFIND_HVSC` | HVSC root folder (option 1) |
| `--index <FILE>` | `$SIDFIND_INDEX` | Use a precomputed index (option 2) |
| `--build-index <FILE>` | | Build an index from `--hvsc` and exit |
| `--sync` | | Download the latest HVSC into `--hvsc`, or update it there (see [Updating HVSC](#updating-hvsc)) |
| `--check` | | With `--sync`: only compare the local and the latest release |
| `--force-check` | | With `--sync`: ask the HVSC version API now, instead of using the answer kept from the last 24 hours |
| `--mirror <URL>` | `$SIDFIND_HVSC_MIRROR` | With `--sync`: download the archive from this folder instead of the one the version API names |
| `--sampling <N>` | 40 | With `--build-index`: how sparse the sample is (smaller = bigger and more accurate) |
| `--cycles <N>` | 50000000 | CPU cycles to emulate so a packed PRG can unpack itself (about 50 s of C64 time). `0` skips emulation and matches the file as it is. Not used for snapshots. |
| `--window <N>` | 12 | Match window in bytes. Smaller finds more modified tunes, with more false positives. An index keeps the value it was built with. |
| `--top <N>` | 3 | Candidates to show per PRG |
| `--min-score <N>` | 10 | Hide candidates whose score is below N |
| `-V`, `--version` | | Show the version and exit |

### Reading the output

- **% of tune data found**: how much of the HVSC tune's data was found in the PRG's memory.
- **score**: the number of matching byte windows, each counted as 1 / k², where k is the number of tunes that
  contain the window, multiplied by the share of the tune that was found. Code and tables shared by many tunes (the
  same music player, note tables) therefore count for almost nothing, and so do tunes of which only a small
  part is in the PRG. Compare scores between candidates: a clear winner scores several times higher than the
  runner-up.
- If nothing matches, the tool says why the emulation ended, e.g. `jumped into ROM at $fce2`.

Always check a match manually, as with SID Known.


## Building

SidFind is written in Rust (1.85 or newer). `cargo build --release` builds the command line tool; the desktop app
needs CMake and a C++ toolchain as well. See [docs/building.md](docs/building.md) for full instructions for every
platform.

## How it works

A VICE snapshot (`.vsf`, recognised by its contents, not its name) skips steps 1 and 2: it already holds the 64 KiB of
RAM of a machine that has run, so the demo is unpacked. That RAM is used as it is, and step 3 onwards applies.

1. The PRG is loaded into a small 6510 emulator (the official opcodes and the stable illegal ones) with 64 KiB of RAM.
   It starts at the BASIC `SYS` target and runs for the cycle budget, or until it hits an idle loop, an unsupported opcode, or a jump into
   ROM. This lets decrunchers unpack the tune. There is no ROM, no interrupt, and no VIC, CIA or SID emulation.
2. Memory is snapshotted every 250,000 cycles and every changed page is kept, because a demo may unpack a tune, use
   it, and later overwrite it.
3. The raw PRG and all snapshots are cut into overlapping windows, and every `.sid` file in HVSC is scanned for them
   with a rolling hash. Windows with fewer than 4 distinct byte values (zero runs, fills) are ignored. Each window is
   reduced to a 40-bit fingerprint. An index keeps only the smallest fingerprint out of every `--sampling` consecutive
   ones ("winnowing"), which is what makes it small while still guaranteeing that any long enough shared region is found.
4. A second kind of window finds tunes that a demo has *relocated*. When code is moved, the 16-bit operands of
   absolute-address instructions (`lda $2174,x`, `jsr $1ac3`, ...) are rewritten, so exact matching fails on
   exactly those bytes. These windows decode the instructions inside the window and treat such operands as
   wildcards. This raised the match of a relocated tune in the test set from 24% to 62% of its bytes.

## Limitations

- Only binary-mode arithmetic is emulated, and of the illegal opcodes only the stable ones (LAX, SAX, SLO, RLA, SRE,
  RRA, DCP, ISC, ANC, ALR, ARR, LXA, SBX, the extra SBC and the NOP variants). A packer using an unstable one (XAA, LAS,
  SHA, SHX, TAS) or a JAM opcode stops early (the output names the opcode). The matcher that finds relocated code still
  treats illegal opcodes as data, so relocated code that uses them is matched on its unmoved bytes only.
- Relocation is handled for absolute-address operands only. Data tables that hold addresses (pointer tables) and
  tunes that the PRG rewrites in other ways can still be ranked weakly. A tune that is only generated after the first
  interrupt can be missed, since interrupts are not emulated. SID Known's approach of hashing the emulated SID register writes can catch such cases; this tool
  does not do that.
- Tunes that are not in HVSC cannot be identified.
- VICE support was developed and tested with VICE 3.10 (GTK) arm64 on macOS (snapshots of the `C64SC` machine). Other
  VICE versions and platforms should work, since the snapshot format is the same, but have not been tried.
- Only snapshots of a C64 are read (other machines are rejected), and only their RAM: cartridge and REU contents are
  ignored. A snapshot is the whole machine, so it also holds the player's runtime state (a tune can match a little
  less than from the PRG, e.g. 89% instead of 100%) and the KERNAL's and the screen's memory.

## Changelog

### 0.3.1 (2026-12-21)

- HVSC updates now ask the HVSC version API (<https://hvsc.de/api/v2/version/>) for the latest release and the
  location of its archive, instead of reading the mirror's directory listing. `--mirror` / `SIDFIND_HVSC_MIRROR` still
  override the download location.
- The answer is kept in the user's cache folder for 24 hours (and in memory while the program runs), so the API is
  asked at most once a day. A cache that cannot be written is reported. New `--force-check` asks the API again now.

### 0.3.0 (2026-12-21)

- New: update HVSC from within SidFind (`--sync`, and **Update HVSC** in the app's Settings).

### 0.2.0 (2026-11-27)

- New desktop app, `sidfind-gui`, with native windows on macOS, Windows and Linux: drag and drop a PRG or VICE
  snapshot, scan on the fly or with an index, build the index from a settings window, light and dark appearance.
- The repository is now a Cargo workspace: the matching code moved into the `sidfind-core` library, shared by the
  command line tool (`sidfind-cli`) and the app. The command line tool behaves as before (same output, same index
  format).

### 0.1.51 (2026-11-04)
- Bugfix (missing source file)

### 0.1.5 (2026-11-04)

- VICE snapshots (`.vsf`) are accepted next to PRG files, also in the same run. Their 64 KiB of RAM is matched as it
  is, without emulation (`--cycles` does not apply). A snapshot is recognised by its contents, not its file name. Only
  C64 snapshots are read: other machines and corrupt or truncated files give an error message. Developed with
  VICE 3.10 (GTK) arm64 on macOS.
- New option `--version` (`-V`) prints the version.
- The expected tune is the top match for all tested files, both with an index (default settings) and when reading HVSC 
  on every run. Scores of a snapshot are close to those of its PRG, a little lower for some.
- No change to the index format or to the fingerprints: an index built with 0.1.3 keeps working.

### 0.1.3 (2026-10-27)

- The emulator now runs the stable illegal 6502 opcodes (LAX, SAX, SLO, RLA, SRE, RRA, DCP, ISC, ANC, ALR, ARR, LXA,
  SBX, the extra SBC at `$eb`, and the NOP variants). Packers and players that use them used to stop the emulation
  early, so their tune was never unpacked. The unstable opcodes (XAA, LAS, SHA, SHX, TAS) and JAM still stop it.
- A PRG that was saved with load address `$0800` (a BASIC program with its leading zero byte) is now started at its
  `SYS` target, like one at `$0801`. It used to start at the load address and stop on the first byte.
- Tested against 638 intro PRGs whose tune is known: the expected tune is among the top 3 candidates for 98.7% of them
  (630 of 638), up from 97.8% (624) with 0.1.2, using an index with the default settings. The result of each PRG is in
  `2026-10-26_11-12-05_test-results.txt`.
- No change to the index format or to the fingerprints: an index built with 0.1.2 keeps working.

### 0.1.2

- initial release.

## Disclaimer

This program was vibe coded by Doc Snyder for personal use. It has not been audited. It has been tried on a set of
~600 C64 intro PRGs with known tunes (see the [changelog](#changelog)), where the right tune was among the
top 3 candidates for 98.7% of them.
Results can be wrong: always check a match manually.

**Everyone uses this program at their own risk. The author takes no responsibility whatsoever for any issues, damage,
loss or other consequences that may result from using it.**

## License

[MIT](LICENSE). Copyright (c) 2026 Doc Snyder.
