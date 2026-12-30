# Games tried

How far each game got on an A500 with 512 KB chip and 512 KB slow memory. Most
were played by a script and checked by still pictures, so sound and feel still
need a person. No game showed wrong graphics, and only Populous got stuck.

| Game | Got as far as |
|---|---|
| Alien Breed II | Title and credits, after a disk change |
| Cannon Fodder | First mission; saving and loading, see below |
| Cannon Fodder Christmas Special | In the game |
| Cannon Fodder 2 | Options before the game; not started yet |
| Championship Manager | First menu |
| Civilization | Intro and main menu |
| Club Football: The Manager | Choice of teams |
| Defender of the Crown | Map of England |
| Dragon's Lair | Credits and the request for disk 2 |
| Elite 2.0 | Leaving the station |
| Elite 1.0, Elite Advanced | Question about the manual |
| Eye of the Beholder | Intro, main menu, request for disk 2 |
| Football Manager 2 | Choice of a team |
| Gauntlet II | First level |
| Gauntlet III | Question about the manual |
| The Hitchhiker's Guide to the Galaxy | First commands |
| Lemmings | First level |
| Mega lo Mania | Player selection |
| The Secret of Monkey Island | First scene |
| Pinball Dreams | On the Ignition table |
| Pinball Fantasies | Choice of a table |
| Populous | In the tutorial game; see below |
| Populous II | First battle, then a question about the manual |
| The Settlers | Question about the manual |
| Syndicate | First mission |
| Turrican II | First level |
| Wings | Flight school, after two disk changes |

## Populous: black screen after the menu

The screen can stay black after a choice in the menu. Moving the mouse gets it
going again.

The game waits for the vertical blank by reading INTREQR in a loop, but its own
interrupt routine clears the same bit. The loop sees the bit only if it reads in
the few clocks before the interrupt is taken. With the mouse still, every
picture takes exactly the same time, so the loop can miss it for ever. Moving the
mouse changes the timing. Whether a real A500 gets stuck here too is not known.

## Cannon Fodder: saving

The game needs a disk in its own format:

1. Choose Save on the hill, then Format.
2. Press F12 with D for the save disk, wait three seconds and choose OK, then Yes.
   Formatting takes about three minutes, once.
3. When the game asks for disk 2, press End twice: the first press is disk 1.
4. Choose Save again, insert the save disk again, and type a name.
