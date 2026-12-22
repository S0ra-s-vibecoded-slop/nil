# [&nbsp;&nbsp;&nbsp;]
A parallel xbps helper

Inspired by VPM and Paru.

`nil` wraps xbps with parallel downloads and an interactive `fzf` picker.

https://github.com/user-attachments/assets/399627de-75b2-4738-aa57-52882bf756ea

## Parallel downloads

Before installs and updates, `nil` shows the transaction and asks for
confirmation. It then downloads missing `.xbps` packages and `.sig2`
signatures in parallel with `aria2c`. xbps still verifies and installs them.
If `aria2c` is missing or prefetch fails, `nil` runs the normal xbps
transaction.

Options and environment variables:

- `-j, --jobs <N>` / `NIL_JOBS`: parallel downloads (default `8`; `0` or `1`
  disables)
- `--no-prefetch`: skip parallel downloads
- `--cachedir <dir>` / `NIL_CACHEDIR`: package cache directory
- `-v, --verbose`: show commands, dry-run output, and raw `aria2c` output

The confirmation screen shows xbps-style disk usage. After confirmation,
`nil` prints the time until xbps exits: `[nil] elapsed: 1.234s`. Failed
downloads retry once with half the jobs. If the transaction changes while
`nil` downloads it asks again, and when it cannot re-check, xbps confirms
for itself.

**Note:** `repo-default.voidlinux.org` can return HTTP 429 errors with
parallel downloads. Most other mirrors are untested.

## Usage

```sh
nil                        # browse and install packages
nil <package>              # search and pick packages
nil install <pkg...>       # install the named packages, no picker
nil update                 # update the system
nil search <term...>       # package search
nil remove <pkg...>
nil -- query -Rs vim       # xbps passthrough
nil --help
```

In the picker, `Tab` selects several packages and `Enter` installs them all.

`nil install sl vim` skips the picker: the names go to xbps, which matches an
exact pkgname or pkgver and does no substring matching, so a typo is its error
rather than a short list. `nil install` with nothing named browses everything,
like bare `nil`. `di` and `fi` follow the same rule.

## Other features

- `fzf` picker with a name-only list and colorized package previews
- vpm-style commands and aliases
- `--color=auto|yes|no` and `--no-color`

## Dependencies

- `xbps` tools, `fzf`, and `sudo` or `doas` (or `NIL_ELEVATE`)
- `aria2c` for parallel downloads
- `xtools` (xlocate, specifically) for `nil whatprovides`

Build with `cargo`. Install from source with `cargo install --path .`, or put
a release binary in `$PATH`.

`nil` elevates with `sudo -- <command>`, then `doas`, and runs directly when
it is already root. The root guard blocks nil's own mutating commands when the
caller is root and `NIL_ROOT` is unset. `nil -- ...` is the exception: the
relay execs the xbps tool as it is, with neither elevation nor the guard.

## Notes

- `NIL_FZF_OPTS` adds options to `FZF_DEFAULT_OPTS` for `fzf`.
- Previews are cached in `$XDG_CACHE_HOME/nil/` (or `~/.cache/nil/`).
- `nil update` syncs repository indexes once and stops early if there is
  nothing to update.
- xbps still verifies signatures and re-downloads anything missing or corrupt.
