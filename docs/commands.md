# Commands

```
fincast plan <URL>...        # dry run: show what would be converted, in play order
fincast convert <URL>...     # download, convert, tag and name
fincast record <URL>...      # macOS: play the video in a browser and record it instead
fincast sync                 # make the device match the output folder, in play order
fincast sync --pick          # choose from a list what goes on the device
fincast list                 # the output folder in play order, and how the device compares
fincast move 3 1             # folder 3 plays first (renumbers the names)
fincast remove 2/1           # delete file 1 of folder 2
fincast doctor               # check tools, device and configuration
fincast update-ytdlp         # update yt-dlp (with --tools container: rebuild the image)
fincast login youtube        # a separate login just for fincast (also: linkedin)
fincast logout youtube       # remove it again
fincast clean                # remove what interrupted runs left behind
fincast shows                # macOS: the shows you follow in Apple Podcasts (convert --followed takes them)
fincast examples             # examples for every command (or: fincast examples record)
COMPLETE=fish fincast | source   # switch on completion with the Tab key
```

Every command explains its options with `--help`, and every help ends with
examples to copy. `fincast examples` shows them all, ordered from the first
check of the setup to copying to the headphones; `fincast examples sync` shows
those of one command. Every link and name in them is made up: put your own in
its place. The line for the Tab key is explained in
[Completion with the Tab key](completion.md).

Where each command is explained:

| Command | Page |
|---|---|
| `plan`, `convert` | [Converting links](convert.md), [Choosing the episodes yourself](pick.md) |
| `shows` | [The shows you follow in Apple Podcasts](followed-shows.md) |
| `sync` | [Copying to the device](sync.md) |
| `list`, `move`, `rename`, `remove` | [Looking after the output folder](library.md) |
| `login`, `logout` | [A separate login for fincast](login.md) |
| `record` | [Recording instead of downloading](record.md) |
| `clean` | [Cleaning up after an interrupted run](clean.md) |
| `doctor`, `update-ytdlp` | [Install](install.md), [Keeping the tools in a container](container.md) |
| `completions` | [Completion with the Tab key](completion.md) |
