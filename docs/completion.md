# Completion with the Tab key

Completion is switched on by one line that your shell runs when it starts.
The shell then asks fincast itself what can come next, so what it offers
always matches the fincast you have installed and nothing has to be renewed
after an update.

```
# fish: in ~/.config/fish/completions/fincast.fish (or config.fish)
COMPLETE=fish fincast | source

# bash: in ~/.bashrc
eval "$(COMPLETE=bash fincast)"

# zsh: in ~/.zshrc, after the line that calls compinit
source <(COMPLETE=zsh fincast)

# PowerShell: in $PROFILE
$env:COMPLETE = "powershell"; fincast | Out-String | Invoke-Expression; Remove-Item Env:\COMPLETE

# elvish: in ~/.config/elvish/rc.elv
eval (E:COMPLETE=elvish fincast | slurp)
```

Run the line once by hand to have it in the shell that is open. The `eval`
form for bash also works in the bash 3.2 that macOS comes with, where
`source <(...)` reads nothing. `fincast completions SHELL` prints the same
script as `COMPLETE=SHELL fincast`.

After that, `fincast re` and the Tab key offers `record`, `rename` and
`remove` with what each does, `fincast record --` lists its options, and
options with a fixed set of values (`--profile`, `--tools`, `--backend`,
`--order`) offer those. `login` and `logout` offer the sites, `--browser` the
browser names, and options that take a folder or a file offer those. Folder
names of your output folder are not completed: use the numbers that
`fincast list` shows.
