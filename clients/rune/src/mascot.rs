//! Centralized AnchorGenius W1 (Bridge Peacoat & Submariner Knit) Genius display system.
//!
//! Mirrors `brand/deadpan-genius/exports/genius-w1/manifest.json` so wardrobe re-exports or new
//! desktop placements are a single-file config change with zero page-level SVG wiring.
//!
//! Wardrobe & Material Rules:
//! - On watch (hat ON): peaked anchor cap + solid navy double-breasted bridge peacoat + cream
//!   fisherman turtleneck (`desk`, `calm`, `waist`, `alert`).
//! - Off watch (hat OFF): bare hair, cream Guernsey knit sweater + 3 anchor buttons + knotted
//!   navy neckerchief (`happy`, `sleep`).
//! - Four-ink print plate material: always frame Genius on the dedicated sea-glass ground
//!   (`#DDE9F2` light / `#316284` moonlit dark, ~3:1 contrast behind the navy coat, zero white
//!   die-cut sticker halo in dark mode).
//! - Calm stillness only: zero cursor tracking, zero bounce loops, non-focusable decorative art.

use crawl_app_api::{InkwakePalette, Rgba8, VerdictTone};
use rune::shape::{LineCap, Shape};
use rune::{El, Icon, col, el, icon, row, text};

use crate::theme::{TY_CARD_TITLE, TY_EYEBROW, TY_LABEL, TY_MONO_SM, hard_shadow, rgba, with_alpha};

pub const WARDROBE_ID: &str = "w1";
pub const WARDROBE_NAME: &str = "Bridge Peacoat & Submariner Knit";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeniusPose {
    Desk,
    Calm,
    Waist,
    Alert,
    Happy,
    Sleep,
}

impl GeniusPose {
    pub const ALL: [Self; 6] = [
        Self::Desk,
        Self::Calm,
        Self::Waist,
        Self::Alert,
        Self::Happy,
        Self::Sleep,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Desk => "desk",
            Self::Calm => "calm",
            Self::Waist => "waist",
            Self::Alert => "alert",
            Self::Happy => "happy",
            Self::Sleep => "sleep",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Desk => "Anchor Desk",
            Self::Calm => "Steady Watch",
            Self::Waist => "Bridge Officer",
            Self::Alert => "Signal Alert",
            Self::Happy => "All Clear",
            Self::Sleep => "Standby",
        }
    }

    /// Hat ON means actively on watch; hat OFF means off watch (clear or quiet standby).
    pub const fn is_on_watch(self) -> bool {
        matches!(self, Self::Desk | Self::Calm | Self::Waist | Self::Alert)
    }

    pub const fn has_hat(self) -> bool {
        self.is_on_watch()
    }

    pub const fn has_accent(self) -> bool {
        matches!(self, Self::Alert | Self::Happy)
    }

    pub const fn watch_badge(self) -> &'static str {
        if self.has_hat() {
            if self.has_accent() {
                "On Watch · Cap On · Accent"
            } else {
                "On Watch · Cap On"
            }
        } else if self.has_accent() {
            "Off Watch · Hat Off · Accent"
        } else {
            "Off Watch · Hat Off"
        }
    }
}

/// Exact four-ink print plate tokens from `manifest.json` (`plateTokens.light` / `plateTokens.dark`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeniusPlateTokens {
    pub ground: Rgba8,
    pub ray: Rgba8,
    pub swell1: Rgba8,
    pub swell2: Rgba8,
    pub shade: Rgba8,
    pub cast: Rgba8,
    pub border: Rgba8,
    pub tick: Rgba8,
    pub ink: Rgba8,
    pub fill: Rgba8,
    pub accent: Rgba8,
}

pub const PLATE_TOKENS_LIGHT: GeniusPlateTokens = GeniusPlateTokens {
    ground: Rgba8::rgb(0xDD, 0xE9, 0xF2),
    ray: Rgba8::rgb(0xCF, 0xE0, 0xEC),
    swell1: Rgba8::rgb(0xC6, 0xDA, 0xE8),
    swell2: Rgba8::rgb(0xB2, 0xCD, 0xE0),
    shade: Rgba8::rgb(0xC5, 0xD8, 0xE7),
    cast: Rgba8::rgb(0x98, 0xBA, 0xD4),
    border: Rgba8::rgba(0x0B, 0x1F, 0x3A, 0x42),
    tick: Rgba8::rgba(0x0B, 0x1F, 0x3A, 0x38),
    ink: Rgba8::rgb(0x0B, 0x1F, 0x3A),
    fill: Rgba8::rgb(0xFF, 0xFD, 0xF7),
    accent: Rgba8::rgb(0xE8, 0xB0, 0x4B),
};

