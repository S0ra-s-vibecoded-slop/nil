# [&nbsp;&nbsp;&nbsp;]
A little wrapper for xbps

Heavily inspired on VPM and Paru

`nil` is a single Rust binary that keeps the interactive search-and-install
UX and adds vpm-style subcommands plus optional parallel package prefetching.

### Usage

```sh
# Browse all packages with a preview, search, and install a selection
nil

# Search and prompt for packages to install
nil <package_name>
nil install <term...>

# Other common commands
nil search <term...>          # pipeable package search
nil update                    # update the system
nil remove <pkg...>
nil -- query -Rs vim          # explicit xbps passthrough
nil --help
```

Run `nil --help` for the full command and alias list.

### Features

- Interactive `fzf` multi-select with a name-only package list and a
  colorized `xbps-query` preview pane
- Bare `nil` browses all packages with that preview pane, like `xs`
- vpm-compatible commands and aliases (`install`, `devinstall`,
  `forceinstall`, `remove`, `autoremove`, `cleanup`, `sync`, `update`,
  `search`, `info`, `list`, `addrepo`, alternatives, and more)
- Explicit xbps passthrough with `nil -- <subcommand> [args...]`
- Optional parallel prefetch with `aria2c` before install-style transactions:
  - `-j, --jobs <N>` / `NIL_JOBS` (default `8`; `0` or `1` disables)
  - `--no-prefetch`
  - `--cachedir <dir>` / `NIL_CACHEDIR` (defaults to xbps config resolution,
    then `/var/cache/xbps`)
  - `-v, --verbose` shows commands, dry-run output, and aria2c output
  - graceful fallback: if `aria2c` is missing or prefetch fails, the normal
    `xbps-install` transaction still runs
- `--color=auto|yes|no` and `--no-color`; output piped to `head` exits cleanly

### Dependencies

Runtime:
- `xbps` tools (`xbps-install`, `xbps-query`, `xbps-remove`, ...)
- `fzf` (interactive install commands)
- `sudo` or `doas` (for privileged operations), or `NIL_ELEVATE`
- `aria2c` (optional, for parallel prefetch)

Build:
- `rust` / `cargo`
- `git` (only to clone the repository)

### Installing from source

```sh
git clone https://github.com/S0raWasTaken/nil --depth 1
cd nil
cargo install --path .
```

### Grabbing a release

The `.tar.gz` on the releases page contains the single `nil` binary. Put it
somewhere in `$PATH`, for example `/usr/local/bin` or `$HOME/.local/bin`.

### Elevation

`nil` uses `sudo -- <command>` by default, then `doas`, and runs directly when
already root with `NIL_ROOT` set. You can override the elevation command with
`NIL_ELEVATE`.

The root guard refuses to run mutating commands as root unless `NIL_ROOT` is
set. Query commands (`search`, `info`, `list`, etc.) work as any user,
including root.

### Notes

- `NIL_FZF_OPTS` appends extra options to `FZF_DEFAULT_OPTS` for the `fzf`
  selection prompt.
- `nil update` runs the prefetch flow after syncing repository indexes.
- `addrepo` is intentionally not prefetched.
- Prefetch is best effort: xbps still verifies package hashes against the
  signed repository index and re-fetches anything missing or corrupt.
