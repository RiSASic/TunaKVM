//! Platform-independent lifecycle primitives; no Win32 imports.
use anyhow::{bail, Context, Result};
use std::time::Duration;
/// R0 daemon is deliberately bounded. Production mode is introduced after R1 safety tests.
pub fn test_lifetime(args: impl Iterator<Item = String>) -> Result<Duration> {
    let mut args = args;
    let mut seconds = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--auto-exit-secs" if seconds.is_none() => {
                let n: u64 = args
                    .next()
                    .context("--auto-exit-secs requires a value")?
                    .parse()
                    .context("--auto-exit-secs must be a positive integer")?;
                if !(1..=3600).contains(&n) {
                    bail!("test lifetime must be 1..=3600 seconds");
                }
                seconds = Some(n);
            }
            _ => bail!("unknown or duplicate argument: {arg}"),
        }
    }
    Ok(Duration::from_secs(
        seconds.context("R0 requires --auto-exit-secs <1..3600>")?,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn parse(a: &[&str]) -> Result<Duration> {
        test_lifetime(a.iter().map(|s| s.to_string()))
    }
    #[test]
    fn rejects_unbounded_and_invalid_runs() {
        for a in [
            vec![],
            vec!["--auto-exit-secs"],
            vec!["--auto-exit-secs", "0"],
            vec!["--auto-exit-secs", "3601"],
            vec!["--auto-exit-secs", "-1"],
            vec!["--auto-exit-secs", "1", "--auto-exit-secs", "2"],
        ] {
            assert!(parse(&a).is_err(), "{a:?}");
        }
    }
    #[test]
    fn accepts_bounded_run() {
        assert_eq!(
            parse(&["--auto-exit-secs", "60"]).unwrap(),
            Duration::from_secs(60)
        );
    }
}

pub mod config;
mod endpoints;
pub mod group_store;
pub mod ipc;
pub mod runtime;

pub mod display_matrix;
pub mod modules;
mod server_client;
