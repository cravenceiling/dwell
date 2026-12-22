//! Whether the user is in a call or sharing the screen, which holds look-away breaks.

use crate::platform::{MicUser, Signals};
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Busy {
    #[default]
    Free,
    /// The app on the microphone.
    Call(String),
    /// A camera is on.
    Camera,
    /// The screen is captured.
    Sharing,
    /// Detection failed. Breaks hold rather than risk covering a shared screen.
    Unknown,
}

/// Hex's meeting thresholds: a known call app counts after 2 s on the microphone, any other app
/// after 20 s, since voice notes and dictation open it for seconds while calls hold it for minutes.
const CALL_APP_MS: i64 = 2_000;
pub const OTHER_APP_MS: i64 = 20_000;

/// Start a fresh `Detector` whenever readings stop, so a gap never looks like a free microphone.
#[derive(Default)]
pub struct Detector {
    /// When each app's current run on the microphone began.
    since: HashMap<String, i64>,
    /// The previous reading succeeded, so `since` holds every app on the microphone.
    following: bool,
}

impl Detector {
    pub fn busy(&mut self, now: i64, signals: &Result<Signals, String>) -> Busy {
        let Ok(signals) = signals else {
            *self = Self::default();
            return Busy::Unknown;
        };
        // An app already on the microphone at the first reading may have been there for an hour.
        let began = if std::mem::replace(&mut self.following, true) {
            now
        } else {
            now - OTHER_APP_MS
        };
        let users: Vec<&MicUser> = signals.mic.iter().filter(|u| !ignored(u)).collect();
        self.since.retain(|id, _| users.iter().any(|u| u.id == *id));
        let mut call = None;
        for user in users {
            let since = self.since.entry(user.id.clone()).or_insert(began);
            *since = (*since).min(now);
            let app = call_app(&user.id, &user.name);
            let after = if app.is_some() {
                CALL_APP_MS
            } else {
                OTHER_APP_MS
            };
            if call.is_none() && now - *since >= after {
                call = Some(app.map_or_else(|| user.name.clone(), str::to_owned));
            }
        }
        match call {
            Some(name) => Busy::Call(name),
            None if signals.camera => Busy::Camera,
            None if signals.sharing => Busy::Sharing,
            None => Busy::Free,
        }
    }
}

/// Dwell itself and dictation apps never make a call.
fn ignored(user: &MicUser) -> bool {
    let id = user.id.to_ascii_lowercase();
    user.pid == std::process::id() as i32
        || [
            "anomaly.hex",
            "com.kitlangton.hex",
            "com.kitlangton.hex2",
            "hex",
        ]
        .iter()
        .any(|hex| {
            id.strip_prefix(hex)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        })
}

/// The display name of a known call app or browser, by macOS bundle ID (helpers included) or
/// Linux executable. From Hex's catalog.
fn call_app(id: &str, name: &str) -> Option<&'static str> {
    let id = id.to_ascii_lowercase();
    // Safari's microphone is its WebKit GPU process, which every WebKit app shares.
    if id == "com.apple.webkit.gpu" {
        return name.starts_with("Safari").then_some("Safari");
    }
    if let Some((_, app)) = EXECUTABLES.iter().find(|(exe, _)| *exe == id) {
        return Some(app);
    }
    BUNDLES.iter().find_map(|(prefix, app)| {
        id.strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            .then_some(*app)
    })
}

