use std::process::Command;

use crate::{NilError, Res, pkg::Package};

pub fn search(term: &str) -> Res<Vec<Package>> {
    let output = Command::new("xbps-query").args(["-Rs", term]).output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        let message = if detail.is_empty() {
            format!("xbps-query -Rs {term} failed")
        } else {
            format!("xbps-query -Rs {term} failed: {detail}")
        };
        return Err(NilError::xbps(message));
    }

    let stdout = String::from_utf8(output.stdout)?;
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(Package::new)
        .collect()
}
