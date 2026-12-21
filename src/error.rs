use std::{error::Error, fmt, process::ExitStatus};

#[derive(Debug)]
pub struct NilError {
    pub exit_code: u8,
    pub message: String,
}

impl NilError {
    pub fn usage(message: impl Into<String>) -> Self {
        Self { exit_code: 1, message: message.into() }
    }

    pub fn root_guard(message: impl Into<String>) -> Self {
        Self { exit_code: 2, message: message.into() }
    }

    pub fn xbps(message: impl Into<String>) -> Self {
        Self { exit_code: 3, message: message.into() }
    }

    pub fn xbps_status(message: impl Into<String>, status: ExitStatus) -> Self {
        let exit_code = status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .filter(|&code| code != 0)
            .unwrap_or(3);
        Self { exit_code, message: message.into() }
    }

    #[must_use]
    pub fn broken_pipe() -> Self {
        Self { exit_code: 0, message: String::new() }
    }

    #[must_use]
    pub fn is_broken_pipe(&self) -> bool {
        self.exit_code == 0
    }
}

impl fmt::Display for NilError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for NilError {}

impl From<std::io::Error> for NilError {
    fn from(err: std::io::Error) -> Self {
        Self::usage(err.to_string())
    }
}

impl From<std::string::FromUtf8Error> for NilError {
    fn from(err: std::string::FromUtf8Error) -> Self {
        Self::xbps(err.to_string())
    }
}

pub type Res<T> = Result<T, NilError>;
