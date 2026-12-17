# Releasing

A release is a version tag. Pushing the tag starts
`.github/workflows/release.yml`, which

1. **checks** that the tag names the version in `Cargo.toml` and sits on
   `main`, runs the tests, and builds every crate from its package,
2. makes the **release on GitHub**, and
3. publishes the crates to **crates.io**, so that
   `cargo install --locked fincast` gets the new version.

Step 3 cannot be taken back: a version on crates.io can be hidden from new
installs (`cargo yank`), but never changed or replaced. A mistake is mended
with the next version number.

## Each release

1. Set the new version in `Cargo.toml`: `version` under `[workspace.package]`
   and the five `fincast-…` lines under `[workspace.dependencies]`, all the
   same. Run `cargo check` so that `Cargo.lock` follows, and commit both.
2. Push to `main` and wait for the checks to pass.
3. Tag that commit and push the tag:

   ```
   git tag -s v0.2.21 -m "fincast 0.2.21"
   git push origin v0.2.21
   ```

4. Watch the run on the repository's Actions tab. If the `crates-io`
   environment has a required reviewer (see below), the last step waits there
   for **Review deployments**.

The text of the release on GitHub can be edited afterwards; the workflow
writes the install line and the list of changes GitHub generates.

## Once: crates.io and the `crates-io` environment

The first release needs a token, because crates.io only lets a repository
publish by itself for crates that exist already.

1. Sign in at <https://crates.io> with GitHub and confirm your email address
   under Account Settings. Publishing is refused without it.
2. On GitHub, under **Settings > Environments**, make an environment named
   `crates-io`. Recommended: add yourself as a **required reviewer**, so that
   nothing reaches crates.io without a click, and under **Deployment branches
   and tags** allow only tags that match `v*`.
3. On crates.io, under **Account Settings > API Tokens**, make a token with
   the scopes `publish-new` and `publish-update` and the shortest expiry on
   offer. Put it into the environment as the secret `CARGO_REGISTRY_TOKEN`.
   It is shown once; it belongs nowhere else.
4. Push the first tag as described above.

Six crates are published: `fincast` and the five parts it is built from.
crates.io lets an account publish five new names in a row and then one every
ten minutes, so the first release pauses for about ten minutes before the last
one. That is `scripts/publish-crates.sh` waiting, not a failure.

## After the first release: no stored token

With the crates in place, crates.io can trust this repository's release
workflow directly (Trusted Publishing): the workflow proves which repository
and workflow it is, and gets a token that lasts 30 minutes.

1. On crates.io, for each of the six crates: **Settings > Trusted Publishing >
   Add**, with GitHub as the platform and

   | | |
   |---|---|
   | Repository owner | `adaschevici` |
   | Repository name | `fincast` |
   | Workflow filename | `release.yml` |
   | Environment | `crates-io` |

2. Delete the secret `CARGO_REGISTRY_TOKEN` from the environment and revoke
   the token on crates.io.

The workflow uses the secret while there is one and Trusted Publishing when
there is none, so nothing in it has to change.

## When a step fails

Use **Re-run failed jobs** on the run's page. Every step looks at what is
there first: an existing release on GitHub is kept, and a crate whose version
is already on crates.io is skipped, so a second run carries on where the
first one stopped.

- **The tag does not name the version**, or is not on `main`: nothing was
  published. Delete the tag (`git push origin :v0.2.21`, `git tag -d v0.2.21`),
  put it right and tag again.
- **A test or a package fails**: nothing was published. Fix it under a new
  commit, move the tag to it (delete and tag again) and push.
- **crates.io refused the token**: the secret is missing, expired or lacks a
  scope; or, without a secret, Trusted Publishing is not set up for every
  crate with exactly the values above.
- **Some crates are published and one failed**: fix the cause and run the
  failed job again. If the fix needs a change to the code, it needs a new
  version number as well, because the crates that are already published keep
  theirs.

## By hand

The same from your own computer, after `cargo login`:

```
cargo publish --workspace --dry-run     # packs and builds everything, uploads nothing
bash scripts/publish-crates.sh
```