/// Lowercase bundle ID prefixes, matched whole or before a dot.
const BUNDLES: &[(&str, &str)] = &[
    ("us.zoom.xos", "Zoom"),
    ("us.zoom.cpthost", "Zoom"),
    ("us.zoom.caphost", "Zoom"),
    ("us.zoom.aomhost", "Zoom"),
    ("us.zoom.zoomcefhelper", "Zoom"),
    ("us.zoom.zccimeetinghost", "Zoom"),
    ("us.zoom.zoomphone", "Zoom"),
    ("us.zoom.zoomhybridconf", "Zoom"),
    ("com.microsoft.teams", "Microsoft Teams"),
    ("com.microsoft.teams2", "Microsoft Teams"),
    ("com.tinyspeck.slackmacgap", "Slack"),
    ("anomaly.blood-slack", "Slack"),
    ("com.apple.facetime", "FaceTime"),
    ("com.apple.mobilephone", "Phone"),
    ("net.whatsapp.whatsapp", "WhatsApp"),
    ("desktop.whatsapp", "WhatsApp"),
    ("com.gather.gatherv2", "Gather"),
    ("com.gather.gather", "Gather"),
    ("com.hnc.discord", "Discord"),
    ("com.hnc.discordcanary", "Discord"),
    ("com.hnc.discordptb", "Discord"),
    ("dev.vencord.vesktop", "Discord"),
    ("org.whispersystems.signal-desktop", "Signal"),
    ("ru.keepcoder.telegram", "Telegram"),
    ("com.tdesktop.telegram", "Telegram"),
    ("org.telegram.desktop", "Telegram"),
    ("com.tencent.xinwechat", "WeChat"),
    ("jp.naver.line.mac", "LINE"),
    ("com.webex.meetingmanager", "Webex"),
    ("com.cisco.webexmeetingsapp", "Webex"),
    ("cisco-systems.spark", "Webex"),
    ("im.riot.app", "Element"),
    ("app.tuple", "Tuple"),
    ("com.ringcentral.glip", "RingCentral"),
    ("com.electron.dialpad", "Dialpad"),
    ("com.logmein.goto", "GoTo"),
    ("com.logmein.gotomeeting", "GoTo"),
    ("com.electron.8x8---virtual-office", "8x8 Work"),
    ("com.tencent.meeting", "Tencent Meeting"),
    ("com.tencent.tencentmeeting", "VooV Meeting"),
    ("com.electron.lark", "Feishu"),
    ("com.bytedance.lark", "Feishu"),
    ("com.larksuite.larkapp", "Lark"),
    ("com.larksuite.macos.lark", "Lark"),
    ("com.alibaba.dingtalkmac", "DingTalk"),
    ("com.alibaba.dingtalk-helper", "DingTalk"),
    ("com.dingtalk.mac", "DingTalk"),
    ("5zsl2cju2t.com.dingtalk.mac", "DingTalk"),
    ("com.tencent.weworkmac", "WeCom"),
    ("com.tencent.wework-helper", "WeCom"),
    ("io.aircall", "Aircall"),
    ("ca.illusive.openphone", "Quo"),
    ("mattermost.desktop", "Mattermost"),
    ("com.nextcloud.talk.mac", "Nextcloud Talk"),
    ("com.viber.osx", "Viber"),
    ("com.kakao.kakaotalkmac", "KakaoTalk"),
    ("com.vng.zalo", "Zalo"),
    ("inc.wonder.roam", "Roam"),
    ("com.google.chrome", "Google Chrome"),
    ("at.studio.asidebrowser", "Aside"),
    ("com.brave.browser", "Brave Browser"),
    ("com.apple.safari", "Safari"),
    ("org.mozilla.firefox", "Firefox"),
    ("org.mozilla.plugincontainer", "Firefox"),
    ("com.microsoft.edgemac", "Microsoft Edge"),
    ("company.thebrowser.browser", "Arc"),
    ("company.thebrowser.dia", "Dia"),
    ("com.vivaldi.vivaldi", "Vivaldi"),
    ("net.imput.helium", "Helium"),
    ("com.ardia.browser", "Ardia"),
    ("app.zen-browser", "Zen"),
];

