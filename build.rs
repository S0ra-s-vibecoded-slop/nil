use std::env;

// ANSI colours for the install note; edit these.
const BOLD: &str = "\x1b[1m";
const CYAN: &str = "\x1b[36m";
const ORANGE: &str = "\x1b[38;2;243;150;59m";
const RESET: &str = "\x1b[0m";

const DEPENDENCY_NOTE: &str = "

     {BOLD}{CYAN}Make sure you have these installed:{RESET}
     {ORANGE}xbps, fzf, sudo or doas, and aria2c{RESET}.

     {BOLD}{CYAN}Install on Void Linux:{RESET} 
     {ORANGE}sudo xbps-install -S xbps fzf sudo aria2{RESET}

     ";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("PROFILE").is_ok_and(|profile| profile == "release") {
        for line in render_note().lines() {
            println!("cargo:warning={line}");
        }
    }
}

fn render_note() -> String {
    DEPENDENCY_NOTE
        .replace("{BOLD}", BOLD)
        .replace("{CYAN}", CYAN)
        .replace("{ORANGE}", ORANGE)
        .replace("{RESET}", RESET)
}
