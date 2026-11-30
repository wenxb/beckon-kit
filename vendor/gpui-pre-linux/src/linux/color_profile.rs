//! Linux display ICC profile discovery via `colord` (DBus) and X11 `_ICC_PROFILE`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use ashpd::zbus::{Connection, Proxy, zvariant::OwnedObjectPath};
use calloop::{EventSource, Poll, PostAction, Readiness, Token, TokenFactory, channel};
use futures::StreamExt as _;
use gpui::{BackgroundExecutor, Task};
use gpui_wgpu::DisplayColorLut;

const COLORD_SERVICE: &str = "org.freedesktop.ColorManager";
const COLORD_PATH: &str = "/org/freedesktop/ColorManager";
const COLORD_INTERFACE: &str = "org.freedesktop.ColorManager";
const COLORD_DEVICE_INTERFACE: &str = "org.freedesktop.ColorManager.Device";
const COLORD_PROFILE_INTERFACE: &str = "org.freedesktop.ColorManager.Profile";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DisplayIccEntry {
    pub(crate) connector: Option<String>,
    pub(crate) vendor: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) is_primary: bool,
    pub(crate) profile_path: PathBuf,
    pub(crate) lut: Option<Arc<DisplayColorLut>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DisplayIccProfiles {
    entries: Vec<DisplayIccEntry>,
}

impl DisplayIccProfiles {
    #[cfg(test)]
    pub(crate) fn from_entries(entries: Vec<DisplayIccEntry>) -> Self {
        Self { entries }
    }

    pub(crate) fn fallback_primary(&self) -> Option<Arc<DisplayColorLut>> {
        self.entries
            .iter()
            .find(|entry| entry.is_primary)
            .or_else(|| self.entries.first())
            .and_then(|entry| entry.lut.clone())
    }

    pub(crate) fn match_output(
        &self,
        connector: Option<&str>,
        make: Option<&str>,
        model: Option<&str>,
    ) -> Option<Arc<DisplayColorLut>> {
        if self.entries.is_empty() {
            return None;
        }
        let connector = trimmed_non_empty(connector);
        let make = trimmed_non_empty(make);
        let model = trimmed_non_empty(model);

        if let Some(conn) = connector
            && let Some(entry) = self.entries.iter().find(|entry| {
                entry
                    .connector
                    .as_deref()
                    .and_then(|v| trimmed_non_empty(Some(v)))
                    .is_some_and(|v| v.eq_ignore_ascii_case(conn))
            })
        {
            return entry.lut.clone();
        }

        if let Some(model) = model {
            if let Some(make) = make
                && let Some(entry) = self.entries.iter().find(|entry| {
                    models_match(entry.model.as_deref(), model)
                        && vendors_match(entry.vendor.as_deref(), make)
                })
            {
                return entry.lut.clone();
            }
            if let Some(entry) = self
                .entries
                .iter()
                .find(|entry| models_match(entry.model.as_deref(), model))
            {
                return entry.lut.clone();
            }
        }

        if connector.is_none() && make.is_none() && model.is_none() {
            return self.fallback_primary();
        }
        None
    }
}

pub(crate) struct ColorProfileEventSource {
    rx: channel::Channel<DisplayIccProfiles>,
    _task: Task<()>,
}

impl ColorProfileEventSource {
    pub(crate) fn new(background_executor: &BackgroundExecutor) -> Self {
        let (tx, rx) = channel::channel();
        let task = background_executor.spawn(watch_colord_profiles(tx));
        Self { rx, _task: task }
    }
}

impl EventSource for ColorProfileEventSource {
    type Event = DisplayIccProfiles;
    type Metadata = ();
    type Ret = ();
    type Error = channel::ChannelError;

    fn process_events<F>(
        &mut self,
        readiness: Readiness,
        token: Token,
        mut callback: F,
    ) -> Result<PostAction, Self::Error>
    where
        F: FnMut(Self::Event, &mut Self::Metadata) -> Self::Ret,
    {
        self.rx.process_events(readiness, token, |evt, metadata| {
            if let channel::Event::Msg(profiles) = evt {
                callback(profiles, metadata);
            }
        })
    }

