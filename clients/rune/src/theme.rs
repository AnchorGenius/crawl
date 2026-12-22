use crawl_app_api::{InkwakePalette, LinkStatusInfo, LinkStatusSource, PaneSlot, Rgba8, VerdictTone};
use rune::shape::{LineCap, Shape};
use rune::tok::{Family, TextStyle};
use rune::{Color, Cursor, El, Icon, ScrollSpec, Shadow, canvas_with, col, el, icon, row, text};
use rune_kit_core::{ScrollBar, ScrollBarStyle};

/// Official AnchorGenius Logo A2 (Cap & Eyes Stamp, `#FFFDF7` fill + `#0B1F3A` deep navy ink).
pub static AG_EMBLEM: Icon = Icon::svg("ag-emblem", include_str!("../assets/emblem.svg"));

/// Self-hosted OFL AnchorGenius brand fonts matching `resources/css/themes/fonts.css`.
pub const BRAND_FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/hanken-grotesk-latin-wght-normal.woff2"),
    include_bytes!("../assets/fonts/space-grotesk-latin-wght-normal.woff2"),
    include_bytes!("../assets/fonts/jetbrains-mono-regular.woff2"),
    include_bytes!("../assets/fonts/jetbrains-mono-bold.woff2"),
];

/// Font slots resolve by the family name stored inside each file. The bundled JetBrains Mono
/// registers as `JetBrainsMonoNL NFM`, so that name must lead or text falls back to the system mono.
pub const BRAND_FAMILIES: (&str, &str) = (
    "Hanken Grotesk, Hanken Grotesk Variable, Inter",
    "JetBrainsMonoNL NFM, JetBrains Mono, JetBrains Mono Variable, ui-monospace",
);

const CAPTION_FAMILY: Family =
    Family::Named("Space Grotesk, Space Grotesk Variable, Hanken Grotesk");

// Authentic AnchorGenius Inkwake Typography Scale (Hanken Grotesk + Space Grotesk + JetBrains Mono)
pub const TY_HERO: TextStyle = TextStyle::new(28.0, 850.0)
    .tracking(-0.7)
    .features("'tnum' 1");
/// Launchpad headline: the single largest title on the Crawls screen.
pub const TY_DISPLAY: TextStyle = TextStyle::new(24.0, 800.0).tracking(-0.5);
pub const TY_PAGE_TITLE: TextStyle = TextStyle::new(20.0, 800.0).tracking(-0.35);
/// Editable URL field text (regular mono face, so typed addresses stay easy to scan).
pub const TY_URL_INPUT: TextStyle = TextStyle::new(13.5, 500.0).mono();
pub const TY_SERP_TITLE: TextStyle = TextStyle::new(15.5, 650.0);
pub const TY_BRAND: TextStyle = TextStyle::new(16.5, 700.0)
    .family(CAPTION_FAMILY)
    .tracking(-0.2);
pub const TY_CARD_TITLE: TextStyle = TextStyle::new(14.0, 750.0)
    .family(CAPTION_FAMILY)
    .tracking(-0.15);
pub const TY_BODY: TextStyle = TextStyle::new(13.0, 450.0);
pub const TY_LABEL: TextStyle = TextStyle::new(12.0, 600.0).family(CAPTION_FAMILY);
pub const TY_EYEBROW: TextStyle = TextStyle::new(10.5, 700.0)
    .family(CAPTION_FAMILY)
    .tracking(0.65);
pub const TY_MONO: TextStyle = TextStyle::new(11.5, 500.0)
    .mono()
    .features("'tnum' 1");
pub const TY_MONO_SM: TextStyle = TextStyle::new(10.8, 500.0)
    .mono()
    .features("'tnum' 1");

