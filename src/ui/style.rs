//! What the lyrics can look like, and the helpers Aeri's lyrics renderer asks for: every field
//! of its themes, though Settings changes only a few.
//!
//! Adapted from ytm-rs (`preset.rs`, `theme.rs`, `ui/shell.rs`), GPL-3.0.

use std::sync::LazyLock;

use egui::{Color32, Context, FontId, Id, Rect, vec2};
use serde::Deserialize;

pub use super::parts::{glass, regular, shade};

/// Aeri's own look by whether words light up one by one, letters wave and lit words glow.
/// Kept for good: the renderer tells looks apart by their address.
pub fn look(words: bool, wave: bool, glow: bool) -> &'static LyricStyle {
    static LOOKS: LazyLock<[LyricStyle; 8]> = LazyLock::new(|| {
        std::array::from_fn(|i| {
            let (words, wave, glow) = (i & 1 != 0, i & 2 != 0, i & 4 != 0);
            let glow = if glow { 0.5 } else { 0.0 };
            LyricStyle {
                rem: 16.0,
                opacity_transition: Timing { secs: 0.195, ..Default::default() },
                blur_transition: Timing { secs: 0.35, ..Default::default() },
                fill: if words { Fill::Sweep } else { Fill::Line },
                letter_wave: LetterWave { on: wave, ..Default::default() },
                wobble: wave,
                glow_alpha: glow,
                long_glow_alpha: glow,
                ..Default::default()
            }
        })
    });
    &LOOKS[usize::from(words) | usize::from(wave) << 1 | usize::from(glow) << 2]
}

pub fn weighted(weight: Weight, size: f32) -> FontId {
    match weight {
        Weight::Light | Weight::Regular | Weight::Medium => super::named(size, "lyrics regular"),
        Weight::Semibold => super::named(size, "lyrics semibold"),
        Weight::Bold | Weight::ExtraBold => super::named(size, "lyrics bold"),
    }
}

pub fn with_alpha(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

/// Between two colors as they're drawn, their opacity already in them.
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

pub fn anim(ctx: &Context, id: impl std::hash::Hash + std::fmt::Debug, target: f32, secs: f32) -> f32 {
    ctx.animate_value_with_time(Id::unique(id), target, secs)
}

pub fn anim_bool(ctx: &Context, id: impl std::hash::Hash + std::fmt::Debug, on: bool, secs: f32) -> f32 {
    let t = ctx.animate_bool_with_time(Id::unique(id), on, secs);
    1.0 - (1.0 - t).powi(3)
}

/// From `top` to `bottom` down `rect`.
pub fn vgradient(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    for (at, color) in [(rect.left_top(), top), (rect.right_top(), top), (rect.right_bottom(), bottom), (rect.left_bottom(), bottom)] {
        mesh.colored_vertex(at, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}
/// A soft ellipse of colour, placed in fractions of the view.
#[derive(Clone, Deserialize)]
#[serde(default)]
pub struct Overlay {
    pub color: String,
    pub alpha: f32,
    pub x: f32,
    pub y: f32,
    pub rx: f32,
    pub ry: f32,
}

impl Default for Overlay {
    fn default() -> Self {
        Self { color: "white".into(), alpha: 0.1, x: 0.5, y: 0.5, rx: 0.5, ry: 0.5 }
    }
}

/// Where other singers' lines go.
#[derive(Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAlign {
    /// v2 and v3 on the right, v1000 (everyone) in the middle.
    #[default]
    Stock,
    /// Everyone on `align`.
    Same,
    /// v1 on the left, everyone else on the right.
    OnlyV1Left,
}

#[derive(Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weight {
    Regular,
    Semibold,
    #[default]
    Bold,
    /// 500: halfway between Regular and Semibold.
    Medium,
    /// 250. Latin in the interface's own face; other faces draw it as Regular.
    Light,
    /// Weight 800. Inter's and Figtree's bold already is; an installed font gets its own instance,
    /// and the other bundled fonts draw their bold, the heaviest they have.
    ExtraBold,
}

#[derive(Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    /// Soft per-character karaoke wipe on word-timed lyrics. Line-timed ones fade in whole.
    #[default]
    Sweep,
    /// Each word lights fully when it starts.
    Word,
    /// The whole line lights at once, word timing or not (richsync off).
    Line,
}

