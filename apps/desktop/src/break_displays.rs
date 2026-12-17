//! Reassign the startup overlay pool to the screens connected at each break.

pub fn assign(pool_size: usize, displays: &[(u32, bool)]) -> Vec<Option<u32>> {
    let mut ordered = displays
        .iter()
        .filter(|(_, primary)| *primary)
        .chain(displays.iter().filter(|(_, primary)| !*primary))
        .map(|(id, _)| *id);
    (0..pool_size).map(|_| ordered.next()).collect()
}

/// AppKit requires the main thread; the caller runs inside `AppHandle::update`.
pub fn current() -> Vec<(u32, bool)> {
    use objc2::{MainThreadMarker, msg_send};
    use objc2_app_kit::NSScreen;
    use objc2_foundation::NSString;

    let mtm = MainThreadMarker::new().expect("break displays run on the main thread");
    NSScreen::screens(mtm)
        .iter()
        .enumerate()
        .map(|(index, screen)| {
            // NSScreenNumber is the Core Graphics ID Rune's Native target resolves.
            let id = unsafe {
                let description: *mut objc2::runtime::AnyObject =
                    msg_send![&*screen, deviceDescription];
                let key = NSString::from_str("NSScreenNumber");
                let number: *mut objc2::runtime::AnyObject =
                    msg_send![description, objectForKey: &*key];
                msg_send![number, unsignedIntValue]
            };
            (id, index == 0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assigns_current_displays_primary_first_and_hides_unused_slots() {
        assert_eq!(assign(2, &[(10, true), (20, false)]), [Some(10), Some(20)]);
        assert_eq!(assign(2, &[(20, true)]), [Some(20), None]);
        assert_eq!(
            assign(3, &[(10, true), (20, false), (30, false)]),
            [Some(10), Some(20), Some(30)]
        );
        assert_eq!(assign(2, &[(10, false), (20, true)]), [Some(20), Some(10)]);
        assert_eq!(
            assign(2, &[(10, false), (20, false), (30, true)]),
            [Some(30), Some(10)]
        );
        assert_eq!(assign(2, &[]), [None, None]);
    }
}