pub fn srgb_byte_to_linear(byte: u8) -> f32 {
    let s = f32::from(byte) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

pub fn rgba(c: Rgba8) -> Color {
    Color {
        r: srgb_byte_to_linear(c.r),
        g: srgb_byte_to_linear(c.g),
        b: srgb_byte_to_linear(c.b),
        a: f32::from(c.a) / 255.0,
    }
}

pub fn with_alpha(c: Rgba8, alpha: f32) -> Color {
    Color {
        r: srgb_byte_to_linear(c.r),
        g: srgb_byte_to_linear(c.g),
        b: srgb_byte_to_linear(c.b),
        a: alpha.clamp(0.0, 1.0),
    }
}

/// True zero-blur Inkwake hard offset cel shadow (`x y 0 color`).
pub const fn hard_shadow(x: f32, y: f32, color: Color) -> Shadow {
    Shadow {
        x,
        y,
        blur: 0.0,
        spread: 0.0,
        color,
        inset: false,
    }
}

/// Detects dark mode from the palette token (`paper` is midnight ocean in dark mode).
pub const fn is_dark_palette(p: InkwakePalette) -> bool {
    p.paper.r < 0x40
}

/// Signature Inkwake sheet shadow color (`#0B1F3A` in light, `rgba(98, 199, 234, 0.34)` in dark).
pub fn ink_shadow_color(dark: bool, p: InkwakePalette) -> Color {
    if dark {
        with_alpha(p.sea, 0.34)
    } else {
        rgba(p.ink)
    }
}

/// Signature Inkwake primary button shadow (`#E8B04B` gold in light, softened `#62C7EA` cyan in dark).
pub fn cta_shadow_color(dark: bool, p: InkwakePalette) -> Color {
    if dark {
        with_alpha(p.sea, 0.55)
    } else {
        rgba(p.gold)
    }
}

/// Frame around gold/ink primary fills. In dark mode a midnight keyline separates the gold fill
/// from its cyan shadow; a cyan frame there would vibrate against the gold.
fn primary_frame_color(dark: bool, p: InkwakePalette) -> Color {
    if dark { rgba(p.paper) } else { rgba(p.line) }
}

/// Width reserved beside every vertical scroll viewport (`scrollbar_style(p).strip()`).
pub const SCROLLBAR_GUTTER: f32 = 10.0;

/// Uniform maximum canvas width across all single-pane workspace routes.
pub const CANVAS_MAX_WIDTH: f32 = 1600.0;

/// Maximum canvas width when side-by-side Split View is active.
pub const SPLIT_MAX_WIDTH: f32 = 1920.0;

/// Always-visible native GPU vertical scrollbar matched to Nautical Parchment (light)
/// and Midnight Hull (dark). Automatically hides when content fits without overflowing.
pub fn scrollbar_style(p: InkwakePalette) -> ScrollBarStyle {
    let dark = is_dark_palette(p);
    let thumb = with_alpha(p.muted, if dark { 0.48 } else { 0.50 });
    let thumb_hover = with_alpha(p.ink2, if dark { 0.80 } else { 0.82 });
    let track_fill = with_alpha(p.sunk, if dark { 0.72 } else { 0.62 });
    let track_hover = if dark {
        with_alpha(p.line, 0.14)
    } else {
        with_alpha(p.sunk, 0.94)
    };
    let track_border = with_alpha(p.line, if dark { 0.24 } else { 0.16 });

    ScrollBarStyle::native(thumb, thumb_hover)
        .always_visible()
        .webkit_parts(SCROLLBAR_GUTTER, 2.0, 4.0)
        .min_thumb(36.0)
        .thumb_press(rgba(p.ink))
        .track(track_fill)
        .track_hover(track_hover)
        .track_border(1.0, track_border)
}

/// Wraps a keyed, sized element in a vertical scroll viewport with an always-visible
/// themed gutter scrollbar. Reserves `style.strip()` on the outer wrapper so the
/// scrollbar sits beside the viewport and never overlaps cards, borders, or badges.
#[track_caller]
pub fn vscroll(viewport: El, p: InkwakePalette) -> El {
    let style = scrollbar_style(p);
    viewport
        .scroll(ScrollSpec::default())
        .scroll_bar_styled(style)
        .pr(style.strip())
}

/// Convenience variant of [`vscroll`] that attaches an explicit unique viewport key.
#[track_caller]
pub fn vscroll_keyed(viewport: El, key: impl Into<String>, p: InkwakePalette) -> El {
    vscroll(viewport.key(key.into()), p)
}

/// Builds a pane-unique key so split panes never collide on scroll viewport keys.
pub fn pane_scroll_key(base: &str, pane: PaneSlot) -> String {
    match pane {
        PaneSlot::Primary => base.to_owned(),
        PaneSlot::Secondary => format!("{base}-secondary"),
    }
}

/// Subtle Inkwake halftone screentone dot pattern (`radial-gradient` cel texture, capped under 8%).
pub fn screentone_shape(size: [f32; 2], dot_color: Color, step: f32, r: f32) -> Shape {
    let mut shape = Shape::new();
    let w = size[0];
    let h = size[1];
    if w <= 2.0 || h <= 2.0 || step < 4.0 {
        return shape;
    }
    let mut y = step * 0.5;
    while y < h {
        let mut x = step * 0.5;
        while x < w {
            shape = shape.rounded_rect([x - r, y - r, r * 2.0, r * 2.0], r, dot_color);
            x += step;
        }
        y += step;
    }
    shape
}

/// Responsive viewport tier driven live by `cx.window_size()` on every frame/resize.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutTier {
    /// >= 1340pt: Ultrawide / full desktop (5-col scoreboard, 2x2 Bento + 364pt rail, 2-col detail).
    Wide,
    /// 1120..1340pt: Standard laptop/desktop (5-col scoreboard, 2x2 Bento + 324pt rail, 2-col detail).
    Desktop,
    /// 760..1120pt: Half-screen tiling / 14" HiDPI laptop (vertical scroll, full-width 2-col Bento + wide rail below).
    Medium,
    /// < 760pt: Narrow split tile / mobile width (2-row header/ribbon/bezel, single-column card stack).
    Compact,
}

#[derive(Clone, Copy, Debug)]
pub struct ViewportLayout {
    pub width: f32,
    pub height: f32,
    pub tier: LayoutTier,
}

impl ViewportLayout {
    pub fn from_size((w, h): (f32, f32)) -> Self {
        let width = if w.is_finite() && w > 100.0 { w } else { 1220.0 };
        let height = if h.is_finite() && h > 100.0 { h } else { 740.0 };
        let tier = if width >= 1340.0 {
            LayoutTier::Wide
        } else if width >= 1120.0 {
            LayoutTier::Desktop
        } else if width >= 760.0 {
            LayoutTier::Medium
        } else {
            LayoutTier::Compact
        };
        Self { width, height, tier }
    }

    pub const fn is_side_by_side(self) -> bool {
        matches!(self.tier, LayoutTier::Wide | LayoutTier::Desktop) && self.height >= 640.0
    }

    pub const fn is_compact(self) -> bool {
        matches!(self.tier, LayoutTier::Compact)
    }

    pub const fn is_stacked(self) -> bool {
        !self.is_side_by_side()
    }

    /// Site Summary card headers fit on one line (title, controls, drill chip).
    pub const fn bento_one_line(self) -> bool {
        self.width >= 1190.0 || self.is_compact()
    }

    /// One-line headers this narrow show the Filter control as an icon only.
    pub const fn bento_icon_filter(self) -> bool {
        self.bento_one_line() && self.width < 1440.0
    }

    pub const fn rail_width(self) -> f32 {
        match self.tier {
            LayoutTier::Wide => 364.0,
            LayoutTier::Desktop => 326.0,
            LayoutTier::Medium | LayoutTier::Compact => 0.0,
        }
    }

