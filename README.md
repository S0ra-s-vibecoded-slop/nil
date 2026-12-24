# [&nbsp;&nbsp;&nbsp;]
A parallel xbps helper

Inspired by VPM and Paru.

`nil` wraps xbps with parallel downloads and an interactive `fzf` picker.

https://github.com/user-attachments/assets/399627de-75b2-4738-aa57-52882bf756ea

## Usage

```sh
nil                        # browse and install packages
nil <package>              # search and pick packages
nil install <pkg...>       # install named packages without the picker
nil update                 # update the system
nil search <term...>       # package search
nil -- query -Rs vim       # xbps passthrough
nil --help
```

## Install

On Void Linux, install the runtime dependencies as root:

```sh
xbps-install -S xbps fzf sudo aria2     # aria2 is optional, but trust me, you want it
xbps-install -S xtools
```

Install Rust, cargo, and a C compiler as root:

```sh
xbps-install -S rust cargo gcc
```

Then build and install as your user:

```sh
cargo install nil-xbps
```

The binary is `nil`. For building from a checkout, or for `clang` and rustup,
see [DOCS.md](DOCS.md#building-from-source).

## Documentation

[DOCS.md](DOCS.md) covers commands and aliases, options, environment
variables, elevation, parallel downloads, and the picker.
