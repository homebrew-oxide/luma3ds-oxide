# luma3ds-oxide

[![Sponsor](https://img.shields.io/badge/Sponsor-DevYukine-EA4AAA?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/DevYukine)

luma3ds-oxide is custom firmware for the Nintendo 3DS, a Rust rewrite of [Luma3DS](https://github.com/LumaTeam/Luma3DS).

**Do not install it.** It is in development and has not run on a console yet. The plugin loader and the debugger are missing. Use [Luma3DS](https://github.com/LumaTeam/Luma3DS/releases) instead.

The goal is the same `boot.firm` with the same files on the SD card, the same menus and the same system calls for other programs.

## Development

Install [rustup](https://rustup.rs/), which reads `rust-toolchain.toml`. Put these repositories in the same folder as this one:

| Repository | Needed for |
| --- | --- |
| [libctru-oxide](https://github.com/homebrew-oxide/libctru-oxide) | Everything, the system modules use it |
| [firmtool-oxide](https://github.com/homebrew-oxide/firmtool-oxide) | `cargo pack` |
| [project-ctr-oxide](https://github.com/homebrew-oxide/project-ctr-oxide) | `cargo pack` |

```sh
cargo test                        # Run the tests, which need no console
cargo pack                        # Build all programs and pack them into boot.firm
cargo build-arm9 --release        # Build the first stage
cargo build-arm11 --release       # Build its helper on the ARM11
cargo build-k11 --release         # Build the kernel extension
cargo build-sysmodules --release  # Build the five system modules
# Also make the archive for the SD card
cargo pack release ../3ds-hbmenu-oxide/target/boot.3dsx cacert.pem
```

The archive has the files and the name of a Luma3DS release. Nothing is downloaded for it, so it needs two files:

| File | Where it comes from |
| --- | --- |
| `boot.3dsx` | `cargo boot-3dsx` in [3ds-hbmenu-oxide](https://github.com/homebrew-oxide/3ds-hbmenu-oxide), the homebrew menu |
| `cacert.pem` | [curl](https://curl.se/docs/caextract.html), the certificates for `config/ssl` on the SD card |

Environment variables change what a build does:

| Variable | Use it to |
| --- | --- |
| `HBLDR_DEFAULT_3DSX_TID` | Set the title that starts the homebrew launcher, as 16 hexadecimal digits |
| `HBLDR_DEFAULT_3DSX_TITLE_NAME` | Set the name of that title in the Rosalina menu |
| `BUILD_FOR_EXPLOIT_DEV=1` | Pack no system module but Loader, for work on exploits |
| `BUILD_FOR_GDB=1` | Pack `loader`, `sm`, `pm` and `pxi` with frame pointers. Their files for GDB are `target/armv6k-nintendo-3ds/gdb/luma-*.elf` |
| `LUMA_KEYS` | Build with [keys](#keys), as the absolute path of a file |

`boot.firm` has no signature, and loaders for homebrew do not check it. `cargo pack` adds one if the [key file of firmtool](https://github.com/homebrew-oxide/firmtool-oxide#readme) exists.

## Keys

The repository has no keys. An Old 3DS that starts with boot9strap needs none. Everything else in this table shows an error on the console if its keys were missing in the build:

| Function | Keys |
| --- | --- |
| Firmware of the New 3DS | `secret_key_1_*` and `secret_key_2_*` |
| Encrypted firmware files on the SD card | `common_key_y_1` |
| Start by the boot ROM, from FIRM0, FIRM1 or a flashcart | All but `common_key_y_1` |

The source code of Luma3DS has all of them. Make a file from it, and keep that file out of every repository:

```sh
cargo pack keys --from ../Luma3DS luma-keys.txt    # Read the keys from a clone of Luma3DS
LUMA_KEYS=$PWD/luma-keys.txt cargo pack            # Build with them
```

## License

[GPL-3.0 or later](LICENSE) with the additional terms of Luma3DS, which [NOTICE](NOTICE) repeats. The system modules `loader`, `pm`, `pxi` and `sm` are under the MIT license, like in Luma3DS.

## Acknowledgments

The design and behavior come from [Luma3DS](https://github.com/LumaTeam/Luma3DS) by Aurora Wright, TuxSH and its contributors.
