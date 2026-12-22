#![expect(
    dead_code,
    reason = "expanded palette; several constants are used by later commands"
)]
// Colours for console messages

pub const RESET: &str = "\x1b[0m";
pub const BOLD: &str = "\x1b[1m";
pub const BDIM: &str = concat!("\x1b[2m", "\x1b[1m");
pub const RED: &str = "\x1b[31m";
pub const GREEN: &str = "\x1b[32m";
// Truecolor for the two columns the help tells apart, so a theme whose
// green and yellow sit at the same hue cannot merge them.
pub const YELLOW: &str = "\x1b[38;2;243;150;59m"; // #F3963B
pub const BLUE: &str = "\x1b[34m";
pub const MAGENTA: &str = "\x1b[35m";
pub const CYAN: &str = "\x1b[36m";
pub const BCYAN: &str = concat!("\x1b[36m", "\x1b[1m");
pub const LGREEN: &str = "\x1b[38;2;152;195;121m"; // #98C379
pub const WHITE: &str = "\x1b[37m";
pub const BWHT: &str = concat!("\x1b[37m", "\x1b[1m");
