//! Who records the microphone, whether a camera runs, and whether the screen is captured. None
//! of these reads asks for a permission.

use super::native::string;
use crate::platform::{MicUser, Signals};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;
use objc2_core_foundation::{CFArray, CFRetained, CFString};
use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption};
use objc2_foundation::{NSArray, NSDictionary};
use std::ffi::c_void;
use std::ptr::NonNull;

pub fn signals() -> Result<Signals, String> {
    autoreleasepool(|_| {
        Ok(reading(
            mic_users()?,
            camera_running()?,
            capture_indicator()?,
        ))
    })
}

/// The Window Server shows its StatusIndicator while anything captures the screen, and also while
/// anything records the microphone, Hex's dictation included. Nothing visible without the Screen
/// Recording permission tells the two apart, so a lit indicator is always sharing, even while Hex
/// dictates: dictating during a share must not let a break cover the shared screen. Display
/// mirroring is no sign of presenting: Macs mirror to a desk monitor all day.
fn reading(mic: Vec<MicUser>, camera: bool, indicator: bool) -> Signals {
    Signals {
        mic,
        camera,
        sharing: indicator,
    }
}

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

const fn code(c: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*c)
}
/// `kAudioObjectSystemObject` and `kCMIOObjectSystemObject`.
const SYSTEM: u32 = 1;
const GLOBAL: u32 = code(b"glob");
const PROCESS_LIST: u32 = code(b"prs#");
const PROCESS_PID: u32 = code(b"ppid");
const PROCESS_BUNDLE_ID: u32 = code(b"pbid");
const PROCESS_RUNNING_INPUT: u32 = code(b"piri");
const CAMERA_LIST: u32 = code(b"dev#");
const CAMERA_RUNNING_SOMEWHERE: u32 = code(b"gone");

const fn address(selector: u32) -> Address {
    Address {
        selector,
        scope: GLOBAL,
        element: 0,
    }
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

#[link(name = "CoreMediaIO", kind = "framework")]
unsafe extern "C" {
    fn CMIOObjectGetPropertyDataSize(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn CMIOObjectGetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: u32,
        used: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

fn audio_ids(object: u32, selector: u32) -> Result<Vec<u32>, i32> {
    let address = address(selector);
    let mut size = 0;
    let status =
        unsafe { AudioObjectGetPropertyDataSize(object, &address, 0, std::ptr::null(), &mut size) };
    if status != 0 {
        return Err(status);
    }
    let mut ids = vec![0u32; size as usize / 4];
    let mut size = (ids.len() * 4) as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            &address,
            0,
            std::ptr::null(),
            &mut size,
            ids.as_mut_ptr().cast(),
        )
    };
    if status != 0 {
        return Err(status);
    }
    ids.truncate(size as usize / 4);
    Ok(ids)
}

fn audio_u32(object: u32, selector: u32) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            &address(selector),
            0,
            std::ptr::null(),
            &mut size,
            (&raw mut value).cast(),
        )
    };
    (status == 0 && size == 4).then_some(value)
}

fn audio_string(object: u32, selector: u32) -> Option<String> {
    let mut raw: *const CFString = std::ptr::null();
    let mut size = size_of::<*const CFString>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            &address(selector),
            0,
            std::ptr::null(),
            &mut size,
            (&raw mut raw).cast(),
        )
    };
    if status != 0 {
        return None;
    }
    // The getter hands over one reference, which CFRetained releases.
    let string = unsafe { CFRetained::from_raw(NonNull::new(raw.cast_mut())?) };
    Some(string.to_string()).filter(|s| !s.is_empty())
}

/// Every process recording from an input device, by Core Audio's per-process objects (macOS 14+).
fn mic_users() -> Result<Vec<MicUser>, String> {
    let processes = audio_ids(SYSTEM, PROCESS_LIST)
        .map_err(|status| format!("Core Audio's process list failed ({status})"))?;
    // A process can quit between the list and these reads; it no longer records.
    Ok(processes
        .into_iter()
        .filter(|&p| audio_u32(p, PROCESS_RUNNING_INPUT).is_some_and(|running| running != 0))
        .filter_map(|p| {
            let pid = audio_u32(p, PROCESS_PID)? as i32;
            let executable = process_name(pid);
            let name = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
                .and_then(|app| app.localizedName())
                .map(|name| name.to_string())
                .or_else(|| executable.clone());
            // Command-line tools have no bundle ID.
            let id = audio_string(p, PROCESS_BUNDLE_ID)
                .or(executable)
                .unwrap_or_else(|| format!("pid {pid}"));
            Some(MicUser {
                name: name.unwrap_or_else(|| id.clone()),
                id,
                pid,
            })
        })
        .collect())
}