    fn register(
        &mut self,
        poll: &mut Poll,
        token_factory: &mut TokenFactory,
    ) -> calloop::Result<()> {
        self.rx.register(poll, token_factory)
    }

    fn reregister(
        &mut self,
        poll: &mut Poll,
        token_factory: &mut TokenFactory,
    ) -> calloop::Result<()> {
        self.rx.reregister(poll, token_factory)
    }

    fn unregister(&mut self, poll: &mut Poll) -> calloop::Result<()> {
        self.rx.unregister(poll)
    }
}

type LutCache = HashMap<(PathBuf, Option<SystemTime>), Option<Arc<DisplayColorLut>>>;

async fn watch_colord_profiles(tx: channel::Sender<DisplayIccProfiles>) {
    let Ok(conn) = Connection::system().await else {
        return;
    };
    let Ok(manager) = Proxy::new(&conn, COLORD_SERVICE, COLORD_PATH, COLORD_INTERFACE).await else {
        return;
    };

    let mut lut_cache = LutCache::new();
    let mut last_sent: Option<DisplayIccProfiles> = None;

    if let Ok(profiles) = query_colord_profiles(&conn, &manager, &mut lut_cache).await {
        last_sent = Some(profiles.clone());
        if tx.send(profiles).is_err() {
            return;
        }
    }

    let Ok(mut signals) = manager.receive_all_signals().await else {
        return;
    };

    while let Some(_signal) = signals.next().await {
        if let Ok(profiles) = query_colord_profiles(&conn, &manager, &mut lut_cache).await
            && last_sent.as_ref() != Some(&profiles)
        {
            last_sent = Some(profiles.clone());
            if tx.send(profiles).is_err() {
                return;
            }
        }
    }
}

async fn query_colord_profiles(
    conn: &Connection,
    manager: &Proxy<'_>,
    lut_cache: &mut LutCache,
) -> ashpd::zbus::Result<DisplayIccProfiles> {
    let device_paths: Vec<OwnedObjectPath> =
        manager.call("GetDevicesByKind", &("display",)).await?;
    let mut entries = Vec::with_capacity(device_paths.len());

    for device_path in device_paths {
        let Ok(device) = Proxy::new(
            conn,
            COLORD_SERVICE,
            device_path.as_str(),
            COLORD_DEVICE_INTERFACE,
        )
        .await
        else {
            continue;
        };

        if !device
            .get_property::<bool>("Enabled")
            .await
            .unwrap_or(false)
        {
            continue;
        }
        let colorspace = device
            .get_property::<String>("Colorspace")
            .await
            .unwrap_or_default();
        if !colorspace.eq_ignore_ascii_case("rgb") {
            continue;
        }

        let Some(profile_path) = device
            .get_property::<Vec<OwnedObjectPath>>("Profiles")
            .await
            .unwrap_or_default()
            .into_iter()
            .next()
        else {
            continue;
        };

        let Ok(profile) = Proxy::new(
            conn,
            COLORD_SERVICE,
            profile_path.as_str(),
            COLORD_PROFILE_INTERFACE,
        )
        .await
        else {
            continue;
        };
        let profile_cs = profile
            .get_property::<String>("Colorspace")
            .await
            .unwrap_or_else(|_| "rgb".to_string());
        if !profile_cs.eq_ignore_ascii_case("rgb") {
            continue;
        }
        let Ok(filename) = profile.get_property::<String>("Filename").await else {
            continue;
        };
        if filename.is_empty() {
            continue;
        }

        let metadata = device
            .get_property::<HashMap<String, String>>("Metadata")
            .await
            .unwrap_or_default();
        let vendor = device
            .get_property::<String>("Vendor")
            .await
            .ok()
            .and_then(|v| trimmed_non_empty(Some(&v)).map(str::to_string));
        let model = device
            .get_property::<String>("Model")
            .await
            .ok()
            .and_then(|m| trimmed_non_empty(Some(&m)).map(str::to_string));
        let connector = metadata
            .get("XRANDR_name")
            .and_then(|c| trimmed_non_empty(Some(c)).map(str::to_string));
        let is_primary = metadata
            .get("OutputPriority")
            .is_some_and(|p| p.eq_ignore_ascii_case("primary"));

        let path = PathBuf::from(filename);
        let lut = load_cached_icc(&path, lut_cache);
        entries.push(DisplayIccEntry {
            connector,
            vendor,
            model,
            is_primary,
            profile_path: path,
            lut,
        });
    }

    Ok(DisplayIccProfiles { entries })
}

