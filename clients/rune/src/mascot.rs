//! Centralized Captain A2 (Bridge Coat + Turtleneck) mascot pack for AnchorGenius Crawl.
//!
//! All 12 concrete-hex SVGs live in `clients/rune/assets/captain-a2/` and are loaded only here so
//! future wardrobe re-exports drop right into that directory with zero changes elsewhere.
//!
//! Rendering rules:
//! - Light surfaces (`!dark`) always use `*-light.svg`.
//! - Dark surfaces (`dark`) always use `*-dark.svg` (die-cut `#F7F4EC` fill + halo, never inverted).
//! - Calm stillness only: zero cursor tracking, zero decorative bounce or animation loops.
//! - Decorative accessibility: never focusable, never `role("button")`; adjacent text carries meaning.

use crawl_app_api::{InkwakePalette, VerdictTone};
use rune::{El, Icon, col, el, icon, row, text};

use crate::theme::{TY_CARD_TITLE, TY_EYEBROW, TY_LABEL, TY_MONO_SM, rgba, with_alpha};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptainPose {
    Calm,
    Happy,
    Alert,
    Sleep,
    Peek,
    Waist,
}

impl CaptainPose {
    pub const ALL: [Self; 6] = [
        Self::Calm,
        Self::Happy,
        Self::Alert,
        Self::Sleep,
        Self::Peek,
        Self::Waist,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Calm => "calm",
            Self::Happy => "happy",
            Self::Alert => "alert",
            Self::Sleep => "sleep",
            Self::Peek => "peek",
            Self::Waist => "waist",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Calm => "Calm",
            Self::Happy => "Happy",
            Self::Alert => "Alert",
            Self::Sleep => "Sleep",
            Self::Peek => "Peek",
            Self::Waist => "Waist",
        }
    }
}

static CAPTAIN_CALM_LIGHT: Icon = Icon::svg(
    "captain-a2-calm-light",
    include_str!("../assets/captain-a2/captain-a2-calm-light.svg"),
);
static CAPTAIN_CALM_DARK: Icon = Icon::svg(
    "captain-a2-calm-dark",
    include_str!("../assets/captain-a2/captain-a2-calm-dark.svg"),
);

static CAPTAIN_HAPPY_LIGHT: Icon = Icon::svg(
    "captain-a2-happy-light",
    include_str!("../assets/captain-a2/captain-a2-happy-light.svg"),
);
static CAPTAIN_HAPPY_DARK: Icon = Icon::svg(
    "captain-a2-happy-dark",
    include_str!("../assets/captain-a2/captain-a2-happy-dark.svg"),
);

static CAPTAIN_ALERT_LIGHT: Icon = Icon::svg(
    "captain-a2-alert-light",
    include_str!("../assets/captain-a2/captain-a2-alert-light.svg"),
);
static CAPTAIN_ALERT_DARK: Icon = Icon::svg(
    "captain-a2-alert-dark",
    include_str!("../assets/captain-a2/captain-a2-alert-dark.svg"),
);

static CAPTAIN_SLEEP_LIGHT: Icon = Icon::svg(
    "captain-a2-sleep-light",
    include_str!("../assets/captain-a2/captain-a2-sleep-light.svg"),
);
static CAPTAIN_SLEEP_DARK: Icon = Icon::svg(
    "captain-a2-sleep-dark",
    include_str!("../assets/captain-a2/captain-a2-sleep-dark.svg"),
);

static CAPTAIN_PEEK_LIGHT: Icon = Icon::svg(
    "captain-a2-peek-light",
    include_str!("../assets/captain-a2/captain-a2-peek-light.svg"),
);
static CAPTAIN_PEEK_DARK: Icon = Icon::svg(
    "captain-a2-peek-dark",
    include_str!("../assets/captain-a2/captain-a2-peek-dark.svg"),
);

static CAPTAIN_WAIST_LIGHT: Icon = Icon::svg(
    "captain-a2-waist-light",
    include_str!("../assets/captain-a2/captain-a2-waist-light.svg"),
);
static CAPTAIN_WAIST_DARK: Icon = Icon::svg(
    "captain-a2-waist-dark",
    include_str!("../assets/captain-a2/captain-a2-waist-dark.svg"),
);

/// Returns the static light or dark SVG icon for a Captain A2 pose.
pub const fn pose_icon(pose: CaptainPose, dark: bool) -> &'static Icon {
    match (pose, dark) {
        (CaptainPose::Calm, false) => &CAPTAIN_CALM_LIGHT,
        (CaptainPose::Calm, true) => &CAPTAIN_CALM_DARK,
        (CaptainPose::Happy, false) => &CAPTAIN_HAPPY_LIGHT,
        (CaptainPose::Happy, true) => &CAPTAIN_HAPPY_DARK,
        (CaptainPose::Alert, false) => &CAPTAIN_ALERT_LIGHT,
        (CaptainPose::Alert, true) => &CAPTAIN_ALERT_DARK,
        (CaptainPose::Sleep, false) => &CAPTAIN_SLEEP_LIGHT,
        (CaptainPose::Sleep, true) => &CAPTAIN_SLEEP_DARK,
        (CaptainPose::Peek, false) => &CAPTAIN_PEEK_LIGHT,
        (CaptainPose::Peek, true) => &CAPTAIN_PEEK_DARK,
        (CaptainPose::Waist, false) => &CAPTAIN_WAIST_LIGHT,
        (CaptainPose::Waist, true) => &CAPTAIN_WAIST_DARK,
    }
}