fn process_name(pid: i32) -> Option<String> {
    let mut buffer = [0u8; 256];
    let len = unsafe { libc::proc_name(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    (len > 0).then(|| String::from_utf8_lossy(&buffer[..len as usize]).into_owned())
}

fn camera_running() -> Result<bool, String> {
    let list = address(CAMERA_LIST);
    let mut size = 0;
    let status =
        unsafe { CMIOObjectGetPropertyDataSize(SYSTEM, &list, 0, std::ptr::null(), &mut size) };
    if status != 0 {
        return Err(format!("CoreMediaIO's camera list failed ({status})"));
    }
    let mut cameras = vec![0u32; size as usize / 4];
    let mut used = 0;
    let status = unsafe {
        CMIOObjectGetPropertyData(
            SYSTEM,
            &list,
            0,
            std::ptr::null(),
            (cameras.len() * 4) as u32,
            &mut used,
            cameras.as_mut_ptr().cast(),
        )
    };
    if status != 0 {
        return Err(format!("CoreMediaIO's camera list failed ({status})"));
    }
    cameras.truncate(used as usize / 4);
    // A camera unplugged between the list and this read is not running.
    Ok(cameras.into_iter().any(|camera| {
        let mut running = 0u32;
        let mut used = 0;
        let status = unsafe {
            CMIOObjectGetPropertyData(
                camera,
                &address(CAMERA_RUNNING_SOMEWHERE),
                0,
                std::ptr::null(),
                4,
                &mut used,
                (&raw mut running).cast(),
            )
        };
        status == 0 && running != 0
    }))
}

fn capture_indicator() -> Result<bool, String> {
    // Every window, not only those on screen: over a full-screen app the menu bar hides and the
    // indicator sits above the display's top edge. macOS 26 still counts it as on screen, but
    // nothing promises that, and the full list costs the same. No indicator exists while idle.
    let windows = CGWindowListCopyWindowInfo(CGWindowListOption::OptionAll, 0)
        .ok_or("The window list is unavailable")?;
    // CGWindow's immutable CF collections are toll-free bridged Foundation collections.
    let windows = unsafe { &*((&*windows as *const CFArray).cast::<NSArray>()) };
    Ok(windows.iter().any(|window| {
        window.downcast_ref::<NSDictionary>().is_some_and(|w| {
            string(w, "kCGWindowOwnerName").as_deref() == Some("Window Server")
                && string(w, "kCGWindowName").as_deref() == Some("StatusIndicator")
        })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::busy::{Busy, Detector};

    #[test]
    fn a_lit_indicator_is_sharing_even_while_hex_dictates() {
        let hex = MicUser {
            id: "com.kitlangton.Hex".into(),
            name: "Hex".into(),
            pid: 20,
        };
        let signals = reading(vec![hex.clone()], false, true);
        assert!(signals.sharing);
        let mut detector = Detector::default();
        assert_eq!(detector.busy(0, &Ok(signals)), Busy::Sharing);
        assert_eq!(
            detector.busy(60_000, &Ok(reading(vec![hex], false, false))),
            Busy::Free
        );
    }

    /// Prints what the break ticker would see each second; start and stop a microphone recorder or
    /// a screen capture meanwhile.
    #[test]
    #[ignore = "reads this Mac's devices for a minute"]
    fn live_busy() {
        let mut detector = crate::busy::Detector::default();
        let start = std::time::Instant::now();
        while start.elapsed().as_secs()
            < std::env::var("DWELL_LIVE_SECS").map_or(60, |s| s.parse().unwrap())
        {
            let read = std::time::Instant::now();
            let signals = signals();
            let took = read.elapsed();
            let mic: Vec<_> = signals.iter().flat_map(|s| &s.mic).map(|u| &u.id).collect();
            let now = crate::platform::now_ms();
            println!(
                "t={:>2}s busy={:?} mic={mic:?} camera={:?} sharing={:?} read={took:.1?}",
                start.elapsed().as_secs(),
                detector.busy(now, &signals),
                signals.as_ref().map(|s| s.camera),
                signals.as_ref().map(|s| s.sharing),
            );
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
}