    pub const fn shell_pad(self) -> f32 {
        match self.tier {
            LayoutTier::Wide | LayoutTier::Desktop => 14.0,
            LayoutTier::Medium => 12.0,
            LayoutTier::Compact => 10.0,
        }
    }

    pub const fn card_pad(self) -> f32 {
        match self.tier {
            LayoutTier::Wide => 16.0,
            LayoutTier::Desktop | LayoutTier::Medium => 14.0,
            LayoutTier::Compact => 12.0,
        }
    }

    pub const fn gap(self) -> f32 {
        match self.tier {
            LayoutTier::Wide => 14.0,
            LayoutTier::Desktop | LayoutTier::Medium => 12.0,
            LayoutTier::Compact => 10.0,
        }
    }
}

/// Tier 1 Hero Inkwake cel panel (`.panel`): crisp `2px` ink frame + `4px 4px 0` hard cel shadow.
/// Reserved strictly for primary focal surfaces (Unified Verdict Sheet, Click Depth & Architecture, Page Hero).
pub fn hero_card_col(key: impl Into<String>, dark: bool, p: InkwakePalette) -> El {
    col()
        .key(key.into())
        .min_w(0.0)
        .radius(12.0)
        .fill(rgba(p.panel))
        .border(if dark { 1.5 } else { 2.0 }, rgba(p.line))
        .box_shadow(hard_shadow(4.0, 4.0, ink_shadow_color(dark, p)))
}

/// Tier 2 Calm Inkwake supporting panel (`.panel-calm`): warm ivory surface, soft `1.2px` ink hairline, NO hard shadow.
pub fn card_col(key: impl Into<String>, dark: bool, p: InkwakePalette) -> El {
    col()
        .key(key.into())
        .min_w(0.0)
        .radius(12.0)
        .fill(rgba(p.panel))
        .border(
            1.2,
            with_alpha(p.line, if dark { 0.34 } else { 0.20 }),
        )
}

/// Official AnchorGenius Logo A2 tile: Paper tile (`#F7F4EC`), deep navy ink outline, gold hard offset shadow.
pub fn brand_emblem_tile(p: InkwakePalette) -> El {
    let paper = Rgba8::rgb(0xF7, 0xF4, 0xEC);
    let navy = Rgba8::rgb(0x0B, 0x1F, 0x3A);
    el().size(34.0, 34.0)
        .radius(8.0)
        .fill(rgba(paper))
        .border(2.0, rgba(navy))
        .box_shadow(hard_shadow(2.0, 2.0, rgba(p.gold)))
        .center()
        .child(icon(&AG_EMBLEM, 26.0))
}

/// Signature Inkwake gold glint dot (`.glint`: gold fill + crisp ink outline).
pub fn glint_dot(p: InkwakePalette) -> El {
    el().size(9.0, 9.0)
        .radius(5.0)
        .fill(rgba(p.gold))
        .border(1.5, rgba(p.line))
}

/// Tier 1 Hero heading with signature Inkwake gold glint dot (reserved for focal hero panels).
pub fn section_heading(title: impl Into<String>, p: InkwakePalette) -> El {
    row()
        .gap(7.0)
        .center_y()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(glint_dot(p))
        .child(
            text(title.into())
                .font(TY_CARD_TITLE)
                .color(rgba(p.ink))
                .grow(1.0)
                .shrink()
                .truncate(),
        )
}

/// Tier 2 Calm supporting card heading (no gold glint dot so hero accents stay special).
pub fn calm_heading(title: impl Into<String>, p: InkwakePalette) -> El {
    text(title.into())
        .font(TY_CARD_TITLE)
        .color(rgba(p.ink))
        .grow(1.0)
        .shrink()
        .truncate()
}

/// Crisp GPU radial health score gauge (0..=100) with bold Inkwake ink rim & tabular numeral.
pub fn health_ring_gauge(score: u8, tone: VerdictTone, dark: bool, p: InkwakePalette) -> El {
    let frac = (f32::from(score) / 100.0).clamp(0.02, 1.0);
    let accent = match tone {
        VerdictTone::Healthy => p.good,
        VerdictTone::Caution => p.gold,
        VerdictTone::AtRisk => p.coral,
    };
    // Dark mode keeps rim and track deep: a cyan rim would read as a second data arc.
    let track = if dark {
        with_alpha(p.line, 0.16)
    } else {
        rgba(p.sunk)
    };
    let fg = rgba(accent);
    let rim = if dark { rgba(p.paper) } else { rgba(p.line) };

    let ring = canvas_with(move |size, _| {
        let mut shape = Shape::new();
        let cx = size[0] * 0.5;
        let cy = size[1] * 0.5;
        let r = (size[0].min(size[1]) * 0.5 - 4.5).max(8.0);

        let build_arc = |steps: usize, end_frac: f32| -> String {
            let mut path = String::new();
            let start = -std::f32::consts::FRAC_PI_2;
            let sweep = std::f32::consts::TAU * end_frac;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let a = start + sweep * t;
                let x = cx + r * a.cos();
                let y = cy + r * a.sin();
                if i == 0 {
                    path.push_str(&format!("M {x:.2} {y:.2}"));
                } else {
                    path.push_str(&format!(" L {x:.2} {y:.2}"));
                }
            }
            path
        };

        // Crisp ink outer rim for comic-instrument gauge look
        shape = shape.stroke_svg(&build_arc(48, 1.0), 7.6, LineCap::Round, rim);
        shape = shape.stroke_svg(&build_arc(48, 1.0), 5.0, LineCap::Round, track);
        shape = shape.stroke_svg(
            &build_arc((48.0 * frac).ceil().max(6.0) as usize, frac),
            5.2,
            LineCap::Round,
            fg,
        );
        shape
    })
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));

    el().size(56.0, 56.0)
        .child(ring)
        .child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .center()
                .child(
                    text(score.to_string())
                        .font(TextStyle::new(16.5, 850.0).features("'tnum' 1"))
                        .color(rgba(p.ink)),
                ),
        )
}

