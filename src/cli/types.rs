use std::{ffi::OsString, path::PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    InstallAll,
    Preview {
        package: String,
    },
    /// `nil <term>`: search, pick, install. The picker is the point.
    Browse {
        terms: Vec<String>,
    },
    /// `nil install <pkg...>`: the names go to xbps as given, no picker.
    Install {
        terms: Vec<String>,
    },
    DevInstall {
        terms: Vec<String>,
    },
    ForceInstall {
        terms: Vec<String>,
    },
    Remove {
        packages: Vec<String>,
    },
    RemoveRecursive {
        packages: Vec<String>,
    },
    Autoremove,
    Cleanup,
    Reconfigure {
        packages: Vec<String>,
    },
    Sync,
    Update,
    Search {
        terms: Vec<String>,
    },
    SearchFile {
        file: String,
    },
    RemoteSearchFile {
        file: String,
    },
    Info {
        packages: Vec<String>,
    },
    List,
    FileList {
        package: String,
    },
    Deps {
        package: String,
    },
    Reverse {
        package: String,
    },
    RepoList,
    AddRepo {
        package: String,
    },
    ListAlternatives,
    SetAlternative {
        package: String,
    },
    WhatProvides {
        file: String,
    },
    Passthrough {
        subcommand: String,
        args: Vec<OsString>,
    },
    Help,
    Version,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ColorMode {
    #[default]
    Auto,
    Always,
    Never,
}

impl ColorMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "yes" => Some(Self::Always),
            "no" => Some(Self::Never),
            _ => None,
        }
    }

    pub fn enabled(self, is_terminal: bool) -> bool {
        match self {
            Self::Auto => is_terminal,
            Self::Always => true,
            Self::Never => false,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct GlobalOpts {
    pub yes: bool,
    pub verbose: bool,
    pub no_prefetch: bool,
    pub jobs: Option<u32>,
    pub cachedir: Option<PathBuf>,
    pub color: ColorMode,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Parsed {
    pub command: Command,
    pub opts: GlobalOpts,
}
