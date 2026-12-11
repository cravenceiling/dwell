use std::collections::BTreeMap;

use crate::{DeviceInfo, Millis, apps, store::Span};

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DayQuery {
    pub start_ms: Millis,
    pub end_ms: Millis,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DayDetail {
    pub start_ms: Millis,
    pub end_ms: Millis,
    pub wall_ms: Millis,
    pub device_ms: Millis,
    pub devices: Vec<DeviceDay>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeviceDay {
    pub device: DeviceInfo,
    pub total_ms: Millis,
    pub items: Vec<DayItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ItemKind {
    App,
    Site,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DayItem {
    pub key: String,
    pub name: String,
    pub kind: ItemKind,
    pub app_key: String,
    pub app_ids: Vec<String>,
    pub total_ms: Millis,
    pub sessions: Vec<Session>,
    /// Sites within this browser, including `site:` for time without a site.
    pub children: Vec<DayItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Session {
    pub start_ms: Millis,
    pub end_ms: Millis,
}

pub fn detail(query: &DayQuery, spans: &[Span], devices: &[DeviceInfo]) -> DayDetail {
    let mut result = DayDetail {
        start_ms: query.start_ms,
        end_ms: query.end_ms,
        wall_ms: 0,
        device_ms: 0,
        devices: Vec::new(),
    };
    for device in devices {
        let mut own: Vec<_> = spans
            .iter()
            .filter(|s| {
                s.device_id == device.id
                    && s.end_ms.min(query.end_ms) > s.start_ms.max(query.start_ms)
            })
            .collect();
        own.sort_by(|a, b| (a.start_ms, a.end_ms, &a.id).cmp(&(b.start_ms, b.end_ms, &b.id)));
        type ItemTotal = (DayItem, BTreeMap<String, Millis>, Millis);
        let mut grouped: BTreeMap<(String, Option<String>), ItemTotal> = BTreeMap::new();
        let mut previous_app = String::new();
        let mut previous_site = None;
        for span in own {
            let start = span.start_ms.max(query.start_ms);
            let end = span.end_ms.min(query.end_ms);
            let app_key = apps::app_key(&span.app_id);
            let site = span.domain.clone().unwrap_or_default();
            let browser = apps::is_browser(&span.app_id);
            let same_site = !browser || previous_site.as_ref() == Some(&site);
            for domain in std::iter::once(None).chain(browser.then_some(Some(site.clone()))) {
                let group = (app_key.clone(), domain.clone());
                let consecutive = previous_app == app_key
                    && (domain.is_none() || previous_site.as_ref() == domain.as_ref());
                // A browser bridges a short gap only within one site, so its total stays the sum of its sites.
                let max_gap = if same_site { 60_000 } else { 0 };
                let (item, ids, name_seen_at) = grouped.entry(group).or_insert_with(|| {
                    (
                        DayItem {
                            key: domain
                                .as_ref()
                                .map_or_else(|| format!("app:{app_key}"), |d| format!("site:{d}")),
                            name: String::new(),
                            kind: if domain.is_some() {
                                ItemKind::Site
                            } else {
                                ItemKind::App
                            },
                            app_key: if domain.is_some() {
                                String::new()
                            } else {
                                app_key.clone()
                            },
                            app_ids: Vec::new(),
                            total_ms: 0,
                            sessions: Vec::new(),
                            children: Vec::new(),
                        },
                        BTreeMap::new(),
                        0,
                    )
                });
                if item.name.is_empty() || span.end_ms > *name_seen_at {
                    item.name = domain.as_ref().map_or_else(
                        || {
                            apps::lookup(&span.app_id)
                                .map_or_else(|| span.app_name.clone(), |a| a.name.to_owned())
                        },
                        |d| {
                            if d.is_empty() {
                                "Other".into()
                            } else {
                                d.clone()
                            }
                        },
                    );
                    *name_seen_at = span.end_ms;
                }
                *ids.entry(span.app_id.clone()).or_default() += end - start;
                if let Some(last) = item
                    .sessions
                    .last_mut()
                    .filter(|last| consecutive && start.saturating_sub(last.end_ms) <= max_gap)
                {
                    last.end_ms = last.end_ms.max(end);
                } else {
                    item.sessions.push(Session {
                        start_ms: start,
                        end_ms: end,
                    });
                }
            }
            previous_app = app_key;
            previous_site = browser.then_some(site);
        }
        let mut apps = BTreeMap::new();
        let mut children: BTreeMap<String, Vec<DayItem>> = BTreeMap::new();
        for ((app_key, domain), (mut item, ids, _)) in grouped {
            let mut ids: Vec<_> = ids.into_iter().collect();
            ids.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            item.app_ids = ids.into_iter().map(|(id, _)| id).collect();
            item.total_ms = item.sessions.iter().map(|s| s.end_ms - s.start_ms).sum();
            if domain.is_some() {
                children.entry(app_key).or_default().push(item);
            } else {
                apps.insert(app_key, item);
            }
        }
        for (app_key, mut sites) in children {
            sites.sort_by(|a, b| b.total_ms.cmp(&a.total_ms).then(a.key.cmp(&b.key)));
            apps.get_mut(&app_key).expect("site has a browser").children = sites;
        }
        let mut items: Vec<_> = apps.into_values().collect();
        items.sort_by(|a, b| b.total_ms.cmp(&a.total_ms).then(a.key.cmp(&b.key)));
        let total_ms = items.iter().map(|i| i.total_ms).sum();
        if total_ms > 0 {
            result.devices.push(DeviceDay {
                device: device.clone(),
                total_ms,
                items,
            });
        }
    }
    result.devices.sort_by(|a, b| {
        b.total_ms
            .cmp(&a.total_ms)
            .then(a.device.id.cmp(&b.device.id))
    });
    result.device_ms = result.devices.iter().map(|d| d.total_ms).sum();
    let mut sessions: Vec<_> = result
        .devices
        .iter()
        .flat_map(|d| &d.items)
        .flat_map(|i| &i.sessions)
        .collect();
    sessions.sort_by_key(|s| (s.start_ms, s.end_ms));
    let mut end = query.start_ms;
    for session in sessions {
        result.wall_ms += (session.end_ms - session.start_ms.max(end)).max(0);
        end = end.max(session.end_ms);
    }
    result
}
