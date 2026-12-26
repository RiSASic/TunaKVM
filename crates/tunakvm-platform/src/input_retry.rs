//! A partial batch has already changed OS state. Never replay its prefix.
pub(crate) fn deliver(
    mut allowed: impl FnMut() -> bool,
    mut send: impl FnMut() -> u32,
    confirm_target: impl FnOnce() -> bool,
) -> u32 {
    if !allowed() {
        return 0;
    }
    let sent = send();
    if sent == 0 && allowed() && confirm_target() && allowed() {
        send()
    } else {
        sent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_delivery_on_protected_desktop() {
        assert_eq!(
            deliver(|| false, || panic!("unexpected input"), || false),
            0
        );
    }
    #[test]
    fn transient_failure_retries_only_once() {
        let mut calls = 0;
        assert_eq!(
            deliver(
                || true,
                || {
                    calls += 1;
                    0
                },
                || true
            ),
            0
        );
        assert_eq!(calls, 2);
    }
    #[test]
    fn partial_batch_is_never_duplicated() {
        assert_eq!(deliver(|| true, || 1, || panic!("unexpected retry")), 1);
    }
    #[test]
    fn revoke_during_foreground_check_aborts_retry() {
        let valid = std::cell::Cell::new(true);
        let mut calls = 0;
        assert_eq!(
            deliver(
                || valid.get(),
                || {
                    calls += 1;
                    0
                },
                || {
                    valid.set(false);
                    true
                }
            ),
            0
        );
        assert_eq!(calls, 1);
    }
}
