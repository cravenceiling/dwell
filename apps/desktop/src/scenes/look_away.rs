use crate::ui::look_away::LookAway;

// Headless scenes use the material's opaque fill, including on macOS.
pub fn dark(s: &mut LookAway) {
    s.until_ms = 20_000;
    s.now_ms = 7_000;
    s.total_ms = 20_000;
    s.ticking = false;
    s.keys = true;
    s.tip_index = 0;
}

pub fn long(s: &mut LookAway) {
    dark(s);
    s.until_ms = 300_000;
    s.now_ms = 150_000;
    s.total_ms = 300_000;
}

pub fn reduced(s: &mut LookAway) {
    dark(s);
    s.force_reduced = true;
}

pub fn gnome(s: &mut LookAway) {
    dark(s);
    s.keys = false;
}

pub fn ten_minutes(s: &mut LookAway) {
    dark(s);
    s.until_ms = 600_000;
    s.now_ms = 0;
    s.total_ms = 600_000;
}
