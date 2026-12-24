# Testing on a console

For people who try luma3ds-oxide on a 3DS and can accept that it goes wrong. It covers what is tested, how to try it with a way back, and what to try first. The [README](../README.md) says not to install it, and everyone else uses [Luma3DS](https://github.com/LumaTeam/Luma3DS/releases).

## What is tested

Parts of this firmware and of Luma3DS got the same input on a computer, in interpreters and emulators, and other parts were compared by reading the code. These machines have no caches and no real timing, and the kernel in the test of the kernel extension is made up.

**It has not run on a console.** It can fail to start, crash or damage data. A problem with writes to the NAND cannot be excluded.

## Before you start

1. Make a NAND backup, for example with [GodMode9](https://github.com/d0k3/GodMode9), and copy it to a computer. Do this first.
2. Have a console that starts `boot.firm` from the SD card with boot9strap, and a computer with a card reader.
3. Copy the `boot.firm` and the `luma` folder of your SD card to the computer. This firmware uses the same files and can change them.
4. Create an empty file `luma/.i_am_fine_with_outdated_luma_on_nand` on the SD card.

The file in step 4 matters. A first start of a newer version, or a start without stored settings, copies `boot.firm` to CTRNAND. The console runs that copy when the SD card has none. The file stops the copy.

## Try it

1. Build `boot.firm` as the [Quick start](../README.md#quick-start) says. A New 3DS needs a build with [keys](../README.md#keys).
2. Turn the console off.
3. On the computer, rename `boot.firm` on the SD card to `boot.firm.luma3ds`.
4. Copy the new `boot.firm` to the root of the card.
5. Put the card back and turn the console on.

Run it from the SD card only. Do not install it to the NAND.

## Go back

This works also when the console does not start.

1. Turn the console off. Hold the power button if it does not react.
2. Put the SD card into the computer.
3. Delete the new `boot.firm` and rename `boot.firm.luma3ds` back to `boot.firm`.
4. Restore the `luma` folder from your copy if settings differ.
5. Put the card back and turn the console on.

## What to try first

Do these in order. Stop at the first problem, and report it in the issues of the repository.

### Boot

1. Start on an Old 3DS, and on a New 3DS with a build that has the keys.
2. Start on each system version that you have. The kernel extension searches the official kernel for the functions that it needs.
3. Start a game with a plugin and open the HOME menu. Also run a program that opens many services. Both use the most kernel stack.
4. Use a real SD card and check the screens and the backlight. Restart many times, because cache handling has no test on a computer.
5. Start DS and GBA software.
6. Look at a crash screen, and restart after it.
7. Start from FIRM0 or FIRM1, or with ntrboot. This needs a build with the keys. Installing to FIRM0 or FIRM1 writes to the NAND, so do it only with ntrboot hardware at hand.

### System modules and menus

1. Open and close many programs.
2. In the Homebrew Launcher, start `.3dsx` files with arguments, return to the launcher, and change the title for homebrew in the menu.
3. Use a 3GX plugin with its own menu and one with a swap file. Then restart the game and change to another one.
4. Start a game with LayeredFS, `code.ips` and `locale.txt` at once.
5. Use cheats with codes of the types C, D and E.
6. With GDB, attach, set breakpoints and watchpoints, use port 4003, and open files with `vFile`.
7. Cause an error screen of the system, with and without an SD card.
8. Take screenshots of 3D and of 800 pixel wide screens, make a memory dump, and use "Dump DSP firmware".
9. Use input redirection, also while wireless turns off and on.
10. Sleep, wake and power off while the debugger or input redirection runs.