#[derive(Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Instrumental {
    /// Better Lyrics' music note filling with a wave.
    #[default]
    Note,
    /// Apple Music's three dots filling in turn.
    Dots,
    /// A ring that closes as the break passes.
    Ring,
    /// A note glyph, pulsing.
    Glyph,
    /// Nothing: the break is empty.
    Hidden,
}

/// A transition: `frac` of the line's length plus `secs`, after `delay`.
#[derive(Clone, Copy, Deserialize)]
#[serde(default)]
pub struct Timing {
    pub frac: f32,
    pub secs: f32,
    pub delay: f32,
}

impl Default for Timing {
    fn default() -> Self {
        Self { frac: 0.0, secs: 0.2, delay: 0.0 }
    }
}

/// A word's transient bump while it's sung (`@keyframes` on `.blyrics--word`).
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct WordBounce {
    /// Peak lift in em.
    pub lift: f32,
    /// Peak scale.
    pub scale: f32,
    pub secs: f32,
    /// Where it rests afterwards, in em above the line.
    pub settle: f32,
    /// Overshoots like a spring rather than easing.
    pub spring: bool,
    /// Longer on longer words: this much of the word's length, on top of `secs`.
    pub dur_ratio: f32,
    /// A sideways shift at its peak, em.
    pub side_em: f32,
    /// The word's lit opacity as it starts. 0: full from the start.
    pub from_alpha: f32,
}

/// `--blyrics-letter-wave-*`.
#[derive(Clone, Copy, Deserialize)]
#[serde(default)]
pub struct LetterWave {
    pub on: bool,
    /// Crest and settle in em.
    pub crest: f32,
    pub settle: f32,
    pub secs: f32,
    /// How much held words' letters swell.
    pub emphasis: f32,
    /// A word held this long swells by `emphasis`.
    pub long_secs: f32,
    /// Only words held at least this long, and of at most this many letters (0: any), wave.
    pub min_secs: f32,
    pub max_letters: usize,
    /// Letters' scale before they're sung.
    pub rest_scale: f32,
    /// The glow on waving words, rem, in place of `glow_rem`.
    pub glow_rem: f32,
}

impl Default for LetterWave {
    fn default() -> Self {
        Self { on: true, crest: 0.05, settle: 0.02, secs: 0.9, emphasis: 1.11, long_secs: 1.5, min_secs: 0.0, max_letters: 0, rest_scale: 1.0, glow_rem: 0.0 }
    }
}

