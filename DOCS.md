# nil documentation

## Runtime dependencies

Required:

- `xbps` tools (`xbps-install`, `xbps-query`, `xbps-remove`,
  `xbps-reconfigure`, `xbps-alternatives`)
- `fzf` for the picker
- `sudo` or `doas` to elevate, or `NIL_ELEVATE` (see
  [Elevation and root guard](#elevation-and-root-guard))

Optional:

- `aria2c` for parallel downloads; without it `nil` falls back to xbps's
  normal downloads
- `xtools` (`xlocate`) for `nil whatprovides`

On Void Linux, run as root (or prefix with an elevator you already have):

```sh
xbps-install -S xbps fzf sudo
xbps-install -S aria2 xtools   # optional
```

If you use `doas`, install `doas` instead of `sudo`; `nil` checks for `sudo`
first, then `doas`.

Before running a command, `nil` checks only the dependencies that command
needs and reports missing tools together with the Void packages to install.
A missing `aria2c` is a warning, not an error, and is only checked when a
prefetch would actually run (`--no-prefetch` and `-j 0`/`-j 1` stay quiet).
`help`, `version`, passthrough, and `whatprovides` skip this check;
passthrough checks its own `xbps-<command>`, and `whatprovides` checks
`xlocate`.

## Building from source

Requirements:

- Rust 1.88 or newer with `cargo`
- A C compiler for the bundled zstd sources (`gcc` or `clang`)

No system `libzstd`, headers, or `pkg-config` is needed; the release binary
only links `libc` and `libgcc_s`.

On Void Linux:

```sh
xbps-install -S rust cargo gcc
```

Use `clang` instead of `gcc` if you prefer. Alternatively, install Rust and
cargo with [rustup](https://rustup.rs).

From a checkout:

```sh
git clone https://github.com/S0raWasTaken/nil.git
cd nil
cargo build --release
install -Dm755 target/release/nil ~/.local/bin/nil
```

Or install from a checkout with `cargo install --path .`, or from crates.io
with `cargo install nil-xbps`. The installed binary is `nil`.

## Commands and aliases

| Command | Alias(es) | Description |
| --- | --- | --- |
| `install <pkg...>` | `i` | Install the given packages |
| `devinstall <pkg...>` | `di` | Install plus `-devel` packages |
| `forceinstall <pkg...>` | `fi` | Force install packages |
| `remove <pkg...>` | `rm` | Remove packages |
| `removerecursive <pkg...>` | `rr` | Remove with dependencies |
| `autoremove` | `ar` | Remove orphaned packages |
| `cleanup` | `cl`, `clean` | Clean outdated cache entries |
| `reconfigure <pkg...>` | `rc` | Reconfigure installed packages |
| `sync` | `sy` | Sync repository data |
| `update` | `up`, `upgrade` | Update the system |
| `search <term...>` | `s` | Search packages |
| `searchfile <file>` | `sf` | Find local package by file |
| `remotesearchfile <file>` | `rsf` | Find remote package by file |
| `info <pkg...>` | `in` | Show package information |
| `list` | `ls` | List installed packages |
| `filelist <pkg>` | `fl` | List files in remote package |
| `deps <pkg>` | `dep` | Show package dependencies |
| `reverse <pkg>` | `rv` | Show reverse dependencies |
| `repolist` | `rl`, `lr`, `listrepos` | List configured repositories |
| `addrepo <pkg>` | | Install repo package and sync |
| `listalternatives` | `la` | List alternative groups |
| `setalternative <pkg>` | `sa` | Set alternatives for package |
| `whatprovides <file>` | `wp` | Find package providing file |
| `help` | `-h`, `--help` | Show help |

Bare `nil` browses all packages. `nil <terms...>` searches for the terms and
opens the picker. In the picker, `Tab` selects several packages and `Enter`
installs them all; canceling leaves everything untouched.

### Named installs

`nil install sl vim` skips the picker: the names go to xbps, which matches an
exact pkgname or pkgver and does no substring matching, so a typo is its error
rather than a short list. `nil install` with nothing named browses everything,
like bare `nil`. `di` and `fi` follow the same rule.

`devinstall` installs the selection and its `-devel` siblings. A picker
selection `foo-1.0_1` adds `foo-devel`; named terms get `-devel` appended to
the name as typed, so `nil di foo-bar` asks xbps for `foo-bar` and
`foo-bar-devel`. `forceinstall` passes `-f` to `xbps-install`.

### Passthrough

`nil -- <xbps-command> [args...]` runs `xbps-<command>` with the arguments
unchanged. It does not elevate or apply the root guard, and checks only that
`xbps-<command>` exists in `PATH`. For example:

```sh
nil -- query -Rs vim
nil -- remove foo
```

### whatprovides

`nil whatprovides <file>` runs `xlocate <file>`. It needs `xtools` and an
up-to-date locate database (`xlocate -S`). If you only need remote package
contents, `nil remotesearchfile <file>` uses xbps instead.

## Options

| Option | Description |
| --- | --- |
| `-y`, `--yes` | Assume yes for `xbps-install` prompts |
| `-j`, `--jobs <N>` | Max parallel downloads (default `8`; `0` or `1` disables) |
| `--no-prefetch` | Skip the `aria2c` prefetch stage |
| `--cachedir <dir>` | Package cache directory |
| `-v`, `--verbose` | Show commands, dry-run output, and raw `aria2c` output |
| `--color=<when>` | Colorize output: `auto`, `yes`, or `no` (default `auto`) |
| `--no-color` | Disable colorized output |
| `-h`, `--help` | Show help |
| `--version` | Show version |

`--jobs`, `--color`, and `--cachedir` also accept `=` (for example
`--jobs=4`).

## Environment variables

| Variable | Description |
| --- | --- |
| `NIL_JOBS` | Default parallel jobs when `--jobs` is not set. Default `8`; `0` or `1` disables prefetching. An invalid value warns and falls back to `8`. |
| `NIL_CACHEDIR` | Default package cache directory when `--cachedir` is not set. |
| `NIL_ELEVATE` | Command prefix used instead of `sudo`/`doas`. |
| `NIL_FZF_OPTS` | Extra options appended to `FZF_DEFAULT_OPTS` for `fzf`. |
| `NIL_ROOT` | When set to any value, disables the root guard. |
| `XDG_CACHE_HOME` | Base directory for preview cache; defaults to `~/.cache`. |

## Elevation and root guard

Mutating commands (installs, removals, updates, `sync`, `addrepo`,
`reconfigure`, `setalternative`, `autoremove`, `cleanup`) need elevation.
`nil` chooses an elevator in this order:

1. `NIL_ELEVATE`, if set. Its value is split on whitespace into a program and
   arguments, and `nil` runs it as `<value> -- <xbps-command> ...`. For
   example, `NIL_ELEVATE="doas"` or `NIL_ELEVATE="sudo -E"`. An empty value is
   an error.
2. `sudo`, if found in `PATH`: `sudo -- <xbps-command> ...`.
3. `doas`, if found in `PATH`: `doas <xbps-command> ...`.
4. If already running as root, the command runs directly.

If none is available, `nil` exits with an error telling you to install an
elevation tool or set `NIL_ELEVATE`.

The root guard is separate: `nil` refuses its own mutating commands when run
as root with `NIL_ROOT` unset, because `nil` normally runs `sudo` internally.
Set `NIL_ROOT=1` to acknowledge this and run as root anyway. Read-only
commands and passthrough are unaffected.

## Parallel downloads

Before installs and updates, `nil` shows the transaction and asks for
confirmation. It then downloads missing `.xbps` packages and `.sig2`
signatures in parallel with `aria2c`. xbps still verifies and installs them.
If `aria2c` is missing or prefetch fails, `nil` runs the normal xbps
transaction.

The confirmation screen shows xbps-style disk usage. After confirmation,
`nil` prints the time until xbps exits: `[nil] elapsed: 1.234s`. Failed
downloads retry once with half the jobs; incomplete downloads are removed so
xbps does not try to verify them. If the transaction changes while `nil`
downloads, it asks again, and when it cannot re-check, xbps confirms for
itself.

The cache directory follows xbps's configuration (`rootdir` and `cachedir`)
unless `--cachedir` or `NIL_CACHEDIR` overrides it; the override is also
passed to `xbps-install`.

**Note:** `repo-default.voidlinux.org` can return HTTP 429 errors with
parallel downloads. Most other mirrors are untested.

## Picker and previews

The `fzf` picker lists package names and shows a colorized package preview.
Previews are cached in `$XDG_CACHE_HOME/nil/preview-v1.cache` (or
`~/.cache/nil/preview-v1.cache`), built from repository metadata.

- `NIL_FZF_OPTS` is appended to `FZF_DEFAULT_OPTS` for `nil`'s picker.
- `--color`, `--no-color`, and `NIL_FZF_OPTS` control output and picker
  colors.

## Other notes

- `nil update` syncs repository indexes once and stops early if there is
  nothing to update.
- xbps still verifies signatures and re-downloads anything missing or corrupt.
