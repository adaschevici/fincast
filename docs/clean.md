# Cleaning up after an interrupted run

A run that ends normally tidies up after itself. One that was stopped
(Ctrl-C, a crash, a shutdown) cannot. What it leaves:

- its scratch folder in the system's temporary directory, with downloads and
  their fragments, recordings and, with the tools in a container, a copy of
  the cookies it was using;
- the temporary browser profile of a login or a recording, with whatever was
  signed in there;
- a half-written file (`….mp3.part`) in the output folder.

```
fincast clean --dry-run      # show what would be removed
fincast clean                # remove it
fincast clean -o ~/Music/swim    # look for half-written files there
fincast clean --logins       # also sign out, like `fincast logout`
```

Finished MP3s, the folders' lists, saved logins and the profile kept for
recording stay. What a fincast that is running right now is working with is
left alone and listed; `--force` removes that too. Quit a browser window that
a stopped run left open before you clean.