#[derive(Clone, Deserialize)]
#[serde(default)]
pub struct LyricStyle {
    pub agent_align: AgentAlign,
    pub weight: Weight,
    pub font: String,
    /// Points per rem. Always YouTube Music's 10 unless a theme is the app's own design.
    pub rem: f32,
    /// `--blyrics-font-size` in rem by window width: `[[min_width_px, rem], ...]`.
    pub font_rem: Vec<[f32; 2]>,
    /// `clamp(min rem, vw %, max rem)`; replaces `font_rem` when set.
    pub font_vw: Option<[f32; 3]>,
    /// Lyrics this much bigger in full screen.
    pub fullscreen_scale: f32,
    pub line_height: f32,
    pub letter_spacing_em: f32,
    /// Space above and below each line, rem.
    pub line_padding_rem: f32,
    /// `.blyrics-container { padding-inline: start end }`, px.
    pub padding_inline: [f32; 2],
    /// Where the active line sits, a fraction down the view.
    pub anchor: f32,
    pub fill: Fill,
    /// `--blyrics-lyric-inactive-color`'s alpha: unsung words, before their line's opacity.
    pub dim_alpha: f32,
    pub sung_color: String,
    /// Colours per singer, v1 first; replaces `sung_color` for those who have one.
    pub agent_colors: Vec<String>,
    /// Unsung words in their singer's colour, not white.
    pub dim_from_agent: bool,
    /// Lines already sung, `[opacity, blur px]` by distance from the active line. The last
    /// entry goes on for the rest. Empty: `[1, 0]`.
    pub past: Vec<[f32; 2]>,
    /// … and lines still to come.
    pub upcoming: Vec<[f32; 2]>,
    /// The same two for line-timed lyrics, when a theme styles them differently.
    pub past_line_synced: Vec<[f32; 2]>,
    pub upcoming_line_synced: Vec<[f32; 2]>,
    /// Past lines' text alpha and colour in place of `dim_alpha` and white.
    pub past_dim_alpha: Option<f32>,
    pub past_color: String,
    pub opacity_transition: Timing,
    pub blur_transition: Timing,
    /// The same two for lines turning past and turning active, when they differ.
    /// Curve of line transitions, `cubic-bezier(a, b, c, d)`.
    pub line_ease: Option<[f32; 4]>,
    pub past_opacity_transition: Option<Timing>,
    pub past_blur_transition: Option<Timing>,
    pub active_opacity_transition: Option<Timing>,
    pub active_blur_transition: Option<Timing>,
    /// The next line goes sharp and full this long before it's sung (`.blyrics--pre-animating`).
    pub pre_sharp_secs: f32,
    /// The sung line's opacity on line-timed lyrics (word-timed ones are fully opaque).
    pub active_opacity_line_synced: Option<f32>,
    /// Line opacity while the reader scrolls.
    pub scroll_opacity: f32,
    /// Line scale while the reader scrolls.
    pub scroll_scale: Option<f32>,
    /// A hovered line's opacity; its blur stays unless `hover_reveal` is on.
    pub hover_opacity: Option<f32>,
    /// A box behind the hovered line: `[white alpha, radius px]`.
    pub hover_box: Option<[f32; 2]>,
    /// Text alpha while the reader scrolls or hovers a line, for themes whose unsung text is hidden.
    pub reveal_dim_alpha: Option<f32>,
    /// How long a line-timed line takes to fade in.
    pub line_fade_secs: f32,
    /// Hovering a line brings it to full opacity with no blur.
    pub hover_reveal: bool,
    /// `--blyrics-hover-scale`.
    pub hover_scale: Option<f32>,
    /// `--blyrics-scale` and `--blyrics-active-scale`.
    pub rest_scale: f32,
    pub active_scale: f32,
    pub scale_secs: f32,
    /// Curves of the line growing and shrinking, `cubic-bezier(a, b, c, d)`.
    pub scale_ease: Option<[f32; 4]>,
    pub scale_exit_ease: Option<[f32; 4]>,
    /// A line becoming active slides in: `[rem from the side, secs]`. Other singers' from the other side.
    pub line_enter: Option<[f32; 2]>,
    pub letter_wave: LetterWave,
    pub wobble: bool,
    pub wobble_secs: f32,
    pub word_bounce: Option<WordBounce>,
    /// Unsung words rest this many px low and glide up as they're sung, over `word_rise_secs`.
    pub word_rise_px: f32,
    pub word_rise_secs: f32,
    /// Unsung words' scale, growing to full as they're sung.
    pub word_rest_scale: f32,
    /// Extra space between words, em.
    pub word_gap_em: f32,
    /// A soft shadow under words: `[px down, alpha]`.
    pub word_shadow: Option<[f32; 2]>,
    /// The sung colour's alpha.
    pub active_alpha: f32,
    /// Sweep timing: seconds it starts early, and its length against the word's.
    pub sweep_lead: f32,
    pub sweep_ratio: f32,
    /// Glow timing: its length against the word's, and its shortest, seconds.
    pub glow_ratio: f32,
    pub glow_min_secs: f32,
    /// Sung words settle to this alpha after this many seconds: `[alpha, secs]`.
    pub sung_fade: Option<[f32; 2]>,
    pub glow_color: String,
    /// `--blyrics-glow-color`'s alpha on words, and on held words.
    pub glow_alpha: f32,
    pub long_glow_alpha: f32,
    pub glow_rem: f32,
    /// A coloured band at the sweep's edge: stops from the edge back, band width in words.
    pub sweep_band: Vec<String>,
    pub sweep_band_width: f32,
    /// Outline of sung text: `[width em]` in `stroke_color`.
    pub stroke_em: f32,
    pub stroke_color: String,
    /// `.blyrics-background-lyric` font size (em).
    pub background_em: f32,
    /// Background vocals' opacity against the line, and their weight.
    pub background_alpha: f32,
    pub background_weight: Weight,
    /// The romanized line under a line not in Latin letters: its colour, its alpha, and its
    /// size against the usual (a third of the line's, times 1.6). Romanization timed word by
    /// word is sung in the line's own colours.
    pub roman_color: String,
    pub roman_alpha: f32,
    pub roman_scale: f32,
    /// The translated line: the same, its usual size a third of the line's, times 2.
    pub trans_color: String,
    pub trans_alpha: f32,
    pub trans_scale: f32,
    /// Which of the two sit in a pill: filled with `pill_color` at `pill_alpha`, outlined in
    /// `pill_line_color` at `pill_line_alpha`.
    pub roman_pill: bool,
    pub trans_pill: bool,
    pub pill_color: String,
    pub pill_alpha: f32,
    pub pill_line_color: String,
    pub pill_line_alpha: f32,
    pub instrumental: Instrumental,
    /// The break's icon, rem across.
    pub instrumental_rem: Option<f32>,
    /// It breathes: `[smallest, largest, secs]`.
    pub instrumental_breathe: Option<[f32; 3]>,
    /// In a glass chip of this white alpha.
    pub instrumental_chip: Option<f32>,
    /// Credits' alpha: `[at rest, focused]`. Below zero: hidden.
    pub credits_alpha: [f32; 2],
    /// Lines fade out at the view's edges, in fractions of it: `[top, bottom]`.
    pub edge_fade: [f32; 2],
    /// Wrapped lines come out about even (`text-wrap: balance`).
    pub balance: bool,
    /// `font_vw` by window width, `[below px, min rem, vw, max rem]`, narrowest first.
    pub font_vw_steps: Vec<[f32; 4]>,
    /// Space above and below lines in full screen, rem.
    pub fullscreen_padding_rem: Option<f32>,
    /// The light behind the active line: `[alpha, px it reaches past the line]`.
    pub aura: Option<[f32; 2]>,
    /// A short bar beside the active line: `[width, height, alpha, px left of it]`.
    pub marker_px: Option<[f32; 4]>,
    /// Sung lines slide away: `[distance rem (negative: left), secs]`.
    pub line_exit: Option<[f32; 2]>,
    /// Lit words fading back when their line ends: `[secs, delay]`.
    pub exit_fade: Option<[f32; 2]>,
    /// A glow colour per singer, v1 first.
    pub agent_glow: Vec<String>,
    /// Colours of the aura, side by side along the line, in place of the sung colour.
    pub aura_colors: Vec<String>,
    /// Colours down the marker bar, in place of the sung colour.
    pub marker_colors: Vec<String>,
    /// A glow around the whole sung line (`text-shadow`): `[px, alpha]`, in these colours, wider each.
    pub active_glow: Option<[f32; 2]>,
    pub active_glow_colors: Vec<String>,
    /// The same on a hovered line.
    pub hover_glow: Option<[f32; 2]>,
    /// Soft colour behind the lyrics' column.
    pub column_overlays: Vec<Overlay>,
    /// Colour in lines not being sung, against full (`filter: saturate`).
    pub rest_saturate: f32,
    /// How long each line takes to scroll by how far it is from the sung one `i`, in ms:
    /// `[above, above log, below, below log, below step]`, as `above + ln(i + 1) * above log`
    /// and `below + ln(i + 1) * below log + i * below step`. Replaces `scroll_secs`.
    pub scroll_curve: Option<[f32; 5]>,
    /// Line-timed lyrics: each word this much after the last, seconds.
    pub line_stagger: f32,
    /// Songs whose lyrics are nothing but an instrumental break show as having none.
    pub hide_instrumental_only: bool,
    /// The sweep's soft edge, in words, and where its two ends finish.
    pub sweep_soft: Option<f32>,
    pub sweep_end: Option<[f32; 2]>,
    /// Unsung text's alpha on a hovered line.
    pub hover_dim_alpha: Option<f32>,
    /// The hover box: white alpha of its outline, and how it pops in `[scale, secs]`.
    pub hover_box_line: f32,
    pub hover_box_pop: Option<[f32; 2]>,
    /// The marker on a hovered line, this alpha.
    pub marker_hover: f32,
    /// The glow's curve, and it finishing over this many seconds after its line ends.
    pub glow_ease: Option<[f32; 4]>,
    pub glow_fade_secs: f32,
    /// Background vocals: em above them, and their lit alpha after they're sung.
    pub background_gap_em: f32,
    pub background_sung_alpha: Option<f32>,
    /// The word shadow's spread against the usual; none on words already lit.
    pub word_shadow_blur: f32,
    pub word_shadow_unsung: bool,
    /// `padding-inline: clamp(min px, vw %, max px)`, in place of `padding_inline`.
    pub padding_vw: Option<[f32; 3]>,
    /// `padding-block: clamp(min px, vh %, max px)` on lines, in place of `line_padding_rem`.
    pub line_padding_vh: Option<[f32; 3]>,
    /// Space above the first line, px.
    pub padding_top: f32,
    /// `padding_inline` in full screen.
    pub fullscreen_inline: Option<[f32; 2]>,
    /// `font_vw` in full screen, in place of `fullscreen_scale`.
    pub font_vw_full: Option<[f32; 3]>,
    /// Credits: in the middle, how heavy, and rem above them.
    pub credits_center: bool,
    pub credits_weight: Weight,
    pub credits_margin_rem: f32,
    /// A soft glow behind the break's glyph, white alpha.
    pub instrumental_glow: f32,
    /// Dots' `[size, gap]`, em.
    pub dot_em: Option<[f32; 2]>,
    /// The ring waves as it closes.
    pub ring_wave: bool,
    /// The Resume Autoscroll button: `[radius px, white fill, white outline]`.
    pub resume_look: [f32; 3],
    /// How long lines take to change while the reader scrolls.
    pub scroll_transition: Option<Timing>,
    /// Opacity's own time while the reader scrolls, when it differs from `scroll_transition`.
    pub scroll_opacity_transition: Option<Timing>,
    /// How much of a word's length unsung words take to rise, on top of `word_rise_secs`.
    pub word_rise_ratio: f32,
    /// Unsung words rest this many em low.
    pub word_rest_em: f32,
    /// The sung line's unsung words' alpha under the pointer.
    pub hover_unsung_alpha: Option<f32>,
    /// `hover_glow` only on the line being sung.
    pub hover_glow_sung_only: bool,
    /// Hovering the panel at all reveals every line, as scrolling does.
    pub panel_reveal: bool,
    /// Background vocals while they're being sung, against the line's: alpha.
    pub background_lit_alpha: Option<f32>,
    /// A sung line leaving goes toward its own side.
    pub line_exit_by_side: bool,
    /// A line turning active sharpens from this blur, in place of its resting one.
    pub active_blur_from: Option<f32>,
    /// The bar beside other singers' lines.
    pub marker_colors_alt: Vec<String>,
    /// `rest_saturate` four lines away and more.
    pub rest_saturate_far: Option<f32>,
    /// The resume button: height, text, black fill, shadow `[px down, blur, alpha]`, moved by `[x, y]` px.
    pub resume_height: Option<f32>,
    pub resume_text_px: Option<f32>,
    pub resume_black: bool,
    pub resume_shadow: Option<[f32; 3]>,
    /// In full screen, the Resume Autoscroll button's own spot: `[px from the lyrics' left,
    /// fraction of their height down]`.
    pub resume_fullscreen: Option<[f32; 2]>,
    /// `--blyrics-scroll-*`.
    pub scroll_secs: f32,
    pub scroll_ease: [f32; 4],
    pub scroll_offset: f32,
    pub early_scroll: f32,
}

