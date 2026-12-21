mod command;
mod flags;
mod help;
mod parse;
mod types;

pub use help::render_help;
pub use parse::{parse, scan_color_mode};
pub use types::{Command, GlobalOpts, Parsed};
