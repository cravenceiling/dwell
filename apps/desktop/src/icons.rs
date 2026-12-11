//! Icon lookups stay on a worker; both found and missing icons are cached by app key.

use crate::colors::{self, Lch, Rgb};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Lists draw icons at up to 20 pt; this covers a 3x display.
const ICON_PX: u32 = 64;

/// An app's icon, as drawn in lists. Equal when it is the same lookup's result.
#[derive(Clone, Debug)]
pub struct Icon(pub Arc<rune::Pixels>);

impl PartialEq for Icon {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// The icon's dominant colour.
    pub seed: Lch,
    pub icon: Option<Icon>,
}

/// `None` also reserves an in-flight lookup, so repeated frames do not spawn more workers.
#[derive(Default)]
pub struct Seeds(pub Arc<Mutex<HashMap<String, Option<Found>>>>);

impl Seeds {
    /// Calls `on_ready` on the lookup worker after storing its result.
    pub fn get_or_spawn(
        &self,
        app_key: &str,
        app_ids: &[String],
        on_ready: impl FnOnce() + Send + 'static,
    ) -> Option<Found> {
        let mut cache = self.0.lock().unwrap();
        if let Some(found) = cache.get(app_key) {
            return found.clone();
        }
        cache.insert(app_key.to_owned(), None);
        drop(cache);
        let (cache, key, ids) = (self.0.clone(), app_key.to_owned(), app_ids.to_vec());
        std::thread::spawn(move || {
            let found = crate::platform::icon_path(&key, &ids).and_then(|path| {
                // Sampled at 32 px, the size colours were tuned at.
                let (_, _, rgba) = rune::image::app_icon_rgba(&path, 32).ok()?;
                let seed = colors::dominant(rgba.as_chunks::<4>().0.iter().map(|p| {
                    (
                        Rgb {
                            r: f64::from(p[0]) / 255.,
                            g: f64::from(p[1]) / 255.,
                            b: f64::from(p[2]) / 255.,
                        },
                        f64::from(p[3]) / 255.,
                    )
                }))
                .unwrap_or(Lch {
                    l: 0.37,
                    c: 0.,
                    h: 0.,
                });
                let icon = rune::image::app_icon_rgba(&path, ICON_PX)
                    .ok()
                    .map(|(w, h, rgba)| {
                        let pixels = rune::Pixels::new();
                        pixels.set(w, h, rgba);
                        Icon(Arc::new(pixels))
                    });
                Some(Found { seed, icon })
            });
            cache.lock().unwrap().insert(key, found);
            on_ready();
        });
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn missing_icon_is_cached_and_callback_runs_on_worker() {
        let seeds = Seeds::default();
        let caller = std::thread::current().id();
        let (tx, rx) = mpsc::channel();
        let key = "dwell.unit1.nonexistent-app-684913";
        assert_eq!(
            seeds.get_or_spawn(key, &[], move || {
                tx.send(std::thread::current().id()).unwrap();
            }),
            None
        );
        assert_ne!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), caller);
        assert_eq!(seeds.0.lock().unwrap().get(key), Some(&None));
        assert_eq!(
            seeds.get_or_spawn(key, &[], || panic!("cached lookup spawned again")),
            None
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn installed_app_gets_its_icon() {
        let seeds = Seeds::default();
        let (tx, rx) = mpsc::channel();
        let finder = ["com.apple.finder".to_owned()];
        seeds.get_or_spawn("finder", &finder, move || tx.send(()).unwrap());
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let found = seeds.get_or_spawn("finder", &finder, || panic!("cached lookup spawned again"));
        assert_eq!(found.unwrap().icon.unwrap().0.size(), (64, 64));
    }

    #[test]
    fn cached_color_returns_without_lookup() {
        let seeds = Seeds::default();
        let seed = colors::hashed("app:example");
        let found = Found { seed, icon: None };
        seeds
            .0
            .lock()
            .unwrap()
            .insert("example".into(), Some(found.clone()));
        assert_eq!(
            seeds.get_or_spawn("example", &[], || panic!("cached lookup spawned again")),
            Some(found)
        );
    }
}
