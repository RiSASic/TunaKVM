//! Policy shared by the Windows supervisor and platform-independent tests.
#[derive(Debug, PartialEq)]
pub enum Action {
    Stop,
    Wait,
    Launch(u32),
    Keep,
}
pub fn decide(console: u32, worker: Option<u32>, stopping: bool, retry_ready: bool) -> Action {
    let target = (console != 0 && console != u32::MAX && !stopping).then_some(console);
    match (worker, target) {
        (Some(id), Some(next)) if id == next => Action::Keep,
        (Some(_), _) => Action::Stop,
        (_, Some(id)) if retry_ready => Action::Launch(id),
        _ => Action::Wait,
    }
}
#[cfg(test)]
mod tests {
    use super::{decide, Action::*};
    #[test]
    fn no_interactive_user() {
        for id in [0, u32::MAX] {
            assert_eq!(decide(id, None, false, true), Wait);
            assert_eq!(decide(id, Some(1), false, true), Stop)
        }
    }
    #[test]
    fn switch_before_launch() {
        assert_eq!(decide(2, Some(1), false, true), Stop);
        assert_eq!(decide(2, None, false, true), Launch(2))
    }
    #[test]
    fn lock_keeps_transport() {
        assert_eq!(decide(1, Some(1), false, true), Keep)
    }
    #[test]
    fn crash_backoff() {
        assert_eq!(decide(1, None, false, false), Wait);
        assert_eq!(decide(1, None, false, true), Launch(1))
    }
    #[test]
    fn shutdown_wins() {
        assert_eq!(decide(1, Some(1), true, true), Stop);
        assert_eq!(decide(1, None, true, true), Wait)
    }
}
