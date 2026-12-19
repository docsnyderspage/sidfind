# Building SidFind

SidFind is written in Rust. The command line tool and the matching code (`sidfind-core`) have no dependencies besides
the standard library and build the same way on every platform. The desktop app uses
[wxDragon](https://github.com/AllenDang/wxDragon) (wxWidgets for Rust) for native windows, which needs a C++ toolchain
and CMake and builds wxWidgets on the first build. For that reason a plain `cargo build` builds the command line tool
only. You need Rust 1.85 or newer (the project uses the 2024 edition).

## 1. Install Rust

All platforms: install `rustup` from <https://rustup.rs>, then check with `rustc --version`.

| OS | Extra requirements |
|---|---|
| **macOS** | Command line tools: `xcode-select --install` |
| **Linux** | A C linker, e.g. `sudo apt install build-essential` (Debian/Ubuntu), `sudo dnf install gcc` (Fedora) or `sudo pacman -S base-devel` (Arch) |
| **Windows** | rustup asks you to install the Visual Studio C++ Build Tools (the "Desktop development with C++" workload). Alternatively use the `x86_64-pc-windows-gnu` toolchain with MinGW. |

## 2. Build

```sh
git clone <this repository>
cd sidfind
cargo build --release
```

The binary is written to:

| OS | Path |
|---|---|
| macOS, Linux | `target/release/sidfind` |
| Windows | `target\release\sidfind.exe` |

Copy it anywhere on your `PATH`, or run `cargo install --path crates/sidfind-cli` to install it into `~/.cargo/bin`
(`%USERPROFILE%\.cargo\bin` on Windows).

## 3. Build the desktop app (optional)

In addition to Rust you need CMake and a C++ toolchain:

| OS | Extra requirements |
|---|---|
| **macOS** | Command line tools (as above) and CMake, e.g. `brew install cmake` |
| **Linux** | GTK 3 development files and CMake, e.g. `sudo apt install build-essential cmake pkg-config libgtk-3-dev` (more packages may be needed on your distribution) |
| **Windows** | The Visual Studio C++ Build Tools (as above, with the Windows SDK) and CMake |

```sh
cargo build --release -p sidfind-gui
```

The first build takes a few minutes because it compiles wxWidgets; later builds are fast. The program is written to
`target/release/sidfind-gui` (`target\release\sidfind-gui.exe` on Windows). It has been tried by the author on macOS
and checked in CI on Windows and Linux (the Linux build is new and has seen the least use).

## Building for another OS

The simplest way is to run the steps above on that OS. Cross-compiling works too, but needs a linker for the target
platform, which is the fiddly part:

```sh
rustup target add x86_64-pc-windows-gnu      # example: Windows from Linux/macOS (needs mingw-w64)
cargo build --release --target x86_64-pc-windows-gnu
```

The `cross` tool (<https://github.com/cross-rs/cross>) or a CI matrix on GitHub Actions
(`ubuntu-latest`, `macos-15`, `windows-latest`) are alternatives that avoid installing linkers yourself.

> Note: the unit tests run automatically on Linux, macOS and Windows (see `.github/workflows/`). The author develops and
> tries SidFind on real HVSC data on macOS only, so Linux and Windows have had less hands-on use.
