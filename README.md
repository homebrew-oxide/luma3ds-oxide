# luma3ds-oxide

[![Sponsor](https://img.shields.io/badge/Sponsor-DevYukine-EA4AAA?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/DevYukine)

luma3ds-oxide is custom firmware for the Nintendo 3DS, a Rust rewrite of [Luma3DS](https://github.com/LumaTeam/Luma3DS).

**Do not install it.** It is in development, does not boot a console yet, and has not run on one. Use [Luma3DS](https://github.com/LumaTeam/Luma3DS/releases) instead.

The goal is the same `boot.firm` with the same files on the SD card, the same menus and the same system calls for other programs.

## Development

Install [rustup](https://rustup.rs/), which reads `rust-toolchain.toml`. Put [libctru-oxide](https://github.com/homebrew-oxide/libctru-oxide) in the same folder as this repository, because the system modules use it through a path.

```sh
cargo test
```

The tests run on your computer and need no console.

## License

[GPL-3.0 or later](LICENSE) with the additional terms of Luma3DS, which [NOTICE](NOTICE) repeats. The system modules `loader`, `pm`, `pxi` and `sm` are under the MIT license, like in Luma3DS.

## Acknowledgments

The design and behavior come from [Luma3DS](https://github.com/LumaTeam/Luma3DS) by Aurora Wright, TuxSH and its contributors.
