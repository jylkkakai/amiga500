AMIGA 500 EMULATOR

Getting started

  1. Save your Kickstart 1.3 ROM as roms\kick13.rom. It is copyrighted and not
     included. Neither are disks.
  2. Start amiga500.exe.
  3. Press F12 for the menu and choose a disk file (ADF or DMS) for DF0. The menu
     starts in the disks folder. You can also drop a disk file on the window, or
     on amiga500.exe itself.

Windows may warn that the program is from an unknown publisher, because it is
not signed.

The menu also saves and loads states, restarts the Amiga, and has the mouse speed
and the volume. The Amiga waits while it is open.

Keys

  F12                 open or close the menu; this also gets the mouse back
  click               give the mouse to the Amiga
  End                 next disk, if there are Game A.adf, Game B.adf and so on
  F12+2, F12+1        change disks in the second drive DF1, or in DF0 again
  F11                 eject the disk
  arrows, right Ctrl  joystick and its button
  Windows and Menu    left and right Amiga key (or Page Up and Page Down)
  F12+S, F12+L        save the state of the game, or go back to it
  F12+D               insert a save disk, which is made the first time

To start with two drives, select two disk files and drop them together on
amiga500.exe, or on its window when that has no disk yet.

Changes to a disk are saved next to it, as Game.changed.adf. The original file is
never written to.

amiga500.exe --help, in a terminal, lists the options.

Source, known issues and the games tried: https://github.com/jylkkakai/amiga500

This project is not affiliated with the owners of the Amiga trademarks.
