# Games tried

How far each game got on an A500 with 512 KB chip and 512 KB slow memory. Most
were played by a script and checked by still pictures, so sound and feel still
need a person. Only Alien Breed II showed something odd, and only Populous got stuck.

| Game | Got as far as |
|---|---|
| Alien Breed II | First level, with one and two players; see below |
| Cannon Fodder | First mission; saving and loading, see below |
| Cannon Fodder Christmas Special | In the game |
| Cannon Fodder 2 | Options before the game; not started yet |
| Championship Manager | First menu |
| Civilization | First turn, after three disk changes |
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
| Mega lo Mania | First island |
| The Secret of Monkey Island | First scene |
| Pinball Dreams | On the Ignition table |
| Pinball Fantasies | On the Partyland table |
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

## Second drive

Pinball Dreams, Pinball Fantasies, Mega lo Mania and Civilization find their next
disk in DF1 without a disk change. For Civilization that is disk D. 9 Fingers and
Desert Dream do the same. Eon and Hardwired only look in DF0. The others have not been tried.

## Alien Breed II: grey lines

With one player, thin grey lines sometimes run from the middle of the picture to
its bottom. The wide picture of this mode starts reading its data at DDFSTRT
$24, which takes the second of the two DMA slots of sprite 3. The sprite then
misses the word that ends it. The vAmigaTS test `blocked4` shows the same loss of
words in a photo of a real A500, so the emulator keeps it. Whether the game shows
the lines on a real A500 is not known. The narrower picture for two players
starts at $38 and has no such lines.

## Demos

| Demo | Result |
|---|---|
| Ray of Hope 2 (Majic 12) | Runs to the end; the same scenes as in a video of the demo |
| Enigma (Phenomena), Arte (Sanity), State of the Art (Spaceballs), Global Trash (The Silents) | The first two minutes look right; from DMS files |
| Eon, party version (The Black Lotus) | Runs to the end with the disk change; no reference compared |
| 9 Fingers (Spaceballs) | Runs to the end with disk B in DF1; no reference compared |
| Desert Dream (Kefrens) | Runs to the end with disk B in DF1; the same scenes as in a video of the demo |
| Hardwired (Crionics and The Silents) | Runs to the end with the disk change; the same scenes as in a video of the demo |

Eon asks for disk 2 with a small disk picture in the corner. Without a quick
change its pictures break up, which its readme warns about.

Hardwired asks for disk 2 after a minute and a half. It goes on when the right
mouse button is pressed after the disk change.

The wooden picture in Desert Dream had black patches until a write to BPLCON1
was given its delay of three pixels. The coloured patterns behind the white star
a little later are part of the demo; the video has them too.
