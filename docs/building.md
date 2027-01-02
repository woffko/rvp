# Build RVP from source

For a ready-made player, use the [release packages](https://github.com/woffko/rvp/releases).
The commands below assume a checkout with the native dependencies
already available. Start at the repository root.

## Linux

Use rustup with the version in [rust-toolchain.toml](../rust-toolchain.toml),
Qt 6.10 and the libmpv development files. The [CI workflow](../.github/workflows/ci.yml)
uses Qt 6.10.3. On Ubuntu it installs `libmpv-dev`, `libgl-dev`,
`libegl-dev`, `libxkbcommon-dev`, `libfontconfig1-dev` and `libfreetype-dev`.
You also need a C++ compiler and Qt's `lrelease`. Some distributions
package it separately with the Qt tools. If linking fails with GNU ld,
install `lld`.

Set `QMAKE` to the Qt installation's `bin/qmake` and `MPV_LIB_DIR` to the
directory containing `libmpv.so`. If these libraries are outside the
system search path, add the Qt and mpv library directories to
`LD_LIBRARY_PATH` for the build and for playback.

```sh
rustup show active-toolchain
cargo build --release --locked -p rvp-shell
```

The executable is `target/release/rvp` with the default Cargo output
directory. This builds the player. A release package also contains
runtimes for optional features.

## Windows

Use the Windows job in the [workflow](../.github/workflows/ci.yml)
for the toolchain, Qt and the matching libmpv import library and DLL.
Use Qt's Windows qmake for `QMAKE` and the import library folder for
`MPV_LIB_DIR`. Keep the DLLs on the loader path. The Cargo build
above produces `rvp.exe` on Windows.

## Arch Linux

The [PKGBUILD](../packaging/aur/PKGBUILD) is in this repository only.
It expects an archive of the matching checkout next to it. In a clean
checkout of beta.2, the recipe's `pkgver` is `0.1.0beta2`.

```sh
pkgver=0.1.0beta2
git archive --prefix="rvp-$pkgver/" -o "packaging/aur/rvp-$pkgver.tar.gz" HEAD
cd packaging/aur
RVP_COMMIT="$(git rev-parse HEAD)" makepkg
```

Check the recipe's version before using another revision.

## Checks

From the repository root run `cargo xtask ci` with rustfmt, Clippy
and cargo-deny installed. It checks formatting, treats Clippy warnings
as errors, runs the workspace tests and checks both dependency trees.
The [workflow](../.github/workflows/ci.yml) lists extra fixtures for
disc menus and the remote. Optional tests need their own inputs.
