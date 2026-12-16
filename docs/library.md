# Looking after the output folder

Everything fincast converts goes into one output folder. That folder is the
single place to arrange things: **what it holds, sorted by name, is what
`fincast sync` puts on the headphones, in that order.**

```
fincast-out/
├── 01 Design Talks/
│   ├── 001 - Opening Session Part 1 of 4.mp3
│   └── 002 - Second Session Part 2 of 4.mp3
└── 02 Morning Show/
    ├── 001 - Episode 1.mp3
    └── …
```

## One fixed place

Without a setting, the output folder is `./fincast-out`, which depends on
where you run fincast. Give it a fixed home once, in `config.toml` (its
location is shown by `fincast doctor`):

```toml
output = "/Users/me/Music/fincast"
tools = "container"
```

From then on `fincast convert <URL>`, `fincast list` and `fincast sync` work
from any directory, with no `-o`.

## The commands

```
fincast list                 # the folders in play order, and how the headphones compare
fincast list 2               # the files of folder 2
fincast move 3 1             # folder 3 plays first from now on
fincast move 2/5 1           # file 5 of folder 2 plays first in its folder
fincast rename 2 "Morning"   # a new name; the number stays
fincast remove 2/1           # delete one file (asks first; --yes skips the question)
fincast remove 3             # delete a whole folder
fincast sync --eject         # make the headphones match, then eject them
fincast sync --pick --wipe   # empty the headphones, then put on them what you choose
```

A folder or file is named by **its number in `fincast list`**, by its name,
or by any part of its name that fits only one (`fincast move design 1`). A
path works too, so the shell's tab completion can fill it in.

`fincast list` with the headphones connected:

```
/Users/me/Music/fincast
  1  01 Design Talks    2 files     36 MB  on the device
  2  02 Morning Show   12 files    340 MB  3 files to copy
The next `fincast sync` copies 3 files to /Volumes/SWIM PRO and takes 0 files off it.
```

What the commands look after for you:

- `move` renumbers the names (`01`, `02`, … and `001`, `002`, …) so that
  name order is the order you asked for. The parts of one split episode stay
  together.
- `remove` on a file keeps a note of the episode in the folder's
  `.fincast.json`, so the next `fincast convert` of the same show does not
  bring it back (`convert --force` does). Removing a whole folder forgets the
  show.
- Tags inside the MP3 files (track number, album) are not rewritten by `move`
  or `rename`. The headphones have no screen, so this only shows in other
  players.

## Doing it by hand

Finder or any file manager is fine as well: delete, rename, drag files between
folders, add MP3 files of your own, change the numbers. fincast finds a show's
folder by the `.fincast.json` inside it, not by its name. `fincast sync` reads
the folder as it is.

## How `sync` gets the play order right

The headphones do not sort by file name. Shokz says so without saying what
they do instead; see [device-notes.md](device-notes.md) for what is known.
`fincast sync` therefore:

1. writes folders and files strictly one after the other, in name order, each
   finished before the next starts;
2. gives every file a later modification time than the one before it;
3. never adds anything behind a gap. If an earlier file or folder left the
   headphones, everything after it is taken off and written again before
   anything new is added. `sync` prints each `remove` and `copy` line, and
   `--dry-run` shows them without doing anything.

To know which files are its own, `sync` keeps a small file on the headphones,
`.fincast-sync.json`, listing what it copied. Rules that follow from it:

- **Only files fincast copied are ever removed.** Music you put on the
  headphones yourself stays, also inside a fincast folder.
- If a file with the same name but other content is in the way, the folder is
  skipped and `sync` says so; `--rebuild` replaces it.
- If you point `sync` at a different output folder than last time and that
  would take files off the headphones, it stops and asks for `--rebuild`.
- A sync that was cut short (cable pulled) is noticed the next time, and that
  run starts over to be sure of the order.
- `fincast sync --rebuild` takes everything fincast copied off the headphones
  and writes it again from the start. Use it if the order ever seems wrong.
- `fincast sync --wipe` goes further and is the one exception to the first
  rule: it deletes every audio file on the headphones (MP3, AAC, M4A, FLAC,
  WAV, APE, WMA), whoever put it there, and then writes everything again. It
  names the files fincast did not copy and asks before it deletes them;
  `--yes` skips the question. Files that are not audio, hidden folders and
  Windows' `System Volume Information` are left alone.

## Choosing what goes on the headphones

The headphones have no screen and do not announce folders, and skipping
between folders with the buttons depends on the firmware (see
[device-notes.md](device-notes.md)). It is easier to keep on them only what
you want to hear next. `fincast sync --pick` shows the output folder as a
list, the collections with their files, with what the headphones hold ticked
already. Tick and untick, press Enter, and the headphones hold exactly what
is ticked: files of fincast's that are not ticked leave, a collection with
nothing ticked leaves with its folder. The output folder itself is not
changed, so nothing is lost; a later `fincast sync` without `--pick` puts
everything on again.

The list shows how long each file plays and adds up what is ticked. The
length is read from the file itself (its first frame says how many frames
follow, or else its size and bit rate do).

Together with `--wipe` the headphones start empty each time:
`fincast sync --pick --wipe --eject`. Without a terminal, `FINCAST_PICK`
gives the picks (`all`, `none`, or numbers down the list such as `1,3,4`).

What this costs: moving a folder to the front means the folders after it are
written again. Speech files are small (about 29 MB per hour), which keeps
that bearable; how long it takes on the real device is not measured yet.
