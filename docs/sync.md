# Copying to the device

Connect the OpenSwim Pro in MP3 mode so it shows up as a drive, then:

```
fincast sync --to "/Volumes/SWIM PRO"        # macOS
fincast sync --to "/media/$USER/SWIM PRO"    # Linux
fincast sync --to E:\                        # Windows
```

On macOS and Linux `--to` can be left out when the drive is called `SWIM PRO`.
`sync` makes the device hold what the output folder holds: it writes folders
and files strictly in name order, one at a time, gives each a later timestamp
than the one before, and takes off what you removed from the folder. It only
ever removes files it copied itself. If something earlier changed, what comes
after it is written again, so that nothing new lands in front of older files.
`--dry-run` shows what would happen; `--rebuild` starts over.

The headphones have no screen and do not say which folder is playing, so a
device that holds just what you want to hear next is the easiest to use.
Two options are for that:

```
fincast sync --pick             # choose what goes on the device
fincast sync --pick --wipe      # the same, on a device emptied first
```

`--pick` shows the output folder as a list, the collections with their files:

```
 fincast  Pick what goes on the headphones          2 of 4 picked · 2:36 to listen to
╭ Collections ──────────────────────────────╮╭ About ────────────────────────────╮
│▾ 01 Morning Laps                      1/2 ││ Turns                             │
│  ✓     1:35  Turns                        ││ 01 Morning Laps · 1:35            │
│  ○     2:10  Open water                   ││                                   │
│▾ 02 A Quiet Hour                      1/1 ││ On the headphones now.            │
│  ✓     1:01  Breathing                    ││                                   │
│▾ 03 Swim Set                          0/1 ││ File: 001 - Turns.mp3 (0.7 MB)    │
│  ○     3:20  Long and steady              ││                                   │
╰─────────────────────────────────── 1 of 4 ╯╰───────────────────────────────────╯
 ↑↓ move   space pick   enter copy   q cancel   / search   tab next collection
```

It is the screen of [`convert --pick`](pick.md) with
the same keys. What the device holds is ticked when the list opens; the top
line adds up how long the ticked files play. Enter makes the device hold
exactly what is ticked: files of fincast's that are no longer ticked leave
it, a collection with nothing ticked leaves with its folder. `q` changes
nothing. A plain `fincast sync` afterwards puts everything on again.

`--wipe` empties the device before anything is written: every audio file on
it is deleted, also what fincast did not copy there, and everything is
written again in play order. Files that are not audio stay. If files fincast
did not copy would be deleted, it names them and asks first (`--yes` answers
for you, `--dry-run` only shows what would happen). `wipe = true` in the
[configuration](configuration.md) makes that the rule; `--no-wipe` leaves it
out for one run.

Eject the drive before unplugging it. Otherwise the system warns that it was
not ejected properly, and files it had not finished writing out can be
damaged. `fincast sync --eject`
does it for you when the copying is done (macOS and Linux). Right after
copying the system is often still busy with the drive, so fincast tries for
up to about 20 seconds before it gives up and tells you why.
`eject = true` in the [configuration](configuration.md) makes that the rule;
`--no-eject` leaves it out for one run.

On macOS the first sync can fail with "Operation not permitted": the system
keeps programs off removable drives until you allow it. Switch on "Removable
Volumes" for your terminal app under System Settings > Privacy & Security >
Files and Folders and run the sync again.

How the device really orders files is the one thing fincast cannot check for
you. Please see [Device notes](device-notes.md).
