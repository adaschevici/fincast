# A separate login for fincast

Some content needs a signed-in account: age-restricted or members-only
videos, private playlists, and sometimes plain YouTube when it asks to "sign
in to confirm you're not a bot". yt-dlp can use an account's cookies for that.

Handing a download tool the cookies of the browser you use every day would
give it your real, long-lived sessions. `fincast login` avoids that: you log
in again, in a browser profile that is new, empty and temporary. That creates
a **separate session**. Only that session's cookies, for that one site, are
kept for fincast.

```
fincast login youtube        # or: fincast login linkedin
```

1. A browser window opens on a new, empty profile, at the site. For YouTube
   that is the home page: press its "Sign in" button at the top right (after
   the cookie notice, if one appears). LinkedIn opens on its login form.
2. You log in there as you normally would.
3. You go back to the terminal and press Enter.
4. fincast saves the cookies of that site, closes the window and deletes the
   temporary profile.

From then on fincast uses the login for links to that site, and only those.

```
fincast convert https://www.youtube.com/playlist?list=...   # uses the YouTube login
fincast convert <URL> --no-login                            # skips saved logins once
fincast logout youtube                                      # removes it (logout alone: all)
fincast doctor                                              # lists saved logins
```

### Without handing cookies to a download tool at all

A download made with your account's cookies is still something a site can
notice and hold against the account. On a Mac there is a route with no cookies
in it: `fincast record` plays the video in a browser and records it
([Recording instead of downloading](record.md)). By default it keeps no login at all: each run plays
in a new, empty browser profile, you sign in inside the window, and the
profile is deleted when the run ends.

If you would rather sign in once, a profile can be kept for it. That login is
separate from the one above:

```
fincast login linkedin --record     # sign in inside a profile fincast keeps
fincast record URL --keep-profile   # play there, signed in
fincast logout --recording          # delete that profile again
```

With `--record` nothing is read from the browser and no cookie file is
written; the login simply stays in a browser profile that only fincast uses.
`fincast logout` on its own removes both kinds of login.

## What this protects

- **Your everyday browser is never read.** fincast does not open your normal
  profile, and it never uses yt-dlp's `--cookies-from-browser`.
- **The login is scoped to the site.** For YouTube only `youtube.com` cookies
  are saved; the `google.com` cookies of the same login, which would reach the
  rest of your Google account, are discarded together with the temporary profile.
- **Each link gets only its own site's cookies.** A podcast feed or a LinkedIn
  link never sees the YouTube login.
- **You can revoke it on its own.** The new session shows up as a separate
  device/session in your account's security settings. Ending it there does not
  touch your normal browser's session, and the other way round.
- **With `--tools container`**, yt-dlp gets a private copy of the login inside
  its scratch folder and can see nothing else of your computer.

The saved login is a file only you can read (`logins/youtube.cookies.txt` next
to the config file; `fincast doctor` shows where). It is a login: do not share
it or commit it.

## Which browser

Firefox is used if it is installed, otherwise Chrome, Chromium, Brave or
Edge. Choose with `--browser firefox` (or `chrome`, `chromium`, `brave`,
`edge`, or the path of a browser's program), or once in the config file:

```toml
browser = "firefox"
```

The browser is only a window to log in with. It runs as a separate instance,
so your normal browser can stay open, and it does not matter which browser you
use day to day.

How the cookies get from the window to fincast differs, because the browsers
store them differently:

| | Firefox and relatives | Chrome, Chromium, Brave, Edge |
|---|---|---|
| Started as | a normal Firefox with `--profile <temporary folder>` | a normal browser with `--user-data-dir=<temporary folder>` |
| While you log in | nothing is attached to it | nothing is attached to it |
| After you press Enter | fincast reads a copy of the temporary profile's cookie database | fincast asks the browser for its cookies over a private pipe (no network port), because Chromium encrypts its database |

There is no browser-independent way to do this that the sites accept: a login
window embedded in fincast itself is exactly what Google refuses to sign in
to, and fincast does not disguise itself to get around that.

## Limits and things to know

- **Not yet tried with real accounts.** The flow is tested with a real Chrome
  and a stand-in Firefox against a local test page, because the development
  sandbox cannot reach YouTube or LinkedIn. Please report what happens on the
  first real login (see the checklist below).
- **If the page that opens is wrong** (sites move their pages), pass another
  one with `--start-url URL` and use the site's own "Sign in" button.
- **Which build am I running?** `fincast --version` shows the version, and
  `fincast login` prints the page it opens.
- **If a site refuses the login in that window**, fincast does not work around
  it. The manual route still works: log in in a private window of your browser,
  export that site's cookies as `cookies.txt`, close the window, and pass
  `--cookies FILE`.
- **Your account is still your account.** Sites can restrict accounts that are
  used with download tools. Use the login for content you are allowed to keep
  a personal offline copy of, and consider a secondary account for YouTube.
- **Sessions end.** When the site logs the session out, downloads fail with a
  sign-in message; run `fincast login` again.
- `fincast logout` deletes the file. The session itself exists on the site's
  side until it expires or you end it in your account's security settings.
- **If you stop `fincast login` with Ctrl-C**, it cannot delete the temporary
  profile at that moment, and that profile holds the session you just signed
  in to. The next `fincast login` deletes it, and so do `fincast logout` and
  `fincast clean`.
- **A login is only handed to runs that have links for its site.** A YouTube
  run never gets the LinkedIn login, and a podcast run gets neither.
- Not on Windows yet. On Linux, a Firefox installed as a snap may not be able
  to use the temporary profile; pass `--browser` with another browser.
- Where there is no browser to log in with (a server, a scheduled job), hand
  over your cookies in the `FINCAST_COOKIES` variable instead; see
  [Configuration](configuration.md).

## To verify with a real account

- [ ] `fincast login youtube` with Firefox: "Sign in" on the home page goes
      to Google's sign-in and back to YouTube, signed in. (Earlier builds
      opened a sign-in link directly and YouTube answered "Invalid url
      forwarding parameter"; since 0.1.1 the home page is opened instead.)
- [ ] Pressing Enter saves a login, and the window closes by itself.
- [ ] `fincast convert` of a video that needs sign-in works with it.
- [ ] The same with `--browser chrome`, if you use one.
- [ ] `fincast login linkedin`, and a LinkedIn post that needs sign-in.
- [ ] The login keeps working over several days without logging in again.
