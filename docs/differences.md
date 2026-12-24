# Differences from Luma3DS

For users of Luma3DS and for authors of homebrew, plugins, cheats and system modules. This page lists what behaves differently from Luma3DS 13.5 and why. Files on the SD card, services, system calls, menus and GDB packets are the same unless a row says otherwise.

The comparison was made on a computer, not on a console. See [Testing on a console](testing.md).

## Users

| Difference | Why |
| --- | --- |
| Patches made for the program code of Luma3DS itself do not fit | The programs are written in Rust, so their code is different |
| Screenshots of screens in an unknown pixel format (values 5 to 7), or with an image outside of video memory and main memory, are black | Luma3DS reads memory that is not part of the image |
| In "Miscellaneous options", the entry that switches the homebrew title ignores the New 3DS memory mode bits of the title, also right after the start | The action of the entry is the same |
| "Dump DSP firmware" reports an error if the file cannot be closed | The file may be incomplete |
| Forcing a wireless connection stops with an error if the system cannot make a default configuration | The connection does not work in that case |
| A crash dump with sizes that do not fit is ignored | Luma3DS reads outside of the dump |
| Damaged `loader` input, such as a broken program file or patch, gives an error | Luma3DS reads or writes unrelated memory |

## Plugins and cheats

Working plugins and cheat files behave the same. The differences show with broken input or unusual codes.

| Difference | Why |
| --- | --- |
| Command 10 of `plg:ldr` gives an empty path as long as there is no plugin | Luma3DS crashes |
| Texts and lists of a command end with the last page that the program passes | Luma3DS reads memory behind it |
| Menu items show up to 55 characters | Longer texts do not fit |
| Commands 12 and 13 fail for functions that are not at an aligned address in main memory | Luma3DS uses the address anyway |
| Paths in the file for persistent parameters end after 255 bytes | Luma3DS reads memory behind them |
| Plugin file names with more than 100 bytes are cut without the memory behind them. The file is not found, as in Luma3DS | Luma3DS reads memory behind them |
| If the last game is not cleaned up when the next one starts, the cleanup happens first | The two games would share the plugin state |
| After a problem that needs a restart of the console, the plugin loader does nothing until then | Going on is not safe |
| Cheat codes of type E that end after line 256 of a cheat go on with the next code. The same goes for loops (type C) that start after line 256. Such a cheat can run some codes more than once | Luma3DS jumps back to an earlier line, mostly forever, and the console freezes |
| Codes of type E that need more lines than the memory for cheats has are invalid | They cannot be stored |
| Cheat accesses past the end of the address space are invalid | Luma3DS crashes |
| A cheat starts with the first storage selected | Luma3DS keeps the selection of another cheat |

## Programs and system modules

| Difference | Why |
| --- | --- |
| `svcGetSystemInfo` type `0x10000`, parameters `0x300` and `0x301`, report the size of this kernel extension, which is not that of Luma3DS | The values are the real size |

## GDB

| Difference | Why |
| --- | --- |
| A client that cannot attach to its process is disconnected | It hangs otherwise |
| A client that waits on port 4003 is disconnected when the server stops, or when no application came | It hangs otherwise |
| Packets without the data that they need get the reply `E8a`, and reads that do not fit into a packet get `E0c` | Luma3DS reads or writes outside of its buffers |
| Writes to kernel addresses that do not exist get the reply `E0e` | Same |
| Writes to registers stop at the end of the data | Same |
| `M` and `X` packets may be 2 bytes larger | The size check is not the same |

## People who build it

| Difference | Why |
| --- | --- |
| The source has no keys. See [Keys](../README.md#keys) for what needs them and how to make the file | Keys are not part of the repository |
| `BUILD_FOR_GDB=1` keeps the optimizer on | Code without optimization does not fit the small stacks of the system modules |
| The switches `ROSALINA_MENU_SELF_SCREENSHOT`, `BOOTDIAG_ENABLED`, `DEBUG_GDB_COMMUNICATIONS` and `LOADER_ENABLE_PASLR` do not exist | No build of Luma3DS sets them |

The switches that do exist are under [Options](../README.md#options).

## Bugs of Luma3DS that are not copied

| In Luma3DS | Here |
| --- | --- |
| Broken compressed data or system module files are not checked at boot | An error is shown |
| The configuration menu reads behind its list of boot types after a firmware launch or with ntrboot | It shows "NTR" |
| The chainloader gives a payload with one argument a random `argv[1]` | `argv[1]` is null |
| Signals to a plugin use a null pointer and crash the kernel if `srv:` is unknown or no event is set. This can happen when a process exits and in some service requests | The signal is skipped |
| `svcGetHandleInfo` type `0x10002` crashes the kernel for an object without an owner | It returns `0xD8E007F7` |
| `svcControlProcess` crashes the kernel when it asks for the memory change event of a process that closed the handle | It returns "invalid handle" |
| Information calls leave old stack contents in `r1` and `r2` after an error | Both are cleared |
| `pm` uses a null pointer for a dependency that must not start, unlocks a lock that it does not hold, and writes behind a buffer | None of these happen |
| Writing a file from the Rosalina menu loops forever if nothing can be written, for example with a full SD card | It reports an error |
| The menu key combination can become empty, a lock stays taken after "Change the menu combo", and drawing goes on after "Power off" | None of these happen |
| A failed time update from the network leaves a socket session open | The session is closed |
| An error in input redirection can apply its patches the wrong way round | It does not |
| `monitor listallhandles` writes past its buffer with more than 256 handles | It stays inside |
| The GDB server handles acknowledgements and junk bytes wrongly, loses a second watchpoint after detach, gets `syncrequestinfo` wrong in Thumb code, and leaves a process frozen after a second `vAttach` | These work |

## Bugs of Luma3DS that are kept

Programs or files may depend on these.

| Behavior |
| --- |
| A firmware launch uses only the first 82 bytes of the path of `boot.firm` |
| In `config.ini`, a minus counts twice for a number with a fraction (`-1.5` is read as 0.5), and eight digits behind the point lose precision |
| `svcBreak` from Thumb code is shown as "kernel panic" |
| Removing one system call filter turns the debugger signal off, also if other filters remain |
| A search for a session that is not known gives the next one |
| `svcGetSystemInfo` reports success for the types of the official kernel, also when the kernel returns an error |
| `svcControlMemoryUnsafe` clears only the first quarter of new linear memory |
| `svcTranslateHandle` with the handle of the current thread gives the process |
| While the HOME menu is open, any APT command wakes the plugin loader |
| `sm` never wakes clients that wait for a port that is closed |
| GDB `X` packets with escaped bytes fail, and `qSearch:memory` looks for the bytes as they are in the packet |