/// Tactile Inkwake button:
/// - `primary = true`: Hero CTA with bold fill + `3px 3px 0` gold/cyan hard shadow (use at most 1 per view!).
/// - `primary = false`: Calm flat secondary button with soft `1px` border and zero hard shadow.
pub fn action_button(key: &'static str, label: &str, primary: bool, p: InkwakePalette) -> El {
    action_button_shell(key, label, primary, p).child(
        text(label)
            .font(TY_LABEL)
            .color(action_button_fg(primary, p)),
    )
}

/// [`action_button`] with a leading stroke icon. `glyph` receives the resolved label color.
pub fn icon_action_button(
    key: &'static str,
    glyph: impl FnOnce(Color) -> El,
    label: &str,
    primary: bool,
    p: InkwakePalette,
) -> El {
    let fg = action_button_fg(primary, p);
    action_button_shell(key, label, primary, p).child(
        row()
            .gap(5.0)
            .center_y()
            .child(glyph(fg))
            .child(text(label).font(TY_LABEL).color(fg)),
    )
}

/// Square icon-only [`action_button`]. `label` is announced to assistive tech.
pub fn icon_only_button(
    key: &'static str,
    glyph: impl FnOnce(Color) -> El,
    label: &str,
    p: InkwakePalette,
) -> El {
    action_button_shell(key, label, false, p)
        .size(22.0, 22.0)
        .px(0.0)
        .radius(6.0)
        .child(glyph(action_button_fg(false, p)))
}

/// Card header drill-through chip: short label plus a drawn arrow. An empty label leaves the arrow alone.
pub fn drill_chip(
    key: &'static str,
    label: &str,
    a11y: &str,
    tone: Rgba8,
    tone_soft: Rgba8,
) -> El {
    let mut chip = row()
        .key(key)
        .role("button")
        .label(a11y)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(22.0)
        .px(if label.is_empty() { 5.0 } else { 7.5 })
        .gap(5.0)
        .center_y()
        .radius(6.0)
        .fill(rgba(tone_soft))
        .border(1.0, with_alpha(tone, 0.35))
        .hover_fill(with_alpha(tone, 0.22));
    if !label.is_empty() {
        chip = chip.child(text(label).font(TY_LABEL).color(rgba(tone)));
    }
    chip.child(icon_arrow_right(10.0, rgba(tone)))
}

/// Figure size of the strip under every hub and cutaway header.
pub const TY_KPI_VAL: TextStyle = TextStyle::new(20.0, 800.0)
    .tracking(-0.3)
    .features("'tnum' 1");

/// One figure inside a [`hub_strip`]: eyebrow, value and a short qualifier on the value's baseline.
/// `tone` is reserved for figures that need attention; healthy figures stay in ink.
pub fn strip_cell(
    key: &'static str,
    eyebrow: &'static str,
    value: String,
    sub: String,
    tone: Option<Rgba8>,
    p: InkwakePalette,
) -> El {
    col()
        .key(key)
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .px(12.0)
        .py(5.0)
        .gap(1.0)
        .radius(8.0)
        .child(text(eyebrow).font(TY_EYEBROW).color(rgba(p.muted)).truncate())
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_baseline()
                .child(
                    text(value)
                        .font(TY_KPI_VAL)
                        .color(rgba(tone.unwrap_or(p.ink)))
                        .truncate(),
                )
                .child(
                    text(sub)
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                ),
        )
}

/// First band of the figure-led hubs: one calm card, four cells, hairline separators.
pub fn hub_strip(key: &'static str, cells: [El; 4], vp: ViewportLayout, dark: bool, p: InkwakePalette) -> El {
    let rule = || el().w(1.0).h(30.0).fill(with_alpha(p.line_soft, 0.35));
    let card = card_col(key, dark, p).w_full().padding(4.0);
    let [a, b, c, d] = cells;
    if vp.width >= 780.0 {
        return card.child(
            row()
                .w_full()
                .center_y()
                .child(a)
                .child(rule())
                .child(b)
                .child(rule())
                .child(c)
                .child(rule())
                .child(d),
        );
    }
    card.gap(4.0)
        .child(row().w_full().center_y().child(a).child(rule()).child(b))
        .child(list_rule(p))
        .child(row().w_full().center_y().child(c).child(rule()).child(d))
}

/// Column header band shared by every table.
pub fn table_header_row(key: &'static str, p: InkwakePalette) -> El {
    row()
        .key(key)
        .w_full()
        .h(28.0)
        .pl(10.0)
        .pr(10.0 + SCROLLBAR_GUTTER)
        .gap(8.0)
        .center_y()
        .radius(6.0)
        .fill(rgba(p.sunk))
}

/// Click depth: plain figure up to D3, tinted tag once the page is deep or off the link graph.
pub fn depth_badge(label: &str, is_shelf: bool, is_deep: bool, p: InkwakePalette) -> El {
    if is_shelf {
        small_tag(label.to_owned(), p.coral, p.coral_soft)
    } else if is_deep {
        small_tag(label.to_owned(), p.warn, p.warn_soft)
    } else {
        text(label.to_owned()).font(TY_MONO_SM).color(rgba(p.ink2))
    }
}

/// Small tinted mono tag for counts and states inside table cells.
pub fn small_tag(label: String, fg: Rgba8, bg: Rgba8) -> El {
    el().px(6.0)
        .py(2.0)
        .radius(5.0)
        .fill(rgba(bg))
        .border(1.0, with_alpha(fg, 0.35))
        .child(text(label).font(TY_MONO_SM).color(rgba(fg)).truncate())
}

