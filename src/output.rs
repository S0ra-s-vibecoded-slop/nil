use std::{
    fmt,
    io::{ErrorKind, IsTerminal, Write},
};

use crate::error::{NilError, Res};

pub(crate) fn write_stdout(args: fmt::Arguments<'_>) -> Res<()> {
    let mut stdout = std::io::stdout().lock();
    stdout.write_fmt(args).and_then(|()| stdout.flush()).map_err(|err| {
        if err.kind() == ErrorKind::BrokenPipe {
            NilError::broken_pipe()
        } else {
            NilError::usage(format!("failed to write to stdout: {err}"))
        }
    })
}

// Terminal width of a stream, with xbps's get_maxcols semantics: 0 when the
// stream is not a tty, 80 when the ioctl fails.
pub(crate) fn stdout_columns() -> usize {
    if !std::io::stdout().is_terminal() {
        return 0;
    }
    columns_via_ioctl(1)
}

pub(crate) fn stderr_columns() -> usize {
    if !std::io::stderr().is_terminal() {
        return 0;
    }
    columns_via_ioctl(2)
}

#[cfg(unix)]
fn columns_via_ioctl(fd: i32) -> usize {
    let mut ws =
        libc::winsize { ws_row: 0, ws_col: 0, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: ioctl fills ws with the current window size of fd.
    let rc = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) };
    if rc == 0 { usize::from(ws.ws_col) } else { 80 }
}

#[cfg(not(unix))]
fn columns_via_ioctl(_fd: i32) -> usize {
    80
}
