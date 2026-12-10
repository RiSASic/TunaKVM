use anyhow::{bail, Result};
use std::os::windows::fs::MetadataExt;
pub fn attributes(metadata: &std::fs::Metadata) -> Result<u32> {
    let attributes = metadata.file_attributes();
    if attributes & 0x400 != 0 {
        bail!("reparse points are not exported")
    };
    Ok(attributes)
}