fn load_cached_icc(path: &PathBuf, cache: &mut LutCache) -> Option<Arc<DisplayColorLut>> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let key = (path.clone(), modified);
    if let Some(cached) = cache.get(&key) {
        return cached.clone();
    }
    let lut = std::fs::read(path)
        .ok()
        .and_then(|bytes| DisplayColorLut::from_icc_profile(&bytes))
        .map(Arc::new);
    cache.insert(key, lut.clone());
    lut
}

fn trimmed_non_empty(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

fn models_match(entry_model: Option<&str>, target_model: &str) -> bool {
    entry_model
        .and_then(|m| trimmed_non_empty(Some(m)))
        .is_some_and(|m| m.eq_ignore_ascii_case(target_model))
}

fn vendors_match(entry_vendor: Option<&str>, target_make: &str) -> bool {
    let Some(ev) = entry_vendor.and_then(|v| trimmed_non_empty(Some(v))) else {
        return false;
    };
    let ev_lower = ev.to_ascii_lowercase();
    let mk_lower = target_make.to_ascii_lowercase();
    ev_lower.contains(&mk_lower) || mk_lower.contains(&ev_lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(
        connector: Option<&str>,
        vendor: Option<&str>,
        model: Option<&str>,
        is_primary: bool,
        gamma: Option<f64>,
    ) -> DisplayIccEntry {
        DisplayIccEntry {
            connector: connector.map(str::to_string),
            vendor: vendor.map(str::to_string),
            model: model.map(str::to_string),
            is_primary,
            profile_path: PathBuf::from("/tmp/test.icc"),
            lut: gamma.and_then(DisplayColorLut::from_gamma).map(Arc::new),
        }
    }

    #[test]
    fn matches_connector_then_vendor_model_without_leaking_to_unrelated_displays() {
        let lut_primary = DisplayColorLut::from_gamma(2.2).unwrap();
        let profiles = DisplayIccProfiles::from_entries(vec![
            entry(
                Some("HDMI-1"),
                Some("Hanchang System"),
                Some("HD240QW"),
                true,
                Some(2.2),
            ),
            entry(Some("DP-1"), Some("Acme"), Some("SRGB-27"), false, None),
        ]);

        // Exact connector match
        assert_eq!(
            profiles.match_output(Some("hdmi-1"), None, None).as_deref(),
            Some(&lut_primary)
        );
        // Connector matches an explicit sRGB display -> None (must not fall back to primary)
        assert_eq!(profiles.match_output(Some("DP-1"), None, None), None);
        // Make/model match when connector differs or is absent
        assert_eq!(
            profiles
                .match_output(None, Some("Hanchang System Corporation"), Some("HD240QW"))
                .as_deref(),
            Some(&lut_primary)
        );
        // Uncalibrated unknown second display stays sRGB (None)
        assert_eq!(
            profiles.match_output(Some("DP-2"), Some("Other"), Some("OtherModel")),
            None
        );
        // Unidentified initial window falls back to primary
        assert_eq!(
            profiles.match_output(None, None, None).as_deref(),
            Some(&lut_primary)
        );
    }
}
