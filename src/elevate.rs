use std::{env, ffi::OsString, path::PathBuf, process::Command};

use crate::{NilError, Res};

const ROOT_GUARD_MESSAGE: &str = "\
This script runs sudo internally, there's no need to run as the root user.
Set the environment NIL_ROOT to whatever to completely ignore this";

#[derive(Debug)]
enum Elevator {
    Direct,
    Prefixed { program: OsString, args: Vec<OsString>, separator: bool },
}

pub fn root_guard() -> Res<()> {
    let is_root = unsafe { libc::geteuid() } == 0;
    if is_root && env::var_os("NIL_ROOT").is_none() {
        return Err(NilError::root_guard(ROOT_GUARD_MESSAGE));
    }
    Ok(())
}

pub fn elevated(program: &str) -> Res<Command> {
    match Elevator::detect()? {
        Elevator::Direct => Ok(Command::new(program)),
        Elevator::Prefixed { program: elevator, args, separator } => {
            let mut command = Command::new(elevator);
            command.args(args);
            if separator {
                command.arg("--");
            }
            command.arg(program);
            Ok(command)
        }
    }
}

impl Elevator {
    fn detect() -> Res<Self> {
        if let Some(custom) = env::var_os("NIL_ELEVATE") {
            let text = custom.to_string_lossy();
            let mut parts = text.split_whitespace();
            let program = parts.next().ok_or_else(|| {
                NilError::usage("NIL_ELEVATE is set but empty")
            })?;
            return Ok(Self::Prefixed {
                program: program.into(),
                args: parts.map(Into::into).collect(),
                separator: true,
            });
        }

        if find_in_path("sudo").is_some() {
            return Ok(Self::Prefixed {
                program: "sudo".into(),
                args: Vec::new(),
                separator: true,
            });
        }
        if find_in_path("doas").is_some() {
            return Ok(Self::Prefixed {
                program: "doas".into(),
                args: Vec::new(),
                separator: false,
            });
        }
        if unsafe { libc::geteuid() } == 0 {
            return Ok(Self::Direct);
        }
        Err(NilError::usage(
            "no elevation tool found (tried sudo and doas); set NIL_ELEVATE",
        ))
    }
}

pub fn find_in_path(program: &str) -> Option<PathBuf> {
    let paths = env::var_os("PATH")?;
    env::split_paths(&paths)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}
