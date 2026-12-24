// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Texts of the configuration menu, in code page 437.

/// Options with several choices. A mark goes behind each `(`.
#[rustfmt::skip]
pub(crate) const MULTI: [&[u8]; 6] = [
    b"Default EmuNAND: 1( ) 2( ) 3( ) 4( )",
    b"Screen brightness: 4( ) 3( ) 2( ) 1( )",
    b"Splash: Off( ) Before( ) After( ) payloads",
    b"PIN lock: Off( ) 4( ) 6( ) 8( ) digits",
    b"New 3DS CPU: Off( ) Clock( ) L2( ) Clock+L2( )",
    b"Hbmenu autoboot: Off( ) 3DS( ) DSi( )",
];

/// Options that are on or off, then the two actions.
#[rustfmt::skip]
pub(crate) const SINGLE: [&[u8]; 8] = [
    b"( ) Autoboot EmuNAND",
    b"( ) Enable loading external FIRMs and modules",
    b"( ) Enable game patching",
    b"( ) Redirect app. syscore threads to core2",
    b"( ) Show NAND or user string in System Settings",
    b"( ) Show GBA boot screen in patched AGB_FIRM",
    b"\n\
     Boot chainloader",
    b"Save and exit",
];

/// Help for the bottom screen, first for [`MULTI`] and then for [`SINGLE`].
#[rustfmt::skip]
pub(crate) const DESCRIPTIONS: [&[u8]; 14] = [
    b"Select the default EmuNAND.\n\
     \n\
     It will be booted when no directional\n\
     pad buttons are pressed (Up/Right/Down\n\
     /Left equal EmuNANDs 1/2/3/4).",
    b"Select the screen brightness.",
    b"Enable splash screen support.\n\
     \n\
     \t* 'Before payloads' displays it\n\
     before booting payloads\n\
     (intended for splashes that display\n\
     button hints).\n\
     \n\
     \t* 'After payloads' displays it\n\
     afterwards.\n\
     \n\
     Edit the duration in config.ini (3s\n\
     default).",
    b"Activate a PIN lock.\n\
     \n\
     The PIN will be asked each time\n\
     Luma3DS boots.\n\
     \n\
     4, 6 or 8 digits can be selected.\n\
     \n\
     The ABXY buttons and the directional\n\
     pad buttons can be used as keys.\n\
     \n\
     A message can also be displayed\n\
     (refer to the wiki for instructions).",
    b"Select the New 3DS CPU mode.\n\
     \n\
     This won't apply to\n\
     New 3DS exclusive/enhanced games.\n\
     \n\
     'Clock+L2' can cause issues with some\n\
     games.",
    b"Enable autobooting into homebrew menu,\n\
     either into 3DS or DSi mode.\n\
     \n\
     Autobooting into a gamecard title is\n\
     not supported.\n\
     \n\
     Refer to the \"autoboot\" section in the\n\
     configuration file to configure\n\
     this feature.",
    b"If enabled, an EmuNAND\n\
     will be launched on boot.\n\
     \n\
     Otherwise, SysNAND will.\n\
     \n\
     Hold L on boot to switch NAND.\n\
     \n\
     To use a different EmuNAND from the\n\
     default, hold a directional pad button\n\
     (Up/Right/Down/Left equal EmuNANDs\n\
     1/2/3/4).",
    b"Enable loading external FIRMs and\n\
     system modules.\n\
     \n\
     This isn't needed in most cases.\n\
     \n\
     Refer to the wiki for instructions.",
    b"Enable overriding the region and\n\
     language configuration and the usage\n\
     of patched code binaries, exHeaders,\n\
     IPS code patches and LayeredFS\n\
     for specific games.\n\
     \n\
     Also makes certain DLCs for out-of-\n\
     region games work.\n\
     \n\
     Refer to the wiki for instructions.",
    b"Redirect app. threads that would spawn\n\
     on core1, to core2 (which is an extra\n\
     CPU core for applications that usually\n\
     remains unused).\n\
     \n\
     This improves the performance of very\n\
     demanding games (like Pok\x82mon US/UM)\n\
     by about 10%. Can break some games\n\
     and other applications.\n",
    b"Enable showing the current NAND:\n\
     \n\
     \t* Sys  = SysNAND\n\
     \t* Emu  = EmuNAND 1\n\
     \t* EmuX = EmuNAND X\n\
     \n\
     or a user-defined custom string in\n\
     System Settings.\n\
     \n\
     Refer to the wiki for instructions.",
    b"Enable showing the GBA boot screen\n\
     when booting GBA games.",
    b"Boot to the Luma3DS chainloader menu.",
    b"Save the changes and exit. To discard\n\
     any changes press the POWER button.\n\
     Use START as a shortcut to this entry.",
];
