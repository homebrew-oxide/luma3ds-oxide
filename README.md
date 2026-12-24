# luma3ds-oxide

[![Sponsor](https://img.shields.io/badge/Sponsor-DevYukine-EA4AAA?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/DevYukine)

luma3ds-oxide is custom firmware for the Nintendo 3DS, a Rust rewrite of [Luma3DS](https://github.com/LumaTeam/Luma3DS).

**Do not install it.** It is in development, does not boot a console yet, and has not run on one. Use [Luma3DS](https://github.com/LumaTeam/Luma3DS/releases) instead.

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
```

The first stage does not start a firmware yet. It turns the console off.

Environment variables change what a build does:

| Variable | Use it to |
| --- | --- |
| `HBLDR_DEFAULT_3DSX_TID` | Set the title that starts the homebrew launcher, as 16 hexadecimal digits |
| `HBLDR_DEFAULT_3DSX_TITLE_NAME` | Set the name of that title in the Rosalina menu |
| `BUILD_FOR_EXPLOIT_DEV=1` | Pack no system module but Loader, for work on exploits |

`boot.firm` has no signature, and loaders for homebrew do not check it. `cargo pack` adds one if the [key file of firmtool](https://github.com/homebrew-oxide/firmtool-oxide#readme) exists.

## License

[GPL-3.0 or later](LICENSE) with the additional terms of Luma3DS, which [NOTICE](NOTICE) repeats. The system modules `loader`, `pm`, `pxi` and `sm` are under the MIT license, like in Luma3DS.

## Acknowledgments

The design and behavior come from [Luma3DS](https://github.com/LumaTeam/Luma3DS) by Aurora Wright, TuxSH and its contributors.
