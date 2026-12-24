# luma3ds-oxide

[![Sponsor](https://img.shields.io/badge/Sponsor-DevYukine-EA4AAA?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/DevYukine)

Custom firmware for the Nintendo 3DS, a Rust rewrite of [Luma3DS](https://github.com/LumaTeam/Luma3DS) 13.5 that is meant to take the place of its `boot.firm`.

[Quick start](#quick-start) · [Keys](#keys) · [Options](#options) · [Release archive](#release-archive)

**Do not install it.** It has not run on a console yet. Use [Luma3DS](https://github.com/LumaTeam/Luma3DS/releases) until then.

## Supported features

It uses the files that Luma3DS has on the SD card, and other programs find the same services and system calls.

| Area | What is there |
| --- | --- |
| Boot | Configuration menu, chainloader, splash screens, PIN, EmuNAND, crash dumps |
| Firmware | Patches for the firmware of Old and New 3DS, system modules from `/luma/sysmodules` |
| Games | LayeredFS, code patches (`code.bin`, `code.ips`, `code.bps`), language and region per title |
| Homebrew | `.3dsx` files through `hb:ldr`, system calls of Luma3DS |
| Rosalina menu | Cheats, screenshots, screen filters, input redirection, time from the network, system settings |
| Plugins | Game plugins in the 3GX format |
| Debugger | GDB on ports 4000 to 4003 |

## Quick start

You need [rustup](https://rustup.rs/), which reads `rust-toolchain.toml`. devkitARM is not needed.

```sh
# Get the source. Cargo fetches the libraries.
git clone https://github.com/homebrew-oxide/luma3ds-oxide
cd luma3ds-oxide
# Build all programs and pack them into boot.firm.
cargo pack
```

## Keys

The repository has no keys. An Old 3DS that starts with boot9strap needs none. Everything else in this table shows an error on the console if its keys were missing in the build:

| Function | Keys |
| --- | --- |
| Firmware of the New 3DS | `secret_key_1_*` and `secret_key_2_*` |
| Encrypted firmware files on the SD card | `common_key_y_1` |
| Start by the boot ROM, from FIRM0, FIRM1 or a flashcart | All but `common_key_y_1` |

The source code of Luma3DS has all of them. Make a file from it, and keep that file out of every repository:

```sh
git clone https://github.com/LumaTeam/Luma3DS ../Luma3DS
# Read the keys from the source code.
cargo pack keys --from ../Luma3DS luma-keys.txt
# Build with them.
LUMA_KEYS=$PWD/luma-keys.txt cargo pack
```

## Options

Environment variables change what `cargo pack` does:

| Variable | Use it to |
| --- | --- |
| `HBLDR_DEFAULT_3DSX_TID` | Set the title that starts the homebrew launcher, as 16 hexadecimal digits |
| `HBLDR_DEFAULT_3DSX_TITLE_NAME` | Set the name of that title in the Rosalina menu |
| `BUILD_FOR_EXPLOIT_DEV=1` | Pack no system module but Loader, for work on exploits |
| `BUILD_FOR_GDB=1` | Pack `loader`, `sm`, `pm` and `pxi` with frame pointers. Their files for GDB are `target/armv6k-nintendo-3ds/gdb/luma-*.elf` |
| `LUMA_KEYS` | Build with [keys](#keys), as the absolute path of a file |

`boot.firm` has no signature, and loaders for homebrew do not check it. `cargo pack` adds one if the [key file of firmtool](https://github.com/homebrew-oxide/firmtool-oxide#readme) exists.

## Release archive

`cargo pack release` also makes a `.zip` for the SD card, with the name and the files of a Luma3DS release. It takes two files that are not part of this repository:

| File | Where it comes from |
| --- | --- |
| `boot.3dsx` | `cargo boot-3dsx` in [3ds-hbmenu-oxide](https://github.com/homebrew-oxide/3ds-hbmenu-oxide), the homebrew menu |
| `cacert.pem` | [curl](https://curl.se/docs/caextract.html), the certificates for `config/ssl` on the SD card |

```sh
cargo pack release ../3ds-hbmenu-oxide/target/boot.3dsx cacert.pem
```

## Documentation

| Guide | Contents |
| --- | --- |
| [Docs index](docs/README.md) | Every guide |
| [Differences from Luma3DS](docs/differences.md) | What behaves differently and why |
| [Testing on a console](docs/testing.md) | How to try it, how to go back, what to try first |

## Development

```sh
cargo test --workspace            # Run the tests, which need no console
cargo build-arm9 --release        # Build the first stage
cargo build-arm11 --release       # Build its helper on the ARM11
cargo build-k11 --release         # Build the kernel extension
cargo build-sysmodules --release  # Build the five system modules
```

To build with local checkouts of the libraries, put a `[patch."https://github.com/homebrew-oxide/<name>"]` table with the paths of their crates into `.cargo/config.toml` in the folder above this one. Do not commit the `Cargo.lock` that results.

## Contributing

Issues and pull requests are welcome. Run `cargo fmt`, `cargo clippy` and `cargo test --workspace` first, and use [Conventional Commits](https://www.conventionalcommits.org/).

## License

[GPL-3.0 or later](LICENSE) with the additional terms of Luma3DS, which [NOTICE](NOTICE) repeats. The system modules `loader`, `pm`, `pxi` and `sm` are under the MIT license, like in Luma3DS.

## Acknowledgments

The design and behavior come from [Luma3DS](https://github.com/LumaTeam/Luma3DS) by Aurora Wright, TuxSH and its contributors.
