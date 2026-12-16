# Device notes: Shokz OpenSwim Pro

fincast was written from Shokz's documentation, **not yet tested on real
hardware**. Everything below needs a check on an actual device. Please tick
items off (and correct them) as you verify.

## To verify on the device

- [ ] **Play order follows `fincast sync`'s order.** Run `fincast sync` onto an
      empty device and check that files play `001`, `002`, `003`… and folders
      play `01`, `02`… `sync` both writes in that order and stamps each file
      with a later time, so this should hold whichever of the two the device
      goes by.
- [ ] **Which of the two it goes by.** To find out: on the device, with two
      files in a folder, run `touch "001 - ….mp3"` in Terminal (this makes the
      first file the newest without moving it). If the device now plays `002`
      first, it sorts by time; if it still plays `001` first, it follows the
      order of creation. Note the result here: if it sorts by time, `sync`
      could reorder by re-stamping instead of copying again.
- [ ] **Appending keeps the order.** Sync, listen, then sync again after new
      episodes arrived: do the new files play after the old ones?
- [ ] **Removing and adding.** `fincast remove` an early episode, convert new
      ones, `fincast sync`: `sync` writes the files after the gap again. Check
      that the folder still plays in number order.
- [ ] **Folder order after `fincast move`.** Move the last folder to the
      front, sync, and check that it plays first.
- [ ] **The record file is ignored.** `sync` keeps `.fincast-sync.json` in the
      device's top folder. Check that the device does not stumble over it.
- [x] **Volume label is `SWIM PRO`** and the mount point is `/Volumes/SWIM PRO`
      on macOS. `fincast doctor` and `fincast sync` (without `--to`) rely on it.
      Seen on macOS 27 in December 2026: `fincast sync` found the device by
      itself. The first sync failed with "Operation not permitted" until
      "Removable Volumes" was switched on for the terminal app (System
      Settings > Privacy & Security > Files and Folders); it worked right
      after, without restarting the terminal.
- [ ] **`fincast sync --eject`** ejects the device (`diskutil eject` on macOS,
      `udisksctl unmount` on Linux) so that the system does not warn about a
      drive that was not ejected properly. Not yet tried on a real device.
- [ ] **Folder skipping** (hold Volume + or - for about 2 seconds) moves between
      fincast's `NN Name` folders in number order. Shokz's storage guide
      says this needs a firmware update (no version named), while its button
      guide gives the same hold on Volume - to the EQ switch, so it depends
      on the firmware of the device at hand. `fincast sync --pick --wipe`
      is the way around it: keep only what is to be heard next on the device.
- [ ] **`fincast sync --wipe`** leaves nothing behind that the device still
      plays (it deletes MP3, AAC, M4A, FLAC, WAV, APE and WMA files and keeps
      everything else). Check that the device has no audio of its own in
      another format or in a hidden place.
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

## What is known about play order

- Shokz's MP3 storage guide: "playback order may not follow the filename
  order you see on your computer", and number prefixes "may not determine
  playback order by itself". It does not say what does.
  <https://shokz.com/blogs/news/openswim-pro-mp3-storage>
- The same guide: after a firmware update, folders can be skipped by holding
  Volume + or - for about 2 seconds in MP3 mode. Shokz's support page adds
  that app version 5.6.0 or later can switch playlists and choose the
  playback order. <https://shokz.com/pages/openswimpro-support>
- Pod2Swim, an app that fills the same device, states: "OpenSwim Pro plays
  files in the order they were transmitted, which maps to their file
  timestamps", and that it stamps files in ascending order.
  <https://pod2swim.com/support/>
- TrackPort, another such app, calls Shokz players "transmission-time
  devices" and warns that leftover files from earlier syncs mix into the new
  order. <https://trackport.app/>
- MP3 mode plays MP3, AAC, M4A, FLAC, WAV, APE, WMA; 32 GB storage. Files are
  dragged onto the USB drive. Folders are supported.

None of this is from a test on a device by this project (looked up
2026-12-14).

## Storage planning

| Profile | Size per hour | Hours in 32 GB |
|---|---|---|
| `speech` (64 kbps mono) | about 29 MB | about 1,100 |
| `music` (160 kbps stereo) | about 72 MB | about 440 |