pub const PLATE_TOKENS_DARK: GeniusPlateTokens = GeniusPlateTokens {
    ground: Rgba8::rgb(0x31, 0x62, 0x84),
    ray: Rgba8::rgb(0x38, 0x6B, 0x8D),
    swell1: Rgba8::rgb(0x29, 0x55, 0x75),
    swell2: Rgba8::rgb(0x21, 0x48, 0x66),
    shade: Rgba8::rgb(0x8E, 0xAE, 0xC4),
    cast: Rgba8::rgb(0x16, 0x36, 0x51),
    border: Rgba8::rgba(0xDA, 0xEC, 0xF8, 0x48),
    tick: Rgba8::rgba(0xDA, 0xEC, 0xF8, 0x42),
    ink: Rgba8::rgb(0x04, 0x0D, 0x17),
    fill: Rgba8::rgb(0xD6, 0xE0, 0xE4),
    accent: Rgba8::rgb(0xF4, 0xB9, 0x42),
};

pub const fn plate_tokens(dark: bool) -> GeniusPlateTokens {
    if dark {
        PLATE_TOKENS_DARK
    } else {
        PLATE_TOKENS_LIGHT
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeniusPlateKind {
    /// Tall book-cover frame with rising sea-glass sun disc (`desktop.welcome`).
    BookCover,
    /// Framed square portrait plate with subtle ray + swell ground (`desktop.watch.status`, empty states).
    PortraitPlate,
    /// Landscape desk plate framed for the `desk` pose (`desktop.export.desk`).
    DeskPlate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeniusState {
    Watching,
    Crawling,
    Open,
    Clear,
    Idle,
    Waiting,
}

impl GeniusState {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Watching => "watching",
            Self::Crawling => "crawling",
            Self::Open => "open",
            Self::Clear => "clear",
            Self::Idle => "idle",
            Self::Waiting => "waiting",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeniusSlotId {
    /// `desktop.welcome`: welcome / cold-start / cloud sign-in bridge cover.
    Welcome,
    /// `desktop.watch.status`: subtle header watch status plate reacting to crawl/sync/verdict.
    WatchStatus,
    /// `app.empty.state`: block empty and all-clear cards (never compact table rows).
    EmptyState,
    /// `desktop.export.desk`: export report modal desk plate.
    ExportDesk,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeniusSlotBinding {
    pub state: GeniusState,
    pub pose: GeniusPose,
    pub hint: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeniusSlotSpec {
    pub id: GeniusSlotId,
    pub manifest_id: &'static str,
    pub plate: GeniusPlateKind,
    pub default_state: GeniusState,
    pub bindings: &'static [GeniusSlotBinding],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedGeniusSlot {
    pub slot: GeniusSlotId,
    pub manifest_id: &'static str,
    pub state: GeniusState,
    pub pose: GeniusPose,
    pub plate: GeniusPlateKind,
    pub hint: &'static str,
}

/// Declarative desktop slot registry mirroring `exports/genius-w1/manifest.json`.
/// Edit only this table (and swap `clients/rune/assets/genius-w1/*.svg`) to change wardrobes,
/// poses, or watch copy across the entire desktop app.
pub const GENIUS_SLOTS: &[GeniusSlotSpec] = &[
    GeniusSlotSpec {
        id: GeniusSlotId::Welcome,
        manifest_id: "desktop.welcome",
        plate: GeniusPlateKind::BookCover,
        default_state: GeniusState::Watching,
        bindings: &[
            GeniusSlotBinding {
                state: GeniusState::Watching,
                pose: GeniusPose::Waist,
                hint: "Sign in or connect a Search Console site to start the watch.",
            },
            GeniusSlotBinding {
                state: GeniusState::Clear,
                pose: GeniusPose::Happy,
                hint: "Bridge ready.",
            },
        ],
    },
    GeniusSlotSpec {
        id: GeniusSlotId::WatchStatus,
        manifest_id: "desktop.watch.status",
        plate: GeniusPlateKind::PortraitPlate,
        default_state: GeniusState::Watching,
        bindings: &[
            GeniusSlotBinding {
                state: GeniusState::Watching,
                pose: GeniusPose::Calm,
                hint: "Syncing Search Console record.",
            },
            GeniusSlotBinding {
                state: GeniusState::Crawling,
                pose: GeniusPose::Calm,
                hint: "Crawling pages on watch.",
            },
            GeniusSlotBinding {
                state: GeniusState::Open,
                pose: GeniusPose::Alert,
                hint: "New findings on watch.",
            },
            GeniusSlotBinding {
                state: GeniusState::Clear,
                pose: GeniusPose::Happy,
                hint: "All clear on the current watch.",
            },
            GeniusSlotBinding {
                state: GeniusState::Idle,
                pose: GeniusPose::Sleep,
                hint: "Standing by.",
            },
        ],
    },
    GeniusSlotSpec {
        id: GeniusSlotId::EmptyState,
        manifest_id: "app.empty.state",
        plate: GeniusPlateKind::PortraitPlate,
        default_state: GeniusState::Waiting,
        bindings: &[
            GeniusSlotBinding {
                state: GeniusState::Clear,
                pose: GeniusPose::Happy,
                hint: "Checked and clear.",
            },
            GeniusSlotBinding {
                state: GeniusState::Waiting,
                pose: GeniusPose::Sleep,
                hint: "Quiet deck until data arrives.",
            },
            GeniusSlotBinding {
                state: GeniusState::Open,
                pose: GeniusPose::Alert,
                hint: "One item needs a look.",
            },
            GeniusSlotBinding {
                state: GeniusState::Watching,
                pose: GeniusPose::Calm,
                hint: "Standing watch.",
            },
        ],
    },
    GeniusSlotSpec {
        id: GeniusSlotId::ExportDesk,
        manifest_id: "desktop.export.desk",
        plate: GeniusPlateKind::DeskPlate,
        default_state: GeniusState::Watching,
        bindings: &[
            GeniusSlotBinding {
                state: GeniusState::Watching,
                pose: GeniusPose::Desk,
                hint: "Packaging the report sheet.",
            },
            GeniusSlotBinding {
                state: GeniusState::Clear,
                pose: GeniusPose::Happy,
                hint: "Report sheet ready.",
            },
        ],
    },
];

pub fn slot_spec(slot: GeniusSlotId) -> &'static GeniusSlotSpec {
    GENIUS_SLOTS
        .iter()
        .find(|spec| spec.id == slot)
        .expect("every GeniusSlotId must be registered in GENIUS_SLOTS")
}

/// Resolves a `(slot, state)` pair against `GENIUS_SLOTS`, falling back cleanly to the slot's
/// `default_state` if a state is not explicitly bound.
pub fn resolve_slot(slot: GeniusSlotId, state: GeniusState) -> ResolvedGeniusSlot {
    let spec = slot_spec(slot);
    let binding = spec
        .bindings
        .iter()
        .find(|b| b.state == state)
        .or_else(|| spec.bindings.iter().find(|b| b.state == spec.default_state))
        .unwrap_or(&spec.bindings[0]);
    ResolvedGeniusSlot {
        slot,
        manifest_id: spec.manifest_id,
        state: binding.state,
        pose: binding.pose,
        plate: spec.plate,
        hint: binding.hint,
    }
}

/// Maps welcome/cloud connection status into `desktop.welcome` state (`waist` -> `happy`).
pub const fn welcome_state(connected: bool) -> GeniusState {
    if connected {
        GeniusState::Clear
    } else {
        GeniusState::Watching
    }
}

/// Maps active crawl, cloud sync, page count, and verdict tone into `desktop.watch.status` state.
pub const fn watch_status_state(
    tone: VerdictTone,
    running: bool,
    syncing: bool,
    total_pages: usize,
) -> GeniusState {
    if syncing {
        return GeniusState::Watching;
    }
    if running {
        return GeniusState::Crawling;
    }
    if total_pages == 0 {
        return GeniusState::Idle;
    }
    match tone {
        VerdictTone::Healthy => GeniusState::Clear,
        VerdictTone::Caution | VerdictTone::AtRisk => GeniusState::Open,
    }
}

static GENIUS_DESK_LIGHT: Icon = Icon::svg(
    "genius-w1-desk-light",
    include_str!("../assets/genius-w1/genius-w1-desk-light.svg"),
);
static GENIUS_DESK_DARK: Icon = Icon::svg(
    "genius-w1-desk-dark",
    include_str!("../assets/genius-w1/genius-w1-desk-dark.svg"),
);

static GENIUS_CALM_LIGHT: Icon = Icon::svg(
    "genius-w1-calm-light",
    include_str!("../assets/genius-w1/genius-w1-calm-light.svg"),
);
static GENIUS_CALM_DARK: Icon = Icon::svg(
    "genius-w1-calm-dark",
    include_str!("../assets/genius-w1/genius-w1-calm-dark.svg"),
);

static GENIUS_WAIST_LIGHT: Icon = Icon::svg(
    "genius-w1-waist-light",
    include_str!("../assets/genius-w1/genius-w1-waist-light.svg"),
);
static GENIUS_WAIST_DARK: Icon = Icon::svg(
    "genius-w1-waist-dark",
    include_str!("../assets/genius-w1/genius-w1-waist-dark.svg"),
);

static GENIUS_ALERT_LIGHT: Icon = Icon::svg(
    "genius-w1-alert-light",
    include_str!("../assets/genius-w1/genius-w1-alert-light.svg"),
);
static GENIUS_ALERT_DARK: Icon = Icon::svg(
    "genius-w1-alert-dark",
    include_str!("../assets/genius-w1/genius-w1-alert-dark.svg"),
);

static GENIUS_HAPPY_LIGHT: Icon = Icon::svg(
    "genius-w1-happy-light",
    include_str!("../assets/genius-w1/genius-w1-happy-light.svg"),
);
static GENIUS_HAPPY_DARK: Icon = Icon::svg(
    "genius-w1-happy-dark",
    include_str!("../assets/genius-w1/genius-w1-happy-dark.svg"),
);

static GENIUS_SLEEP_LIGHT: Icon = Icon::svg(
    "genius-w1-sleep-light",
    include_str!("../assets/genius-w1/genius-w1-sleep-light.svg"),
);
static GENIUS_SLEEP_DARK: Icon = Icon::svg(
    "genius-w1-sleep-dark",
    include_str!("../assets/genius-w1/genius-w1-sleep-dark.svg"),
);

/// Returns the static light or dark concrete-hex SVG icon for a W1 Genius pose.
pub const fn pose_icon(pose: GeniusPose, dark: bool) -> &'static Icon {
    match (pose, dark) {
        (GeniusPose::Desk, false) => &GENIUS_DESK_LIGHT,
        (GeniusPose::Desk, true) => &GENIUS_DESK_DARK,
        (GeniusPose::Calm, false) => &GENIUS_CALM_LIGHT,
        (GeniusPose::Calm, true) => &GENIUS_CALM_DARK,
        (GeniusPose::Waist, false) => &GENIUS_WAIST_LIGHT,
        (GeniusPose::Waist, true) => &GENIUS_WAIST_DARK,
        (GeniusPose::Alert, false) => &GENIUS_ALERT_LIGHT,
        (GeniusPose::Alert, true) => &GENIUS_ALERT_DARK,
        (GeniusPose::Happy, false) => &GENIUS_HAPPY_LIGHT,
        (GeniusPose::Happy, true) => &GENIUS_HAPPY_DARK,
        (GeniusPose::Sleep, false) => &GENIUS_SLEEP_LIGHT,
        (GeniusPose::Sleep, true) => &GENIUS_SLEEP_DARK,
    }
}

fn plate_backdrop_shape(size: [f32; 2], kind: GeniusPlateKind, tokens: GeniusPlateTokens) -> Shape {
    let w = size[0];
    let h = size[1];
    let mut shape = Shape::new();
    if w <= 8.0 || h <= 8.0 {
        return shape;
    }
    let ray_c = rgba(tokens.ray);
    let swell1_c = rgba(tokens.swell1);
    let swell2_c = rgba(tokens.swell2);
    let tick_c = rgba(tokens.tick);

    match kind {
        GeniusPlateKind::BookCover => {
            // Subtle rising disc behind shoulders + low calm horizon swell + corner meridian ticks.
            let sun_r = (w.min(h) * 0.42).max(12.0);
            let sun_cx = w * 0.5;
            let sun_cy = h * 0.44;
            shape = shape.rounded_rect(
                [sun_cx - sun_r, sun_cy - sun_r, sun_r * 2.0, sun_r * 2.0],
                sun_r,
                ray_c,
            );
            let swell_h = (h * 0.20).max(8.0);
            shape = shape.rounded_rect([0.0, h - swell_h, w, swell_h], 0.0, swell1_c);
            shape = shape.rounded_rect([0.0, h - swell_h, w, 1.5], 0.0, swell2_c);
            if w >= 56.0 {
                let m = 6.0;
                let t = 5.0;
                let tl = format!("M {m:.1} {:.1} L {m:.1} {m:.1} L {:.1} {m:.1}", m + t, m + t);
                let tr = format!(
                    "M {:.1} {m:.1} L {:.1} {m:.1} L {:.1} {:.1}",
                    w - m - t,
                    w - m,
                    w - m,
                    m + t
                );
                shape = shape
                    .stroke_svg(&tl, 1.1, LineCap::Round, tick_c)
                    .stroke_svg(&tr, 1.1, LineCap::Round, tick_c);
            }
        }
        GeniusPlateKind::PortraitPlate => {
            // Subtle sea-glass halo disc + low horizon grounding strip so torso sits flush.
            let disc_r = (w.min(h) * 0.40).max(10.0);
            let disc_cx = w * 0.5;
            let disc_cy = h * 0.46;
            shape = shape.rounded_rect(
                [disc_cx - disc_r, disc_cy - disc_r, disc_r * 2.0, disc_r * 2.0],
                disc_r,
                ray_c,
            );
            let swell_h = (h * 0.18).max(6.0);
            shape = shape.rounded_rect([0.0, h - swell_h, w, swell_h], 0.0, swell1_c);
            if w >= 54.0 {
                let m = 5.0;
                let t = 4.0;
                let tl = format!("M {m:.1} {:.1} L {m:.1} {m:.1} L {:.1} {m:.1}", m + t, m + t);
                let tr = format!(
                    "M {:.1} {m:.1} L {:.1} {m:.1} L {:.1} {:.1}",
                    w - m - t,
                    w - m,
                    w - m,
                    m + t
                );
                shape = shape
                    .stroke_svg(&tl, 1.0, LineCap::Round, tick_c)
                    .stroke_svg(&tr, 1.0, LineCap::Round, tick_c);
            }
        }
        GeniusPlateKind::DeskPlate => {
            // Subtle sea-glass backglow + clean horizontal desk edge along the bottom.
            let disc_r = (h * 0.44).max(10.0);
            let disc_cx = w * 0.5;
            let disc_cy = h * 0.48;
            shape = shape.rounded_rect(
                [disc_cx - disc_r, disc_cy - disc_r, disc_r * 2.0, disc_r * 2.0],
                disc_r,
                ray_c,
            );
            let ledge_h = (h * 0.14).max(5.0);
            shape = shape.rounded_rect([0.0, h - ledge_h, w, ledge_h], 0.0, swell1_c);
            shape = shape.rounded_rect([0.0, h - ledge_h, w, 1.5], 0.0, swell2_c);
        }
    }

    shape
}

/// Renders a decorative, non-focusable W1 Genius illustration framed inside its dedicated
/// four-ink sea-glass print plate (`#DDE9F2` light / `#316284` moonlit dark, zero white halo).
pub fn render_plate(pose: GeniusPose, plate: GeniusPlateKind, dark: bool, size: f32) -> El {
    let tokens = plate_tokens(dark);
    let ic = pose_icon(pose, dark);

    let (plate_w, plate_h, radius, shadow_off) = match plate {
        GeniusPlateKind::BookCover => ((size * 0.88).ceil(), size.ceil(), 10.0, 3.0),
        GeniusPlateKind::PortraitPlate => (size.ceil(), size.ceil(), 9.0, 2.0),
        GeniusPlateKind::DeskPlate => ((size * 1.24).ceil(), size.ceil(), 9.0, 2.0),
    };

    let pad_x = (plate_w * 0.06).clamp(2.5, 6.0);
    let pad_top = (plate_h * 0.07).clamp(2.5, 6.0);
    let avail_w = (plate_w - pad_x * 2.0).max(12.0);
    let avail_h = (plate_h - pad_top).max(12.0);

    // Compute exact icon size parameter (longest SVG viewBox side) so art fits inside the plate
    // with bottom flush against the print frame and zero cap clipping.
    let (icon_size, art_h) = match ic.view_box() {
        Some([_, _, vw, vh]) if vw > 0.0 && vh > 0.0 => {
            let scale = (avail_w / vw).min(avail_h / vh);
            let longest = vw.max(vh) * scale;
            (longest, (vh * scale).ceil())
        }
        _ => {
            let side = avail_w.min(avail_h);
            (side, side)
        }
    };

    let border_w = if matches!(plate, GeniusPlateKind::BookCover) {
        1.5
    } else {
        1.25
    };

    col()
        .key(format!("genius-plate-{}", pose.slug()))
        .focusable(false)
        .size(plate_w, plate_h)
        .radius(radius)
        .clip_rounded(radius)
        .fill(rgba(tokens.ground))
        .border(border_w, rgba(tokens.border))
        .box_shadow(hard_shadow(shadow_off, shadow_off, rgba(tokens.cast)))
        .shape_with(move |bounds, _| plate_backdrop_shape(bounds, plate, tokens))
        .justify_end()
        .child(
            el().focusable(false)
                .w_full()
                .h(art_h)
                .center()
                .child(icon(ic, icon_size).focusable(false)),
        )
}

/// Resolves a declarative desktop slot + state and returns the framed plate if `enabled` is true.
pub fn slot_plate_if_enabled(
    enabled: bool,
    slot: GeniusSlotId,
    state: GeniusState,
    dark: bool,
    size: f32,
) -> Option<(ResolvedGeniusSlot, El)> {
    if !enabled {
        return None;
    }
    let resolved = resolve_slot(slot, state);
    let plate = render_plate(resolved.pose, resolved.plate, dark, size);
    Some((resolved, plate))
}

/// Debug and verification gallery rendering all 6 canonical W1 poses on their framed sea-glass /
/// moonlit print plates plus the declarative desktop slot registry matrix.
pub fn mascot_gallery_view(dark: bool, p: InkwakePalette) -> El {
    let tokens = plate_tokens(dark);
    let mode_label = if dark {
        "Moonlit Print Plate (#316284 ground · #040D17 ink · zero white halo)"
    } else {
        "Sea-Glass Print Plate (#DDE9F2 ground · #0B1F3A ink)"
    };
    let card_border = with_alpha(p.line, if dark { 0.34 } else { 0.22 });

    let mut strip = row()
        .key("mascot-gallery-strip")
        .w_full()
        .gap(12.0)
        .center_y();

    for pose in GeniusPose::ALL {
        let ic = pose_icon(pose, dark);
        let vb_label = match ic.view_box() {
            Some([vx, vy, vw, vh]) => format!("{vx:.0} {vy:.0} {vw:.0}x{vh:.0}"),
            None => "invalid viewBox".to_owned(),
        };
        let suffix = if dark { "dark" } else { "light" };
        let (plate_kind, plate_size) = match pose {
            GeniusPose::Desk => (GeniusPlateKind::DeskPlate, 124.0),
            GeniusPose::Waist => (GeniusPlateKind::BookCover, 146.0),
            _ => (GeniusPlateKind::PortraitPlate, 140.0),
        };
        let card = col()
            .key(format!("mascot-gallery-card-{}", pose.slug()))
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .padding(12.0)
            .gap(10.0)
            .center()
            .radius(12.0)
            .fill(rgba(p.panel))
            .border(1.5, card_border)
            .child(
                el().w_full()
                    .h(168.0)
                    .center()
                    .child(render_plate(pose, plate_kind, dark, plate_size)),
            )
            .child(
                col()
                    .w_full()
                    .center()
                    .gap(2.0)
                    .child(text(pose.label()).font(TY_LABEL).color(rgba(p.ink)))
                    .child(
                        text(pose.watch_badge())
                            .font(TY_EYEBROW)
                            .color(if pose.is_on_watch() {
                                rgba(p.sea)
                            } else {
                                rgba(p.good)
                            }),
                    )
                    .child(
                        text(format!("genius-{WARDROBE_ID}-{}-{suffix}.svg", pose.slug()))
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted))
                            .truncate(),
                    )
                    .child(text(vb_label).font(TY_MONO_SM).color(rgba(p.ink2))),
            );
        strip = strip.child(card);
    }

    // Declarative Desktop Slot Contract (2 rows x 3 cols) verifying live state->pose + dry hints.
    let slot_rows = [
        [
            (GeniusSlotId::Welcome, GeniusState::Watching),
            (GeniusSlotId::Welcome, GeniusState::Clear),
            (GeniusSlotId::ExportDesk, GeniusState::Watching),
        ],
        [
            (GeniusSlotId::WatchStatus, GeniusState::Watching),
            (GeniusSlotId::WatchStatus, GeniusState::Open),
            (GeniusSlotId::WatchStatus, GeniusState::Clear),
        ],
    ];

    let mut slot_grid = col().key("mascot-gallery-slots").w_full().gap(10.0);

    for (r_idx, chunk) in slot_rows.into_iter().enumerate() {
        let mut r = row().w_full().gap(10.0).center_y();
        for (c_idx, (slot_id, state)) in chunk.into_iter().enumerate() {
            let resolved = resolve_slot(slot_id, state);
            r = r.child(
                row()
                    .key(format!("mascot-slot-demo-{r_idx}-{c_idx}"))
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .padding(10.0)
                    .gap(12.0)
                    .center_y()
                    .radius(10.0)
                    .fill(rgba(p.panel))
                    .border(1.0, card_border)
                    .child(render_plate(resolved.pose, resolved.plate, dark, 56.0))
                    .child(
                        col()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .gap(3.0)
                            .child(
                                text(format!(
                                    "{} · {} -> {}",
                                    resolved.manifest_id,
                                    resolved.state.slug(),
                                    resolved.pose.slug()
                                ))
                                .font(TY_MONO_SM)
                                .color(rgba(p.sea))
                                .truncate(),
                            )
                            .child(
                                text(resolved.hint)
                                    .font(TY_LABEL)
                                    .color(rgba(p.ink))
                                    .w_full()
                                    .wrap(),
                            ),
                    ),
            );
        }
        slot_grid = slot_grid.child(r);
    }

    let ground_hex = format!(
        "#{:02X}{:02X}{:02X}",
        tokens.ground.r, tokens.ground.g, tokens.ground.b
    );

    col()
        .key("mascot-gallery-view")
        .w_full()
        .h_full()
        .padding(22.0)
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
                            text("ANCHORGENIUS W1 GENIUS DISPLAY SYSTEM")
                                .font(TY_EYEBROW)
                                .color(rgba(p.sea)),
                        )
                        .child(
                            text(format!("{WARDROBE_NAME} : {mode_label}"))
                                .font(TY_CARD_TITLE)
                                .color(rgba(p.ink)),
                        ),
                )
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            el().size(14.0, 14.0)
                                .radius(4.0)
                                .fill(rgba(tokens.ground))
                                .border(1.0, rgba(tokens.border)),
                        )
                        .child(
                            el().px(10.0)
                                .py(4.0)
                                .radius(999.0)
                                .fill(rgba(p.panel))
                                .border(1.0, card_border)
                                .child(
                                    text(format!(
                                        "{} · 6 Poses · Plate {ground_hex}",
                                        WARDROBE_ID.to_ascii_uppercase()
                                    ))
                                        .font(TY_MONO_SM)
                                        .color(rgba(p.ink2)),
                                ),
                        ),
                ),
        )
        .child(strip)
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text("DECLARATIVE DESKTOP SLOTS (MANIFEST.JSON PARITY)")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted)),
                )
                .child(slot_grid),
        )
}
