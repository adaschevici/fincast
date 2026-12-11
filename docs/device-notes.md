# Device notes: Shokz OpenSwim Pro

fincast was written from Shokz's documentation, **not yet tested on real
hardware**. Everything below needs a check on an actual device. Please tick
items off (and correct them) as you verify.

## To verify on the device

- [ ] **Play order follows copy order.** Run `fincast sync` onto an empty
      device and check that files play `001`, `002`, `003`… and folders play
      `01`, `02`… If they do not, try [`fatsort`](https://fatsort.sourceforge.io/)
      on the drive and note here what worked.
- [ ] **Appending keeps the order.** Sync, listen, then sync again after new
      episodes arrived: do the new files play after the old ones?
- [ ] **After deleting files on the device**, new files may take over the freed
      directory slots and play early. `fincast sync` refuses to append in the
      cases it can detect and asks for `--rebuild`; check whether deleting the
      *first* files and then appending still plays in order.
- [ ] **Volume label is `SWIM PRO`** and the mount point is `/Volumes/SWIM PRO`
      on macOS. `fincast doctor` and `fincast sync` (without `--to`) rely on it.
- [ ] **Folder skipping** (hold Volume + or - for about 2 seconds) moves between
      fincast's `NN Name` folders in number order.
- [ ] **64 kbps mono MP3 at 44.1 kHz plays** and seeks correctly (the `speech`
      profile), as does 160 kbps stereo (`music`).
- [ ] **ID3v2.3 tags cause no trouble** (the device has no screen, but some
      players stumble over large tags; fincast writes small ones, no cover).
- [ ] **File names up to 80 characters** and folders with spaces, `&` and
      parentheses are accepted.
- [ ] **Resume** within a long file after power-off: if it does not resume,
      `--split 15` is the workaround.
- [ ] **Sync from inside a container** (only with `scripts/fincast-docker.sh`;
      `fincast --tools container sync` writes to the device directly). The
      script's `sync` goes through Docker's file sharing. Files are still
      created one at a time in order, but check that the play order is the
      same as with a direct `fincast sync`, and that Docker Desktop is allowed
      to share `/Volumes`.
- [ ] **macOS droppings.** Finder creates `._*` and `.DS_Store` files on FAT
      drives. fincast never copies hidden files, but check whether the device
      tries to play Finder's (`dot_clean` removes them).

## Known from Shokz's MP3 storage guide (as summarized in CLAUDE.md)

- MP3 mode plays MP3, AAC, M4A, FLAC, WAV, APE, WMA; 32 GB storage.
- Files are dragged onto the USB drive.
- Playback order does not reliably follow file name order.
- Folders are supported.

## Storage planning

| Profile | Size per hour | Hours in 32 GB |
|---|---|---|
| `speech` (64 kbps mono) | about 29 MB | about 1,100 |
| `music` (160 kbps stereo) | about 72 MB | about 440 |