/// Quiet hairline between list rows.
pub fn list_rule(p: InkwakePalette) -> El {
    el().w_full().h(1.0).fill(with_alpha(p.line_soft, 0.22))
}

pub fn action_button_fg(primary: bool, p: InkwakePalette) -> Color {
    if primary { rgba(p.primary_fg) } else { rgba(p.ink2) }
}

pub fn action_button_shell(key: &'static str, label: &str, primary: bool, p: InkwakePalette) -> El {
    let dark = is_dark_palette(p);
    let bg = if primary {
        rgba(p.primary_bg)
    } else {
        rgba(p.panel)
    };
    let mut b = el()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(30.0)
        .px(12.0)
        .center()
        .radius(8.0)
        .fill(bg)
        .border(
            if primary { 1.5 } else { 1.0 },
            if primary {
                primary_frame_color(dark, p)
            } else {
                with_alpha(p.line, if dark { 0.34 } else { 0.22 })
            },
        )
        .hover_fill(if primary {
            bg.brightness(1.12)
        } else {
            rgba(p.sunk)
        });
    if primary {
        b = b.box_shadow(hard_shadow(3.0, 3.0, cta_shadow_color(dark, p)));
    }
    b
}

/// Calm Tier 2 pill / segmented toggle (tinted active fill, soft border, NO hard shadow).
pub fn pill(
    key: impl Into<String>,
    label: &str,
    active: bool,
    accent: Rgba8,
    accent_soft: Rgba8,
    p: InkwakePalette,
) -> El {
    let dark = is_dark_palette(p);
    let k = key.into();
    el().key(k)
        .role("button")
        .label(label)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(26.0)
        .px(10.0)
        .center()
        .radius(999.0)
        .fill(if active {
            rgba(accent_soft)
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if active {
                with_alpha(accent, if dark { 0.85 } else { 0.65 })
            } else {
                with_alpha(p.line, if dark { 0.26 } else { 0.16 })
            },
        )
        .hover_fill(if active {
            rgba(accent_soft)
        } else {
            rgba(p.sunk)
        })
        .child(
            text(label)
                .font(TY_LABEL)
                .color(if active { rgba(p.ink) } else { rgba(p.muted) }),
        )
}

/// Underlined text tab with an optional count, for the sections of a crawl and of a page.
/// It reads as text, so it never competes with the boxed workspace tabs above.
#[allow(clippy::too_many_arguments)]
pub fn section_tab(
    key: &'static str,
    name: String,
    count: Option<usize>,
    active: bool,
    accent: Rgba8,
    warm: Option<Rgba8>,
    compact: bool,
    p: InkwakePalette,
) -> El {
    let dark = is_dark_palette(p);
    let label = match count {
        Some(n) => format!("{name} ({n})"),
        None => name.clone(),
    };
    let mut tab = row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(31.0)
        .px(if compact { 6.0 } else { 10.0 })
        .gap(if compact { 4.0 } else { 6.0 })
        .center_y()
        .border_sides(
            [0.0, 0.0, 2.5, 0.0],
            if active { rgba(accent) } else { Color::TRANSPARENT },
        )
        .hover_fill(with_alpha(p.sea, if dark { 0.14 } else { 0.08 }))
        .child(
            text(name)
                .font(TY_LABEL)
                .color(if active { rgba(p.ink) } else { rgba(p.ink2) })
                .truncate(),
        );
    if let Some(n) = count {
        tab = tab.child(
            el().px(if compact { 4.0 } else { 5.5 })
                .h(16.0)
                .center()
                .radius(999.0)
                .fill(match warm {
                    Some(soft) => rgba(soft),
                    None => with_alpha(p.line, if dark { 0.16 } else { 0.08 }),
                })
                .child(text(n.to_string()).font(TY_MONO_SM).color(if warm.is_some() {
                    rgba(accent)
                } else {
                    rgba(p.muted)
                })),
        );
    }
    tab
}

/// Text link with a drawn arrow, for a jump to another section.
pub fn jump_label(label: impl Into<String>, p: InkwakePalette) -> El {
    row()
        .gap(5.0)
        .center_y()
        .child(text(label.into()).font(TY_LABEL).color(rgba(p.sea)))
        .child(icon_arrow_right(10.0, rgba(p.sea)))
}

/// Label with a drawn chevron, for content that opens in place.
pub fn disclosure_label(label: &str, open: bool, p: InkwakePalette) -> El {
    let fg = if open { rgba(p.sea) } else { rgba(p.ink2) };
    row()
        .gap(4.0)
        .center_y()
        .child(text(label).font(TY_LABEL).color(fg))
        .child(icon_drawer_chevron(10.0, !open, fg))
}

/// Reports from the core use an ASCII arrow; the interface shows the real glyph.
pub fn arrow_text(raw: &str) -> String {
    raw.replace("->", "\u{2192}")
}

pub fn status_badge(code: u16, hops: usize, p: InkwakePalette) -> El {
    let (bg, fg, border_c) = if code >= 400 || code == 0 {
        (rgba(p.coral_soft), rgba(p.coral), with_alpha(p.coral, 0.70))
    } else if hops > 0 || (300..400).contains(&code) {
        (rgba(p.warn_soft), rgba(p.warn), with_alpha(p.warn, 0.70))
    } else {
        (rgba(p.good_soft), rgba(p.good), with_alpha(p.good, 0.60))
    };
    let label = if code == 0 {
        "ERR".to_owned()
    } else if hops > 0 {
        format!("{code} ({hops}h)")
    } else {
        code.to_string()
    };
    el().px(6.5)
        .py(2.0)
        .radius(5.0)
        .fill(bg)
        .border(1.0, border_c)
        .child(text(label).font(TY_MONO_SM).color(fg))
}

/// Deterministic HTTP status pill for incoming/outgoing links and editorial link rows.
pub fn link_status_badge(status: Option<&LinkStatusInfo>, p: InkwakePalette) -> El {
    let dark = is_dark_palette(p);
    let Some(st) = status.filter(|s| s.is_known()) else {
        return el()
            .px(6.0)
            .py(2.0)
            .radius(5.0)
            .fill(rgba(p.sunk))
            .border(
                1.0,
                with_alpha(p.line_soft, if dark { 0.34 } else { 0.42 }),
            )
            .child(
                text("Unchecked")
                    .font(TY_MONO_SM)
                    .color(rgba(p.muted)),
            );
    };

    let base = arrow_text(&st.short_label());
    let label = if st.source == Some(LinkStatusSource::PreviousRun) {
        format!("{base} · prev")
    } else {
        base
    };
    let (bg, fg, border_c) = if st.is_broken() {
        (rgba(p.coral_soft), rgba(p.coral), with_alpha(p.coral, 0.75))
    } else if st.is_redirect() {
        (rgba(p.warn_soft), rgba(p.warn), with_alpha(p.warn, 0.75))
    } else {
        (rgba(p.good_soft), rgba(p.good), with_alpha(p.good, 0.70))
    };

    el().px(6.0)
        .py(2.0)
        .radius(5.0)
        .fill(bg)
        .border(1.0, border_c)
        .child(text(label).font(TY_MONO_SM).color(fg))
}

pub fn verdict_tone_colors(tone: VerdictTone, p: InkwakePalette) -> (Color, Color, &'static str) {
    match tone {
        VerdictTone::AtRisk => (rgba(p.coral_soft), rgba(p.coral), "AT RISK"),
        VerdictTone::Caution => (rgba(p.warn_soft), rgba(p.warn), "CAUTION"),
        VerdictTone::Healthy => (rgba(p.good_soft), rgba(p.good), "HEALTHY"),
    }
}

/// Joyful AnchorGenius Inkwake nautical palette per template lane (matches `inkwake.css` chart tokens).
pub fn template_palette_rgba8(idx: usize, is_trap: bool, dark: bool, p: InkwakePalette) -> Rgba8 {
    if is_trap {
        return p.warn;
    }
    const LIGHT: [Rgba8; 6] = [
        Rgba8::rgb(0x0B, 0x1F, 0x3A), // Inkwake Deep Navy (CORE)
        Rgba8::rgb(0x1F, 0x5A, 0x87), // Inkwake Deep Sea Blue (Primary)
        Rgba8::rgb(0x1E, 0x6B, 0x45), // Inkwake Kelp Emerald
        Rgba8::rgb(0xE8, 0xB0, 0x4B), // Inkwake Anchor Gold
        Rgba8::rgb(0xE0, 0x5A, 0x47), // Inkwake Buoy Coral
        Rgba8::rgb(0x4C, 0x7E, 0xA8), // Inkwake Coastal Cerulean
    ];
    const DARK: [Rgba8; 6] = [
        Rgba8::rgb(0x7F, 0xA8, 0xC9), // Luminous Sea Mist
        Rgba8::rgb(0x62, 0xC7, 0xEA), // Luminous Inkwake Cyan
        Rgba8::rgb(0x7F, 0xDC, 0xA8), // Luminous Kelp Mint
        Rgba8::rgb(0xF4, 0xC2, 0x5B), // Luminous Anchor Gold
        Rgba8::rgb(0xFF, 0x8E, 0x7A), // Luminous Buoy Coral
        Rgba8::rgb(0x93, 0xB8, 0xE6), // Luminous Sky Blue
    ];
    let pal = if dark { &DARK } else { &LIGHT };
    pal[idx % pal.len()]
}

/// Horizontal consistency meter for the Template X-Ray panel with crisp ink framing.
pub fn contract_meter(key: &'static str, label: &'static str, pct: f32, p: InkwakePalette) -> El {
    let clamped = pct.clamp(0.0, 100.0);
    let tone = if clamped >= 95.0 {
        rgba(p.good)
    } else if clamped >= 70.0 {
        rgba(p.warn)
    } else {
        rgba(p.coral)
    };
    let filled_grow = (clamped / 100.0).max(0.02);
    let empty_grow = (1.0 - clamped / 100.0).max(0.0);

    row()
        .key(key)
        .w_full()
        .h(17.0)
        .gap(8.0)
        .center_y()
        .child(text(label).font(TY_MONO_SM).color(rgba(p.ink2)).w(76.0))
        .child(
            row()
                .grow(1.0)
                .h(7.0)
                .radius(4.0)
                .fill(rgba(p.panel))
                .border(1.0, with_alpha(p.line, 0.35))
                .child(el().grow(filled_grow).h_full().radius(3.0).fill(tone))
                .child(el().grow(empty_grow).h_full()),
        )
        .child(
            text(format!("{clamped:.0}%"))
                .font(TY_MONO_SM)
                .color(tone)
                .w(36.0),
        )
}

/// Crisp GPU stroke Home / Crawls Dashboard icon (scaled cleanly from 16x16 viewBox).
pub fn icon_home(size: f32, color: Color) -> El {
    canvas_with(move |bounds, _| {
        let s = bounds[0].min(bounds[1]) / 16.0;
        let sw = (1.65 * s).max(1.2);
        let roof = format!(
            "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
            2.2 * s,
            7.7 * s,
            8.0 * s,
            2.4 * s,
            13.8 * s,
            7.7 * s
        );
        let walls = format!(
            "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
            4.0 * s,
            6.6 * s,
            4.0 * s,
            13.4 * s,
            12.0 * s,
            13.4 * s,
            12.0 * s,
            6.6 * s
        );
        let door = format!(
            "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
            6.7 * s,
            13.4 * s,
            6.7 * s,
            9.6 * s,
            9.3 * s,
            9.6 * s,
            9.3 * s,
            13.4 * s
        );
        Shape::new()
            .stroke_svg(&roof, sw, LineCap::Round, color)
            .stroke_svg(&walls, sw, LineCap::Round, color)
            .stroke_svg(&door, sw * 0.9, LineCap::Round, color)
    })
    .size(size, size)
}

/// Crisp GPU stroke Back Arrow icon (<-).
pub fn icon_arrow_left(size: f32, color: Color) -> El {
    canvas_with(move |bounds, _| {
        let s = bounds[0].min(bounds[1]) / 16.0;
        let sw = (1.75 * s).max(1.25);
        let stem = format!(
            "M {:.2} {:.2} L {:.2} {:.2}",
            13.0 * s,
            8.0 * s,
            3.4 * s,
            8.0 * s
        );
        let head = format!(
            "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
            7.4 * s,
            3.8 * s,
            3.2 * s,
            8.0 * s,
            7.4 * s,
            12.2 * s
        );
        Shape::new()
            .stroke_svg(&stem, sw, LineCap::Round, color)
            .stroke_svg(&head, sw, LineCap::Round, color)
    })
    .size(size, size)
}

/// Crisp GPU stroke Forward Arrow icon (->).
pub fn icon_arrow_right(size: f32, color: Color) -> El {
    canvas_with(move |bounds, _| {
        let s = bounds[0].min(bounds[1]) / 16.0;
        let sw = (1.75 * s).max(1.25);
        let stem = format!(
            "M {:.2} {:.2} L {:.2} {:.2}",
            3.0 * s,
            8.0 * s,
            12.6 * s,
            8.0 * s
        );
        let head = format!(
            "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
            8.6 * s,
            3.8 * s,
            12.8 * s,
            8.0 * s,
            8.6 * s,
            12.2 * s
        );
        Shape::new()
            .stroke_svg(&stem, sw, LineCap::Round, color)
            .stroke_svg(&head, sw, LineCap::Round, color)
    })
    .size(size, size)
}

/// Crisp GPU stroke Up-Level Arrow icon.
pub fn icon_arrow_up(size: f32, color: Color) -> El {
    canvas_with(move |bounds, _| {
        let s = bounds[0].min(bounds[1]) / 16.0;
        let sw = (1.75 * s).max(1.25);
        let stem = format!(
            "M {:.2} {:.2} L {:.2} {:.2}",
            8.0 * s,
            13.0 * s,
            8.0 * s,
            3.4 * s
        );
        let head = format!(
            "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
            3.8 * s,
            7.4 * s,
            8.0 * s,
            3.2 * s,
            12.2 * s,
            7.4 * s
        );
        Shape::new()
            .stroke_svg(&stem, sw, LineCap::Round, color)
            .stroke_svg(&head, sw, LineCap::Round, color)
    })
    .size(size, size)
}

/// Crisp GPU stroke Breadcrumb Chevron separator (>).
pub fn icon_chevron_left(size: f32, color: Color) -> El {
    const LEFT: &[&[[f32; 2]]] = &[&[[10.0, 3.6], [5.6, 8.0], [10.0, 12.4]]];
    stroke_glyph(size, color, 1.6, LEFT)
}

pub fn icon_chevron_right(size: f32, color: Color) -> El {
    canvas_with(move |bounds, _| {
        let s = bounds[0].min(bounds[1]) / 16.0;
        let sw = (1.6 * s).max(1.1);
        let path = format!(
            "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
            6.0 * s,
            3.6 * s,
            10.4 * s,
            8.0 * s,
            6.0 * s,
            12.4 * s
        );
        Shape::new().stroke_svg(&path, sw, LineCap::Round, color)
    })
    .size(size, size)
}

/// Shared 16x16 viewBox polyline stroke for the small control glyphs below.
fn stroke_glyph(size: f32, color: Color, weight: f32, lines: &'static [&'static [[f32; 2]]]) -> El {
    canvas_with(move |bounds, _| {
        let s = bounds[0].min(bounds[1]) / 16.0;
        let sw = (weight * s).max(1.1);
        let mut shape = Shape::new();
        for line in lines {
            let path = line
                .iter()
                .enumerate()
                .map(|(i, [x, y])| {
                    let cmd = if i == 0 { "M" } else { "L" };
                    format!("{cmd} {:.2} {:.2}", x * s, y * s)
                })
                .collect::<Vec<_>>()
                .join(" ");
            shape = shape.stroke_svg(&path, sw, LineCap::Round, color);
        }
        shape
    })
    .size(size, size)
}

