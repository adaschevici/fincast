# Choosing the episodes yourself

With `--pick`, `convert` first shows what it found and downloads only what
you tick:

```
fincast convert --followed --since 7d --pick     # this week's episodes of the shows you follow
fincast convert https://example.org/feed.xml --pick
```

```
 fincast  Pick episodes                           1 of 3 picked · 42:10 to listen to
╭ Episodes ─────────────────────────────────╮╭ About ────────────────────────────╮
│▾ Morning Laps                         1/2 ││ Open water                        │
│  ✓ 2026-12-14    42:10  Open water        ││ Morning Laps · 2026-12-14 · 42:10 │
│  ○ 2026-12-07    38:02  Turns             ││                                   │
│▾ A Quiet Hour                         0/1 ││ What changes when there is no     │
│  ○ 2026-12-12  1:01:30  Breathing         ││ wall to push off from, and how    │
│                                           ││ to train for it in a pool.        │
╰─────────────────────────────────── 1 of 3 ╯╰───────────────────────────────────╯
 ↑↓ move   space pick   enter download   q cancel   / search   tab next show
```

One panel lists the episodes, grouped by show, a podcast's latest episode on
top, each with its date and length. The other shows what the feed says about
the episode the cursor is on. In a narrow window the panels stand one above
the other. Keys:

| Key | What it does |
|---|---|
| Up, Down (or `k`, `j`), Page Up, Page Down, Home, End | Move. |
| Tab, Shift+Tab | To the next or the previous show. |
| Space | Pick the episode and go on to the next; on a show's line, pick all of its episodes. |
| `a`, `n` | Pick everything in the list, or nothing. |
| `/` | Search: type a word, and the list narrows to the episodes that have it in their title, their show's name or their description. Enter keeps the narrowed list, Esc shows everything again. What you picked stays picked. |
| Shift+Down, Shift+Up (or `J`, `K`) | Scroll a description that is longer than its panel. |
| Enter | Download what is picked. |
| `q`, Esc | Leave without downloading anything. |

The colours are the terminal's own; with `NO_COLOR` set the screen uses bold
and reverse only.

Before the list appears fincast looks up every link, several at the same
time (8 unless `FINCAST_LOOKUPS` says another number from 1 to 32).

Episodes that are in the output folder already are not listed. A podcast
shows its 10 latest episodes; `--limit` or `--since` list more or fewer. A
playlist is listed whole, in its own order. The files are numbered in play
order as always (oldest first for a podcast), whatever order you ticked them
in. The list needs a terminal; in a script, set `FINCAST_PICK` to `all`,
`none` or the numbers of the episodes counted down the list (`1,3,4`).