/// Maps crawl verdict tone + active crawl status to the matching calm Captain A2 pose.
pub const fn verdict_pose(tone: VerdictTone, running: bool) -> CaptainPose {
    if running {
        return CaptainPose::Calm;
    }
    match tone {
        VerdictTone::Healthy => CaptainPose::Happy,
        VerdictTone::Caution | VerdictTone::AtRisk => CaptainPose::Alert,
    }
}

/// Renders a decorative, non-focusable Captain A2 illustration fitted crisply to its natural
/// SVG viewBox aspect ratio with zero color tint override.
pub fn captain(pose: CaptainPose, dark: bool, size: f32) -> El {
    let ic = pose_icon(pose, dark);
    let (box_w, box_h) = match ic.view_box() {
        Some([_, _, vw, vh]) if vw > 0.0 && vh > 0.0 => {
            let scale = size / vw.max(vh);
            ((vw * scale).ceil(), (vh * scale).ceil())
        }
        _ => (size, size),
    };
    el().key(format!("mascot-{}", pose.slug()))
        .focusable(false)
        .size(box_w, box_h)
        .center()
        .child(icon(ic, size).focusable(false))
}

/// Renders Captain A2 when `enabled` is true (`State::show_mascot`).
pub fn captain_if_enabled(enabled: bool, pose: CaptainPose, dark: bool, size: f32) -> Option<El> {
    enabled.then(|| captain(pose, dark, size))
}

/// Debug and verification gallery rendering all 6 Captain A2 poses side-by-side on `p.panel`.
pub fn mascot_gallery_view(dark: bool, p: InkwakePalette) -> El {
    let mode_label = if dark {
        "Dark Surface (Die-Cut #F7F4EC Halo · *-dark.svg)"
    } else {
        "Light Surface (Warm Paper Fill · *-light.svg)"
    };
    let card_border = with_alpha(p.line, if dark { 0.34 } else { 0.22 });

    let mut strip = row()
        .key("mascot-gallery-strip")
        .w_full()
        .gap(14.0)
        .center_y();

    for pose in CaptainPose::ALL {
        let ic = pose_icon(pose, dark);
        let vb_label = match ic.view_box() {
            Some([vx, vy, vw, vh]) => format!("{vx:.0} {vy:.0} {vw:.0}x{vh:.0}"),
            None => "invalid viewBox".to_owned(),
        };
        let suffix = if dark { "dark" } else { "light" };
        let card = col()
            .key(format!("mascot-gallery-card-{}", pose.slug()))
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .padding(14.0)
            .gap(10.0)
            .center()
            .radius(12.0)
            .fill(rgba(p.panel))
            .border(1.5, card_border)
            .child(
                el().w_full()
                    .h(176.0)
                    .center()
                    .radius(8.0)
                    .fill(rgba(p.paper))
                    .border(1.0, with_alpha(p.line_soft, if dark { 0.30 } else { 0.38 }))
                    .child(captain(pose, dark, 152.0)),
            )
            .child(
                col()
                    .w_full()
                    .center()
                    .gap(2.0)
                    .child(text(pose.label()).font(TY_LABEL).color(rgba(p.ink)))
                    .child(
                        text(format!("captain-a2-{}-{suffix}.svg", pose.slug()))
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted))
                            .truncate(),
                    )
                    .child(text(vb_label).font(TY_MONO_SM).color(rgba(p.sea))),
            );
        strip = strip.child(card);
    }

    col()
        .key("mascot-gallery-view")
        .w_full()
        .h_full()
        .padding(24.0)
        .gap(16.0)
        .fill(rgba(p.paper))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    col()
                        .gap(2.0)
                        .child(
                            text("CAPTAIN A2 MASCOT VERIFICATION GALLERY")
                                .font(TY_EYEBROW)
                                .color(rgba(p.sea)),
                        )
                        .child(
                            text(format!("Bridge Coat + Turtleneck : {mode_label}"))
                                .font(TY_CARD_TITLE)
                                .color(rgba(p.ink)),
                        ),
                )
                .child(
                    el().px(10.0)
                        .py(4.0)
                        .radius(999.0)
                        .fill(rgba(p.panel))
                        .border(1.0, card_border)
                        .child(
                            text("6 Poses · Calm Stillness")
                                .font(TY_MONO_SM)
                                .color(rgba(p.ink2)),
                        ),
                ),
        )
        .child(strip)
}