/// Disclosure chevron: points up while the drawer is closed (it opens upward), down once open.
pub fn icon_drawer_chevron(size: f32, open: bool, color: Color) -> El {
    const UP: &[&[[f32; 2]]] = &[&[[3.6, 10.2], [8.0, 5.8], [12.4, 10.2]]];
    const DOWN: &[&[[f32; 2]]] = &[&[[3.6, 5.8], [8.0, 10.2], [12.4, 5.8]]];
    stroke_glyph(size, color, 1.8, if open { DOWN } else { UP })
}

/// Check mark for finished steps.
pub fn icon_check(size: f32, color: Color) -> El {
    const CHECK: &[&[[f32; 2]]] = &[&[[3.2, 8.4], [6.6, 11.8], [12.8, 4.6]]];
    stroke_glyph(size, color, 2.2, CHECK)
}

/// Close cross for tabs.
pub fn icon_close(size: f32, color: Color) -> El {
    const CROSS: &[&[[f32; 2]]] = &[&[[4.2, 4.2], [11.8, 11.8]], &[[11.8, 4.2], [4.2, 11.8]]];
    stroke_glyph(size, color, 1.7, CROSS)
}

/// Two-pane frame for Split View.
pub fn icon_split(size: f32, color: Color) -> El {
    const PANES: &[&[[f32; 2]]] = &[
        &[[2.2, 3.2], [13.8, 3.2], [13.8, 12.8], [2.2, 12.8], [2.2, 3.2]],
        &[[8.0, 3.2], [8.0, 12.8]],
    ];
    stroke_glyph(size, color, 1.5, PANES)
}