/// Lowercase Linux executables, as PipeWire's `application.process.binary` names them.
const EXECUTABLES: &[(&str, &str)] = &[
    ("zoom", "Zoom"),
    ("teams", "Microsoft Teams"),
    ("ms-teams", "Microsoft Teams"),
    ("teams-for-linux", "Microsoft Teams"),
    ("slack", "Slack"),
    ("blood-slack", "Slack"),
    ("discord", "Discord"),
    ("discordcanary", "Discord"),
    ("discordptb", "Discord"),
    ("discord-canary", "Discord"),
    ("discord-ptb", "Discord"),
    ("com.discordapp.discord", "Discord"),
    ("vesktop", "Discord"),
    ("whatsapp", "WhatsApp"),
    ("signal", "Signal"),
    ("signal-desktop", "Signal"),
    ("telegram", "Telegram"),
    ("telegram-desktop", "Telegram"),
    ("element", "Element"),
    ("element-desktop", "Element"),
    ("webex", "Webex"),
    ("tuple", "Tuple"),
    ("wechat", "WeChat"),
    ("weixin", "WeChat"),
    ("ringcentral", "RingCentral"),
    ("dialpad", "Dialpad"),
    ("goto", "GoTo"),
    ("wemeet", "Tencent Meeting"),
    ("wemeetapp", "Tencent Meeting"),
    ("feishu", "Feishu"),
    ("bytedance-feishu", "Feishu"),
    ("lark", "Lark"),
    ("bytedance-lark", "Lark"),
    ("dingtalk", "DingTalk"),
    ("mattermost", "Mattermost"),
    ("mattermost-desktop", "Mattermost"),
    ("viber", "Viber"),
    ("zalo", "Zalo"),
    ("chrome", "Google Chrome"),
    ("google-chrome", "Google Chrome"),
    ("google-chrome-stable", "Google Chrome"),
    ("chromium", "Chromium"),
    ("chromium-browser", "Chromium"),
    ("brave", "Brave Browser"),
    ("brave-browser", "Brave Browser"),
    ("helium", "Helium"),
    ("helium-browser", "Helium"),
    ("firefox", "Firefox"),
    ("firefox-bin", "Firefox"),
    ("firefox-esr", "Firefox"),
    ("zen", "Zen"),
    ("zen-bin", "Zen"),
    ("msedge", "Microsoft Edge"),
    ("microsoft-edge", "Microsoft Edge"),
    ("microsoft-edge-stable", "Microsoft Edge"),
    ("vivaldi", "Vivaldi"),
    ("vivaldi-bin", "Vivaldi"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn user(id: &str, name: &str, pid: i32) -> MicUser {
        MicUser {
            id: id.into(),
            name: name.into(),
            pid,
        }
    }

    fn mic(users: &[&MicUser]) -> Result<Signals, String> {
        Ok(Signals {
            mic: users.iter().map(|&u| u.clone()).collect(),
            camera: false,
            sharing: false,
        })
    }

    #[test]
    fn a_known_call_app_counts_after_2s_any_other_after_20s() {
        let zoom = user("us.zoom.xos", "zoom.us", 10);
        let chrome = user("com.google.Chrome.helper", "Google Chrome Helper", 11);
        let memo = user("com.apple.VoiceMemos", "Voice Memos", 12);
        let mut d = Detector::default();
        assert_eq!(d.busy(-1_000, &mic(&[])), Busy::Free);
        assert_eq!(d.busy(0, &mic(&[&zoom])), Busy::Free);
        assert_eq!(d.busy(1_999, &mic(&[&zoom])), Busy::Free);
        assert_eq!(d.busy(2_000, &mic(&[&zoom])), Busy::Call("Zoom".into()));
        assert_eq!(d.busy(3_000, &mic(&[])), Busy::Free);
        assert_eq!(d.busy(4_000, &mic(&[&zoom])), Busy::Free);

        let mut d = Detector::default();
        assert_eq!(d.busy(-1_000, &mic(&[])), Busy::Free);
        assert_eq!(d.busy(0, &mic(&[&chrome])), Busy::Free);
        assert_eq!(
            d.busy(2_000, &mic(&[&chrome])),
            Busy::Call("Google Chrome".into())
        );

        let mut d = Detector::default();
        assert_eq!(d.busy(-1_000, &mic(&[])), Busy::Free);
        assert_eq!(d.busy(0, &mic(&[&memo])), Busy::Free);
        assert_eq!(d.busy(19_999, &mic(&[&memo])), Busy::Free);
        assert_eq!(
            d.busy(20_000, &mic(&[&memo])),
            Busy::Call("Voice Memos".into())
        );
    }

    #[test]
    fn an_app_already_on_the_microphone_counts_at_the_first_reading() {
        let memo = user("com.apple.VoiceMemos", "Voice Memos", 12);
        let mut d = Detector::default();
        assert_eq!(d.busy(0, &mic(&[&memo])), Busy::Call("Voice Memos".into()));
        // A failed reading loses track, so the next one starts over.
        assert_eq!(
            d.busy(1_000, &Err("pw-dump: timed out".into())),
            Busy::Unknown
        );
        assert_eq!(
            d.busy(2_000, &mic(&[&memo])),
            Busy::Call("Voice Memos".into())
        );
    }

    #[test]
    fn hex_and_dwell_never_make_a_call() {
        let mut d = Detector::default();
        let users = [
            &user("anomaly.hex", "Hex", 20),
            &user("com.kitlangton.Hex", "Hex", 21),
            &user("com.kitlangton.hex2", "Hex", 22),
            &user("hex", "Hex", 23),
            &user("dwell", "Dwell", std::process::id() as i32),
        ];
        assert_eq!(d.busy(0, &mic(&users)), Busy::Free);
        assert_eq!(d.busy(60_000, &mic(&users)), Busy::Free);
        assert!(!ignored(&user("hexfiend", "Hex Fiend", 24)));
    }

    #[test]
    fn camera_and_sharing_hold_at_once_and_failure_is_unknown() {
        let mut d = Detector::default();
        let signals = |camera, sharing| {
            Ok(Signals {
                mic: Vec::new(),
                camera,
                sharing,
            })
        };
        assert_eq!(d.busy(0, &signals(true, true)), Busy::Camera);
        assert_eq!(d.busy(0, &signals(false, true)), Busy::Sharing);
        assert_eq!(d.busy(0, &signals(false, false)), Busy::Free);
        assert_eq!(d.busy(0, &Err("pw-dump: not found".into())), Busy::Unknown);
    }

    #[test]
    fn safari_counts_only_through_its_own_gpu_process() {
        assert_eq!(
            call_app("com.apple.WebKit.GPU", "Safari Graphics and Media"),
            Some("Safari")
        );
        assert_eq!(
            call_app("com.apple.WebKit.GPU", "Mail Graphics and Media"),
            None
        );
        assert_eq!(
            call_app("google-chrome", "Google Chrome"),
            Some("Google Chrome")
        );
        assert_eq!(call_app("com.electron.other", "Other"), None);
    }
}