impl Default for LyricStyle {
    fn default() -> Self {
        Self {
            agent_align: AgentAlign::Stock,
            weight: Weight::Bold,
            font: "inter".into(),
            rem: 10.0,
            font_rem: vec![[0.0, 3.0]],
            font_vw: None,
            fullscreen_scale: 1.0,
            line_height: 1.333,
            letter_spacing_em: 0.0,
            line_padding_rem: 2.0,
            padding_inline: [0.0, 0.0],
            anchor: 0.37,
            fill: Fill::Sweep,
            dim_alpha: 0.3,
            sung_color: "white".into(),
            agent_colors: Vec::new(),
            dim_from_agent: false,
            past: Vec::new(),
            upcoming: Vec::new(),
            past_line_synced: Vec::new(),
            upcoming_line_synced: Vec::new(),
            past_dim_alpha: None,
            past_color: String::new(),
            opacity_transition: Timing::default(),
            blur_transition: Timing::default(),
            line_ease: None,
            past_opacity_transition: None,
            past_blur_transition: None,
            active_opacity_transition: None,
            active_blur_transition: None,
            pre_sharp_secs: 0.0,
            active_opacity_line_synced: None,
            scroll_opacity: 1.0,
            scroll_scale: None,
            hover_opacity: None,
            hover_box: None,
            reveal_dim_alpha: None,
            line_fade_secs: 0.33,
            hover_reveal: false,
            hover_scale: None,
            rest_scale: 0.95,
            active_scale: 1.0,
            scale_secs: 0.166,
            scale_ease: None,
            scale_exit_ease: None,
            line_enter: None,
            letter_wave: LetterWave::default(),
            wobble: true,
            wobble_secs: 1.0,
            word_bounce: None,
            word_rise_px: 0.0,
            word_rise_secs: 0.4,
            word_rest_scale: 1.0,
            word_gap_em: 0.0,
            word_shadow: None,
            active_alpha: 1.0,
            sweep_lead: 0.1,
            sweep_ratio: 1.6,
            glow_ratio: 1.2,
            glow_min_secs: 1.2,
            sung_fade: None,
            glow_color: "white".into(),
            glow_alpha: 0.5,
            long_glow_alpha: 0.5,
            glow_rem: 0.8,
            sweep_band: Vec::new(),
            sweep_band_width: 0.6,
            stroke_em: 0.0,
            stroke_color: String::new(),
            background_em: 0.75,
            background_alpha: 0.78,
            background_weight: Weight::Semibold,
            roman_color: String::new(),
            roman_alpha: 0.6,
            roman_scale: 1.0,
            trans_color: String::new(),
            trans_alpha: 0.6,
            trans_scale: 1.0,
            roman_pill: true,
            trans_pill: false,
            pill_color: "white".into(),
            pill_alpha: 0.05,
            pill_line_color: "white".into(),
            pill_line_alpha: 0.1,
            instrumental: Instrumental::Note,
            instrumental_rem: None,
            instrumental_breathe: None,
            instrumental_chip: None,
            credits_alpha: [0.2, 0.85],
            edge_fade: [0.0, 0.0],
            balance: false,
            font_vw_steps: Vec::new(),
            fullscreen_padding_rem: None,
            aura: None,
            marker_px: None,
            line_exit: None,
            exit_fade: None,
            agent_glow: Vec::new(),
            aura_colors: Vec::new(),
            marker_colors: Vec::new(),
            active_glow: None,
            active_glow_colors: Vec::new(),
            hover_glow: None,
            column_overlays: Vec::new(),
            rest_saturate: 1.0,
            scroll_curve: None,
            line_stagger: 0.05,
            hide_instrumental_only: false,
            sweep_soft: None,
            sweep_end: None,
            hover_dim_alpha: None,
            hover_box_line: 0.0,
            hover_box_pop: None,
            marker_hover: 0.0,
            glow_ease: None,
            glow_fade_secs: 0.0,
            background_gap_em: 0.1,
            background_sung_alpha: None,
            word_shadow_blur: 1.0,
            word_shadow_unsung: false,
            padding_vw: None,
            line_padding_vh: None,
            padding_top: 0.0,
            fullscreen_inline: None,
            font_vw_full: None,
            credits_center: false,
            credits_weight: Weight::Regular,
            credits_margin_rem: 0.0,
            instrumental_glow: 0.0,
            dot_em: None,
            ring_wave: false,
            resume_look: [10.0, 0.10, 0.2],
            scroll_transition: None,
            scroll_opacity_transition: None,
            word_rise_ratio: 0.0,
            word_rest_em: 0.0,
            hover_unsung_alpha: None,
            hover_glow_sung_only: false,
            panel_reveal: false,
            background_lit_alpha: None,
            line_exit_by_side: false,
            active_blur_from: None,
            marker_colors_alt: Vec::new(),
            rest_saturate_far: None,
            resume_height: None,
            resume_text_px: None,
            resume_black: false,
            resume_shadow: None,
            resume_fullscreen: None,
            scroll_secs: 0.75,
            scroll_ease: [0.86, 0.0, 0.2, 1.0],
            scroll_offset: 0.5,
            early_scroll: 0.54,
        }
    }
}