/// Crisp GPU stroke Chain-Link icon for inline linked-content badges.
pub fn icon_link(size: f32, color: Color) -> El {
    canvas_with(move |bounds, _| {
        let s = bounds[0].min(bounds[1]) / 16.0;
        let sw = (1.55 * s).max(1.1);
        let left_loop = format!(
            "M {:.2} {:.2} L {:.2} {:.2} C {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} L {:.2} {:.2}",
            6.6 * s,
            10.6 * s,
            4.8 * s,
            12.4 * s,
            3.2 * s,
            13.6 * s,
            1.6 * s,
            11.4 * s,
            3.4 * s,
            9.6 * s,
            5.2 * s,
            7.8 * s
        );
        let right_loop = format!(
            "M {:.2} {:.2} L {:.2} {:.2} C {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} L {:.2} {:.2}",
            9.4 * s,
            5.4 * s,
            11.2 * s,
            3.6 * s,
            12.8 * s,
            2.4 * s,
            14.4 * s,
            4.6 * s,
            12.6 * s,
            6.4 * s,
            10.8 * s,
            8.2 * s
        );
        let bridge = format!(
            "M {:.2} {:.2} L {:.2} {:.2}",
            6.2 * s,
            9.8 * s,
            9.8 * s,
            6.2 * s
        );
        Shape::new()
            .stroke_svg(&left_loop, sw, LineCap::Round, color)
            .stroke_svg(&right_loop, sw, LineCap::Round, color)
            .stroke_svg(&bridge, sw, LineCap::Round, color)
    })
    .size(size, size)
}

