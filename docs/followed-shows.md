# The shows you follow in Apple Podcasts

This works on macOS, where the Podcasts app keeps its library.

If you follow shows in the Podcasts app, fincast can take the list from
there, so that you do not have to collect links:

```
fincast shows                              # the shows you follow, with their feed addresses
fincast convert --followed --since 7d      # this week's episodes of all of them
fincast plan --followed --limit 1          # look first: the latest episode of each
fincast convert --followed --since 7d --pick   # choose from this week's episodes in a list
```

To leave some shows out, write the list to a file, delete what you do not
want, and convert from the file:

```
fincast shows --links > podcasts.txt
fincast convert --from-file podcasts.txt --since 7d
```

Use `--followed` with `--since` or `--limit`: without them every episode of
every show is taken. Run again, only what is new is added.

The library remembers the feed address from the day you followed a show, and
shows move or end. When there is no feed at an address any more, fincast
first asks the address itself where it forwards to, then Apple's directory
for the show's current feed (that is what the second address on a line of
`fincast shows --links` is for), and tells you the new address so that you can
put it into your list. A show that has ended fails with a plain message; take
it off the list.

How it works: the Podcasts app keeps its library in a database in its own
folder on your Mac (`~/Library/Group Containers/….groups.com.apple.podcasts/Documents/MTLibrary.sqlite`).
fincast copies that file to a private scratch folder, reads the list of shows
from the copy (title, publisher, feed address, Apple's number of the show) and
deletes the copy. It never writes to the app's files, reads nothing about
what you played, and sends the list nowhere: the feeds are fetched from their
publishers when you convert, as for any link. No Apple account or password is
involved. The Mac has to have the shows, so the Podcasts app there must be
signed in with "Sync Library" on if you follow them on another device. macOS
may ask whether your terminal app may access data from other apps: allow it.
If you would rather not let the terminal app read other apps' data, copy the
file yourself: in Finder, open that folder (Go > Go to Folder), copy the files
whose names start with `MTLibrary.sqlite` into a folder of your own, and name
the copy:

```
fincast shows --library ~/podcasts-copy/MTLibrary.sqlite --links > podcasts.txt
fincast convert --from-file podcasts.txt --since 7d --pick
```

fincast then reads only your copy, and after the first command not even that:
the links are in `podcasts.txt`. Do it again when you follow new shows.
(`FINCAST_APPLE_PODCASTS_LIBRARY` names the copy for `--followed` too.)

Shows that have no public feed (subscriber-only ones) are listed but cannot be
converted. `fincast shows --all` also lists shows that are in the library
without being followed.