/// Resolve a colour name from the presets: "white", "black", "accent"/"cover", or "#rrggbb".
pub fn paint(name: &str, accent: Color32) -> Color32 {
    match name {
        "accent" | "cover" => accent,
        "white" | "" => Color32::WHITE,
        "black" => Color32::BLACK,
        s => hex(s).unwrap_or(Color32::WHITE),
    }
}

/// A theme's colour where leaving it out means something of its own (the stock look, a
/// colour worked out from others): "white", "black" or "#rrggbb", else `None`.
pub fn colour(name: &str) -> Option<Color32> {
    match name {
        "white" => Some(Color32::WHITE),
        "black" => Some(Color32::BLACK),
        s => hex(s),
    }
}

/// `colour`, where the accent is at hand: "accent"/"cover" too.
pub fn colour_or(name: &str, accent: Color32) -> Option<Color32> {
    match name {
        "accent" | "cover" => Some(accent),
        s => colour(s),
    }
}

/// "#rrggbb" as a colour.
pub fn hex(s: &str) -> Option<Color32> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// A theme's soft light: an ellipse of colour fading out. Six triangles' worth of rings,
/// so it costs next to nothing to draw.
pub fn overlay_light(painter: &egui::Painter, area: Rect, o: &Overlay, accent: Color32) {
    const STEPS: usize = 40;
    const RINGS: [(f32, f32); 4] = [(0.0, 1.0), (0.4, 0.55), (0.72, 0.18), (1.0, 0.0)];
    let color = with_alpha(paint(&o.color, accent), o.alpha);
    let c = area.min + vec2(area.width() * o.x, area.height() * o.y);
    let (rx, ry) = (area.width() * o.rx, area.height() * o.ry);
    let mut m = egui::Mesh::default();
    for &(t, a) in &RINGS {
        for i in 0..STEPS {
            let (sin, cos) = (i as f32 / STEPS as f32 * std::f32::consts::TAU).sin_cos();
            m.colored_vertex(c + vec2(cos * rx, sin * ry) * t, color.gamma_multiply(a));
        }
    }
    let at = |ring: usize, i: usize| (ring * STEPS + i % STEPS) as u32;
    for ring in 0..RINGS.len() - 1 {
        for i in 0..STEPS {
            m.add_triangle(at(ring, i), at(ring, i + 1), at(ring + 1, i));
            m.add_triangle(at(ring, i + 1), at(ring + 1, i + 1), at(ring + 1, i));
        }
    }
    painter.add(m);
}