/// Shared dialog plate: every modal has the same rim, corner, spacing, and ink shadow.
pub fn modal_card(key: &'static str, width: f32, compact: bool, dark: bool, p: InkwakePalette) -> El {
    col()
        .key(key)
        .w(width)
        .padding(if compact { 14.0 } else { 18.0 })
        .gap(14.0)
        .radius(12.0)
        .fill(rgba(p.panel))
        .border(1.5, if dark { rgba(p.line) } else { rgba(p.ink) })
        .box_shadow(hard_shadow(4.0, 4.0, ink_shadow_color(dark, p)))
}

/// Dimmed full-window layer that centres one dialog.
pub fn modal_backdrop(key: &'static str, card: El) -> El {
    el().key(key)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.52,
        })
        .child(card)
}

/// Drawn checkbox: a sea plate with a tick when on, an empty outline when off.
pub fn check_box(on: bool, p: InkwakePalette) -> El {
    let base = el().size(15.0, 15.0).radius(4.0).center();
    if on {
        base.fill(rgba(p.sea))
            .border(1.0, rgba(p.sea))
            .child(icon_check(11.0, rgba(p.panel)))
    } else {
        base.fill(rgba(p.panel)).border(1.0, with_alpha(p.muted, 0.70))
    }
}

/// One option of a single choice: radio mark, title, one line of help, and an optional tag.
pub fn choice_card(
    key: impl Into<String>,
    title: &str,
    desc: &str,
    tag: Option<(&str, Rgba8, Rgba8)>,
    active: bool,
    p: InkwakePalette,
) -> El {
    let radio = el()
        .size(14.0, 14.0)
        .radius(7.0)
        .center()
        .fill(rgba(p.panel))
        .border(
            1.5,
            if active {
                rgba(p.sea)
            } else {
                with_alpha(p.muted, 0.60)
            },
        );
    let radio = if active {
        radio.child(el().size(6.0, 6.0).radius(3.0).fill(rgba(p.sea)))
    } else {
        radio
    };
    let mut head = row().w_full().gap(7.0).center_y().child(radio).child(
        text(title)
            .font(TY_LABEL)
            .color(rgba(p.ink))
            .grow(1.0)
            .shrink()
            .truncate(),
    );
    if let Some((label, fg, bg)) = tag {
        head = head.child(small_tag(label.to_owned(), fg, bg));
    }
    col()
        .key(key.into())
        .role("button")
        .label(title)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .padding(10.0)
        .gap(4.0)
        .radius(8.0)
        .fill(if active {
            rgba(p.sea_soft)
        } else {
            Color::TRANSPARENT
        })
        .border(
            if active { 1.5 } else { 1.0 },
            if active {
                rgba(p.sea)
            } else {
                with_alpha(p.line_soft, 0.32)
            },
        )
        .hover_fill(rgba(p.sea_soft))
        .child(head)
        .child(
            text(desc)
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        )
}

/// On or off switch row: drawn checkbox and its label.
pub fn check_row(key: &'static str, label: &str, on: bool, p: InkwakePalette) -> El {
    row()
        .key(key)
        .role("button")
        .label(format!("{label}: {}", if on { "on" } else { "off" }))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(28.0)
        .px(6.0)
        .gap(8.0)
        .center_y()
        .radius(6.0)
        .hover_fill(rgba(p.sea_soft))
        .child(check_box(on, p))
        .child(
            text(label)
                .font(TY_LABEL)
                .color(if on { rgba(p.ink) } else { rgba(p.muted) })
                .shrink()
                .truncate(),
        )
}
