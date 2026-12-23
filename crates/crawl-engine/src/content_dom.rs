use scraper::{ElementRef, Html, Node, Selector};
use sha2::{Digest, Sha256};
use url::Url;

use crate::content_types::{
    ChromeHeading, ChunkFitness, ContentAnalysis, ContentBoundaryKind, ContentSection,
    HeadingCountBreakdown, MissingAltImage, SectionElements, SectionLink,
};
use crate::parser::{document_base_url, is_in_host_scope, normalize_url};

const MIN_LANDMARK_WORDS: u32 = 20;
const MIN_DENSITY_WORDS: u32 = 30;
const MIN_INTRO_WORDS: u32 = 10;
const MAX_PREVIEW_CHARS: usize = 1200;
const MAX_CONTEXT_SNIPPET_CHARS: usize = 120;
const MAX_MISSING_ALT_IMAGES: usize = 40;
const MAX_IMAGE_SRC_CHARS: usize = 160;
const INTRO_HEADING_TEXT: &str = "Introduction (before first heading)";

/// Extract deterministic DOM content boundary, heading/section tree, per-section links,
/// structured elements, and chrome-polluted headings from raw HTML.
pub fn extract_dom_content(
    html: &str,
    final_url: &Url,
    include_subdomains: bool,
) -> ContentAnalysis {
    let doc = Html::parse_document(html);
    let base_url = document_base_url(&doc, final_url);
    let page_urls = PageUrls {
        final_url,
        base_url: &base_url,
    };
    let mut analysis = ContentAnalysis {
        url: final_url.to_string(),
        has_source_html: true,
        ..ContentAnalysis::default()
    };

    let body_sel = Selector::parse("body").expect("valid selector");
    let Some(body) = doc.select(&body_sel).next() else {
        return analysis;
    };

    let mut collector = BoundaryCollector::default();
    let body_metrics = collect_boundary_metrics(body, body, false, &mut collector);

    let total_words = body_metrics.raw_words.words;
    let total_bp_count = body_metrics.boilerplate_count;

    let (boundary_kind, main_root, body_words) =
        select_main_boundary(body, &body_metrics, &collector, total_words, total_bp_count);

    let chrome_words = total_words.saturating_sub(body_words);
    let signal_ratio_pct =
        ((body_words as f32 / total_words.max(1) as f32) * 100.0).round().clamp(0.0, 100.0) as u8;

    let chrome_headings = collect_chrome_headings(body, main_root, boundary_kind);
    let (headings_count, sections, mut missing_alt_images) =
        extract_sections(main_root, page_urls, include_subdomains);
    collect_chrome_missing_alt_images(
        body,
        main_root,
        boundary_kind,
        page_urls,
        &mut missing_alt_images,
    );

    analysis.boundary_kind = boundary_kind;
    analysis.total_words = total_words;
    analysis.body_words = body_words;
    analysis.chrome_words = chrome_words;
    analysis.signal_ratio_pct = signal_ratio_pct;
    analysis.headings_count = headings_count;
    analysis.sections = sections;
    analysis.chrome_headings = chrome_headings;
    analysis.missing_alt_images = missing_alt_images;
    analysis
}

/// The page address and the address its relative links start from (`<base href>`).
#[derive(Clone, Copy)]
struct PageUrls<'a> {
    final_url: &'a Url,
    base_url: &'a Url,
}

#[derive(Clone, Copy, Debug, Default)]
struct WordRun {
    words: u32,
    starts_with_word: bool,
    ends_with_word: bool,
    has_separator: bool,
}

impl WordRun {
    fn from_text(text: &str) -> Self {
        let mut words = 0u32;
        let mut in_word = false;
        let mut starts_with_word = false;
        let mut ends_with_word = false;
        let mut has_separator = false;
        let mut first = true;

        for ch in text.chars() {
            if ch.is_whitespace() {
                has_separator = true;
                in_word = false;
                ends_with_word = false;
            } else {
                if first {
                    starts_with_word = true;
                }
                if !in_word {
                    words = words.saturating_add(1);
                    in_word = true;
                }
                ends_with_word = true;
            }
            first = false;
        }

        Self {
            words,
            starts_with_word,
            ends_with_word,
            has_separator,
        }
    }

    fn push_boundary(&mut self) {
        self.has_separator = true;
        self.ends_with_word = false;
    }

    fn append(&mut self, other: Self) {
        if other.words == 0 {
            if other.has_separator {
                self.push_boundary();
            }
            return;
        }

        if self.words == 0 {
            if !self.has_separator {
                self.starts_with_word = other.starts_with_word;
            }
            self.words = other.words;
            self.ends_with_word = other.ends_with_word;
            self.has_separator = self.has_separator || other.has_separator;
            return;
        }

        if self.ends_with_word && other.starts_with_word {
            self.words = self.words.saturating_add(other.words.saturating_sub(1));
        } else {
            self.words = self.words.saturating_add(other.words);
        }
        self.ends_with_word = other.ends_with_word;
        self.has_separator = self.has_separator || other.has_separator;
    }

    fn wrap_block(mut self) -> Self {
        self.starts_with_word = false;
        self.ends_with_word = false;
        self.has_separator = true;
        self
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct SubtreeMetrics {
    raw_words: WordRun,
    non_bp_words: WordRun,
    boilerplate_count: u32,
}

#[derive(Clone, Copy, Debug)]
struct LandmarkCandidate<'a> {
    el: ElementRef<'a>,
    non_bp_words: u32,
    dom_index: usize,
}

#[derive(Clone, Copy, Debug)]
struct DensityCandidate<'a> {
    el: ElementRef<'a>,
    non_bp_words: u32,
    raw_words: u32,
    bp_count: u32,
    dom_index: usize,
}

#[derive(Default)]
struct BoundaryCollector<'a> {
    next_dom_index: usize,
    main_candidates: Vec<LandmarkCandidate<'a>>,
    article_candidates: Vec<LandmarkCandidate<'a>>,
    role_main_candidates: Vec<LandmarkCandidate<'a>>,
    density_candidates: Vec<DensityCandidate<'a>>,
}

fn collect_boundary_metrics<'a>(
    el: ElementRef<'a>,
    body: ElementRef<'a>,
    in_boilerplate: bool,
    collector: &mut BoundaryCollector<'a>,
) -> SubtreeMetrics {
    if is_non_visible_element(el) {
        return SubtreeMetrics::default();
    }

    let dom_index = collector.next_dom_index;
    collector.next_dom_index += 1;

    let is_body = el.id() == body.id();
    let self_is_bp = !is_body && is_boilerplate_element(el);
    let child_in_bp = in_boilerplate || self_is_bp;
    let is_block = is_block_boundary_tag(el.value().name());

    let mut raw_words = WordRun::default();
    let mut own_non_bp_words = WordRun::default();
    let mut boilerplate_count = u32::from(self_is_bp);

    for child in el.children() {
        match child.value() {
            Node::Text(text) => {
                let run = WordRun::from_text(text);
                raw_words.append(run);
                own_non_bp_words.append(run);
            }
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    let sub = collect_boundary_metrics(child_el, body, child_in_bp, collector);
                    raw_words.append(sub.raw_words);
                    own_non_bp_words.append(sub.non_bp_words);
                    boilerplate_count = boilerplate_count.saturating_add(sub.boilerplate_count);
                }
            }
            _ => {}
        }
    }

    if is_block {
        raw_words = raw_words.wrap_block();
        own_non_bp_words = own_non_bp_words.wrap_block();
    }

    if !is_body && !self_is_bp {
        let tag = el.value().name();
        if tag == "main" {
            collector.main_candidates.push(LandmarkCandidate {
                el,
                non_bp_words: own_non_bp_words.words,
                dom_index,
            });
        }
        if tag == "article" && !in_boilerplate {
            collector.article_candidates.push(LandmarkCandidate {
                el,
                non_bp_words: own_non_bp_words.words,
                dom_index,
            });
        }
        if has_role(el, "main") {
            collector.role_main_candidates.push(LandmarkCandidate {
                el,
                non_bp_words: own_non_bp_words.words,
                dom_index,
            });
        }
        if matches!(tag, "div" | "section") && !in_boilerplate {
            collector.density_candidates.push(DensityCandidate {
                el,
                non_bp_words: own_non_bp_words.words,
                raw_words: raw_words.words,
                bp_count: boilerplate_count,
                dom_index,
            });
        }
    }

    SubtreeMetrics {
        raw_words,
        non_bp_words: if self_is_bp {
            if is_block {
                WordRun::default().wrap_block()
            } else {
                WordRun::default()
            }
        } else {
            own_non_bp_words
        },
        boilerplate_count,
    }
}

fn pick_best_landmark<'a>(
    candidates: &[LandmarkCandidate<'a>],
    min_words: u32,
) -> Option<LandmarkCandidate<'a>> {
    let mut best: Option<LandmarkCandidate<'a>> = None;
    for &cand in candidates {
        if cand.non_bp_words < min_words {
            continue;
        }
        let better = match best {
            None => true,
            Some(prev) => {
                cand.non_bp_words > prev.non_bp_words
                    || (cand.non_bp_words == prev.non_bp_words && cand.dom_index < prev.dom_index)
            }
        };
        if better {
            best = Some(cand);
        }
    }
    best
}

fn select_main_boundary<'a>(
    body: ElementRef<'a>,
    body_metrics: &SubtreeMetrics,
    collector: &BoundaryCollector<'a>,
    total_words: u32,
    total_bp_count: u32,
) -> (ContentBoundaryKind, ElementRef<'a>, u32) {
    if let Some(best) = pick_best_landmark(&collector.main_candidates, MIN_LANDMARK_WORDS) {
        return (ContentBoundaryKind::MainLandmark, best.el, best.non_bp_words);
    }

    if let Some(best) = pick_best_landmark(&collector.article_candidates, MIN_LANDMARK_WORDS) {
        return (
            ContentBoundaryKind::ArticleLandmark,
            best.el,
            best.non_bp_words,
        );
    }

    if let Some(best) = pick_best_landmark(&collector.role_main_candidates, MIN_LANDMARK_WORDS) {
        return (ContentBoundaryKind::RoleMain, best.el, best.non_bp_words);
    }

    let mut best_density: Option<DensityCandidate<'a>> = None;
    for &cand in &collector.density_candidates {
        if cand.non_bp_words < MIN_DENSITY_WORDS {
            continue;
        }
        let strictly_smaller = cand.raw_words < total_words;
        let excludes_boilerplate = cand.bp_count < total_bp_count;
        if !strictly_smaller && !excludes_boilerplate {
            continue;
        }
        let better = match best_density {
            None => true,
            Some(prev) => {
                let cand_nested_chrome = cand.raw_words.saturating_sub(cand.non_bp_words);
                let prev_nested_chrome = prev.raw_words.saturating_sub(prev.non_bp_words);
                (
                    cand.non_bp_words,
                    std::cmp::Reverse(cand_nested_chrome),
                    std::cmp::Reverse(cand.bp_count),
                    std::cmp::Reverse(cand.dom_index),
                ) > (
                    prev.non_bp_words,
                    std::cmp::Reverse(prev_nested_chrome),
                    std::cmp::Reverse(prev.bp_count),
                    std::cmp::Reverse(prev.dom_index),
                )
            }
        };
        if better {
            best_density = Some(cand);
        }
    }

    if let Some(best) = best_density {
        return (
            ContentBoundaryKind::DensityFallback,
            best.el,
            best.non_bp_words,
        );
    }

    (
        ContentBoundaryKind::BodyFallback,
        body,
        body_metrics.non_bp_words.words,
    )
}

fn collect_chrome_headings(
    body: ElementRef<'_>,
    main_root: ElementRef<'_>,
    boundary_kind: ContentBoundaryKind,
) -> Vec<ChromeHeading> {
    let mut out = Vec::new();
    walk_chrome_headings(body, body, main_root, boundary_kind, None, false, &mut out);
    out
}

fn walk_chrome_headings(
    el: ElementRef<'_>,
    body: ElementRef<'_>,
    main_root: ElementRef<'_>,
    boundary_kind: ContentBoundaryKind,
    active_landmark: Option<&'static str>,
    inside_main: bool,
    out: &mut Vec<ChromeHeading>,
) {
    if is_non_visible_element(el) {
        return;
    }

    let now_inside_main = inside_main || el.id() == main_root.id();
    let now_landmark = if el.id() != body.id() {
        boilerplate_landmark_name(el).or(active_landmark)
    } else {
        active_landmark
    };

    let tag = el.value().name();
    if heading_level(tag).is_some() {
        let landmark = if let Some(lm) = now_landmark {
            Some(lm)
        } else if boundary_kind != ContentBoundaryKind::BodyFallback && !now_inside_main {
            Some("outside-main")
        } else {
            None
        };

        if let Some(lm) = landmark {
            let text = collect_visible_text(el, false);
            if !text.is_empty() {
                out.push(ChromeHeading {
                    tag: tag.to_owned(),
                    text,
                    landmark: lm.to_owned(),
                });
            }
        }
        return;
    }

    for child in el.children() {
        if let Some(child_el) = ElementRef::wrap(child) {
            walk_chrome_headings(
                child_el,
                body,
                main_root,
                boundary_kind,
                now_landmark,
                now_inside_main,
                out,
            );
        }
    }
}

struct ChromeImageWalkCtx<'a> {
    body: ElementRef<'a>,
    main_root: ElementRef<'a>,
    boundary_kind: ContentBoundaryKind,
    page_urls: PageUrls<'a>,
}

fn collect_chrome_missing_alt_images(
    body: ElementRef<'_>,
    main_root: ElementRef<'_>,
    boundary_kind: ContentBoundaryKind,
    page_urls: PageUrls<'_>,
    out: &mut Vec<MissingAltImage>,
) {
    if out.len() >= MAX_MISSING_ALT_IMAGES {
        return;
    }
    let ctx = ChromeImageWalkCtx {
        body,
        main_root,
        boundary_kind,
        page_urls,
    };
    walk_chrome_missing_alt_images(body, &ctx, None, false, out);
}

fn walk_chrome_missing_alt_images(
    el: ElementRef<'_>,
    ctx: &ChromeImageWalkCtx<'_>,
    active_landmark: Option<&'static str>,
    inside_main: bool,
    out: &mut Vec<MissingAltImage>,
) {
    if out.len() >= MAX_MISSING_ALT_IMAGES || is_non_visible_element(el) {
        return;
    }

    let now_inside_main = inside_main || el.id() == ctx.main_root.id();
    let now_landmark = if el.id() != ctx.body.id() {
        boilerplate_landmark_name(el).or(active_landmark)
    } else {
        active_landmark
    };

    if el.value().name() == "img" {
        let landmark_label = if let Some(lm) = now_landmark {
            Some(format!("<{lm}>"))
        } else if ctx.boundary_kind != ContentBoundaryKind::BodyFallback && !now_inside_main {
            Some("outside-main".to_owned())
        } else {
            None
        };

        if let Some(label) = landmark_label
            && let Some(img) = extract_missing_alt_image(el, ctx.page_urls, Some(label), true)
        {
            out.push(img);
        }
        return;
    }

    for child in el.children() {
        if out.len() >= MAX_MISSING_ALT_IMAGES {
            break;
        }
        if let Some(child_el) = ElementRef::wrap(child) {
            walk_chrome_missing_alt_images(child_el, ctx, now_landmark, now_inside_main, out);
        }
    }
}

fn extract_missing_alt_image(
    el: ElementRef<'_>,
    page_urls: PageUrls<'_>,
    section_heading: Option<String>,
    in_chrome: bool,
) -> Option<MissingAltImage> {
    let alt = el.value().attr("alt").map(str::trim).unwrap_or("");
    if !alt.is_empty() {
        return None;
    }
    let raw_src = el
        .value()
        .attr("src")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            el.value()
                .attr("data-src")
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| el.value().attr("srcset").and_then(first_srcset_url));
    let src = match raw_src {
        Some(raw) => format_image_src(raw, page_urls),
        None => "(no src)".to_owned(),
    };
    let width = parse_img_dimension(el, "width");
    let height = parse_img_dimension(el, "height");
    Some(MissingAltImage {
        src,
        section_heading,
        in_chrome,
        width,
        height,
    })
}

fn first_srcset_url(srcset: &str) -> Option<&str> {
    let trimmed = srcset.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
    {
        return trimmed.split_whitespace().next().filter(|s| !s.is_empty());
    }
    trimmed
        .split(',')
        .map(str::trim)
        .find(|entry| !entry.is_empty())
        .and_then(|entry| entry.split_whitespace().next())
        .filter(|s| !s.is_empty())
}

fn format_image_src(raw: &str, page_urls: PageUrls<'_>) -> String {
    let PageUrls { final_url, base_url } = page_urls;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "(no src)".to_owned();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("data:") {
        if trimmed.len() <= 48 && !lower.contains("base64,") {
            return trimmed.to_owned();
        }
        let after_scheme = &trimmed[5..];
        let mime = after_scheme
            .split([';', ','])
            .next()
            .map(str::trim)
            .filter(|m| !m.is_empty() && m.len() <= 32);
        return match mime {
            Some(m) => format!("data:{m}... (inline)"),
            None => "data:image/... (inline)".to_owned(),
        };
    }
    if let Ok(resolved) = base_url.join(trimmed) {
        if resolved.origin() == final_url.origin() {
            let mut short = resolved.path().to_owned();
            if let Some(q) = resolved.query() {
                short.push('?');
                short.push_str(q);
            }
            return truncate_preview(&short, MAX_IMAGE_SRC_CHARS);
        }
        // `<base href>` moved a relative path to another host. The raw path alone would mislead.
        let is_relative = !trimmed.starts_with("//") && Url::parse(trimmed).is_err();
        if is_relative {
            return truncate_preview(resolved.as_str(), MAX_IMAGE_SRC_CHARS);
        }
    }
    truncate_preview(trimmed, MAX_IMAGE_SRC_CHARS)
}

fn parse_img_dimension(el: ElementRef<'_>, attr_name: &str) -> Option<u32> {
    el.value().attr(attr_name).and_then(|s| {
        let trimmed = s.trim();
        let stripped = trimmed
            .strip_suffix("px")
            .or_else(|| trimmed.strip_suffix("PX"))
            .unwrap_or(trimmed)
            .trim();
        stripped.parse::<u32>().ok()
    })
}

struct SectionBuilder {
    order: usize,
    level: u8,
    parent_order: Option<usize>,
    heading_text: String,
    is_question_heading: bool,
    raw_body_text: String,
    pending_block_chunk: String,
    first_p_words: Option<u32>,
    first_block_words: Option<u32>,
    elements: SectionElements,
    links: Vec<SectionLink>,
    internal_link_count: usize,
    external_link_count: usize,
}

impl SectionBuilder {
    fn new_intro() -> Self {
        Self {
            order: 0,
            level: 0,
            parent_order: None,
            heading_text: INTRO_HEADING_TEXT.to_owned(),
            is_question_heading: false,
            raw_body_text: String::new(),
            pending_block_chunk: String::new(),
            first_p_words: None,
            first_block_words: None,
            elements: SectionElements::default(),
            links: Vec::new(),
            internal_link_count: 0,
            external_link_count: 0,
        }
    }

    fn new_heading(order: usize, level: u8, parent_order: Option<usize>, heading_text: String) -> Self {
        let question = is_question_heading(&heading_text);
        Self {
            order,
            level,
            parent_order,
            heading_text,
            is_question_heading: question,
            raw_body_text: String::new(),
            pending_block_chunk: String::new(),
            first_p_words: None,
            first_block_words: None,
            elements: SectionElements::default(),
            links: Vec::new(),
            internal_link_count: 0,
            external_link_count: 0,
        }
    }

    fn push_text(&mut self, text: &str) {
        self.raw_body_text.push_str(text);
        if self.first_block_words.is_none() {
            self.pending_block_chunk.push_str(text);
        }
    }

    fn push_block_boundary(&mut self) {
        if !self.raw_body_text.is_empty() && !self.raw_body_text.ends_with(char::is_whitespace) {
            self.raw_body_text.push(' ');
        }
        self.flush_pending_block_chunk();
    }

    fn flush_pending_block_chunk(&mut self) {
        if self.first_block_words.is_some() || self.pending_block_chunk.is_empty() {
            return;
        }
        let words = self.pending_block_chunk.split_whitespace().count() as u32;
        self.pending_block_chunk.clear();
        if words > 0 {
            self.first_block_words = Some(words);
        }
    }

    fn finalize(mut self) -> ContentSection {
        self.flush_pending_block_chunk();
        let full_clean_body = clean_text(&self.raw_body_text);
        let word_count = full_clean_body.split_whitespace().count() as u32;
        let estimated_tokens = if word_count > 0 {
            ((word_count as f32) * 1.33).ceil() as u32
        } else {
            0
        };
        let lead_paragraph_words = self
            .first_p_words
            .or(self.first_block_words)
            .unwrap_or(0);
        let preview_text = truncate_preview(&full_clean_body, MAX_PREVIEW_CHARS);
        let chunk_fitness = classify_chunk_fitness(word_count);
        let section_sha256 =
            compute_section_sha256(self.level, &self.heading_text, &full_clean_body);

        ContentSection {
            order: self.order,
            level: self.level,
            parent_order: self.parent_order,
            heading_text: self.heading_text,
            is_question_heading: self.is_question_heading,
            word_count,
            estimated_tokens,
            lead_paragraph_words,
            preview_text,
            elements: self.elements,
            links: self.links,
            internal_link_count: self.internal_link_count,
            external_link_count: self.external_link_count,
            section_sha256,
            chunk_fitness,
        }
    }
}

struct SectionWalker<'a> {
    main_root: ElementRef<'a>,
    page_urls: PageUrls<'a>,
    include_subdomains: bool,
    sections: Vec<SectionBuilder>,
    heading_stack: Vec<(u8, usize)>,
    headings_count: HeadingCountBreakdown,
    missing_alt_images: Vec<MissingAltImage>,
    next_heading_order: usize,
    in_pre_depth: usize,
}

impl<'a> SectionWalker<'a> {
    fn current_mut(&mut self) -> &mut SectionBuilder {
        self.sections
            .last_mut()
            .expect("intro section always present")
    }

    fn walk_children(&mut self, parent: ElementRef<'a>) {
        for child in parent.children() {
            match child.value() {
                Node::Text(text) => {
                    self.current_mut().push_text(text);
                }
                Node::Element(_) => {
                    if let Some(child_el) = ElementRef::wrap(child) {
                        self.walk_element(child_el);
                    }
                }
                _ => {}
            }
        }
    }

    fn walk_element(&mut self, el: ElementRef<'a>) {
        if is_non_visible_element(el) {
            return;
        }
        if el.id() != self.main_root.id() && is_boilerplate_element(el) {
            return;
        }

        let tag = el.value().name();

        if let Some(level) = heading_level(tag) {
            let heading_text = collect_visible_text(el, true);
            if !heading_text.is_empty() {
                self.current_mut().push_block_boundary();
                let order = self.next_heading_order;
                self.next_heading_order += 1;

                while self
                    .heading_stack
                    .last()
                    .is_some_and(|&(top_level, _)| top_level >= level)
                {
                    self.heading_stack.pop();
                }
                let parent_order = self.heading_stack.last().map(|&(_, parent_ord)| parent_ord);
                self.heading_stack.push((level, order));

                record_heading_count(&mut self.headings_count, level);
                self.sections
                    .push(SectionBuilder::new_heading(order, level, parent_order, heading_text));
            }
            return;
        }

        let is_block = is_block_boundary_tag(tag);
        if is_block {
            self.current_mut().push_block_boundary();
        }

        match tag {
            "p" => {
                let sec = self.current_mut();
                sec.elements.paragraphs = sec.elements.paragraphs.saturating_add(1);
                if sec.first_p_words.is_none() {
                    let p_text = collect_visible_text(el, true);
                    let p_words = p_text.split_whitespace().count() as u32;
                    if p_words > 0 {
                        sec.first_p_words = Some(p_words);
                    }
                }
            }
            "ul" | "ol" => {
                let sec = self.current_mut();
                sec.elements.lists = sec.elements.lists.saturating_add(1);
            }
            "li" => {
                let sec = self.current_mut();
                sec.elements.list_items = sec.elements.list_items.saturating_add(1);
            }
            "table" => {
                let sec = self.current_mut();
                sec.elements.tables = sec.elements.tables.saturating_add(1);
            }
            "pre" => {
                let sec = self.current_mut();
                sec.elements.code_blocks = sec.elements.code_blocks.saturating_add(1);
                self.in_pre_depth += 1;
            }
            "code" => {
                if self.in_pre_depth == 0 {
                    let sec = self.current_mut();
                    sec.elements.code_blocks = sec.elements.code_blocks.saturating_add(1);
                }
            }
            "blockquote" => {
                let sec = self.current_mut();
                sec.elements.blockquotes = sec.elements.blockquotes.saturating_add(1);
            }
            "img" => {
                let (is_missing_alt, section_heading) = {
                    let sec = self.current_mut();
                    sec.elements.images = sec.elements.images.saturating_add(1);
                    let alt = el.value().attr("alt").map(str::trim).unwrap_or("");
                    if alt.is_empty() {
                        sec.elements.images_missing_alt =
                            sec.elements.images_missing_alt.saturating_add(1);
                        let heading = if sec.level >= 1 && !sec.heading_text.is_empty() {
                            Some(sec.heading_text.clone())
                        } else {
                            None
                        };
                        (true, heading)
                    } else {
                        (false, None)
                    }
                };
                if is_missing_alt
                    && self.missing_alt_images.len() < MAX_MISSING_ALT_IMAGES
                    && let Some(img) =
                        extract_missing_alt_image(el, self.page_urls, section_heading, false)
                {
                    self.missing_alt_images.push(img);
                }
            }
            "a" => {
                if let Some(link) =
                    extract_section_link(el, self.main_root, self.page_urls, self.include_subdomains)
                {
                    let sec = self.current_mut();
                    if link.is_internal {
                        sec.internal_link_count += 1;
                    } else {
                        sec.external_link_count += 1;
                    }
                    sec.links.push(link);
                }
            }
            _ => {}
        }

        self.walk_children(el);

        if tag == "pre" {
            self.in_pre_depth = self.in_pre_depth.saturating_sub(1);
        }
        if is_block {
            self.current_mut().push_block_boundary();
        }
    }
}

fn extract_sections(
    main_root: ElementRef<'_>,
    page_urls: PageUrls<'_>,
    include_subdomains: bool,
) -> (HeadingCountBreakdown, Vec<ContentSection>, Vec<MissingAltImage>) {
    let mut walker = SectionWalker {
        main_root,
        page_urls,
        include_subdomains,
        sections: vec![SectionBuilder::new_intro()],
        heading_stack: Vec::new(),
        headings_count: HeadingCountBreakdown::default(),
        missing_alt_images: Vec::new(),
        next_heading_order: 1,
        in_pre_depth: 0,
    };

    walker.walk_children(main_root);

    let mut finalized = Vec::with_capacity(walker.sections.len());
    for builder in walker.sections {
        let is_intro = builder.order == 0 && builder.level == 0;
        let section = builder.finalize();
        if is_intro && section.word_count < MIN_INTRO_WORDS {
            continue;
        }
        finalized.push(section);
    }

    (walker.headings_count, finalized, walker.missing_alt_images)
}

fn extract_section_link(
    anchor: ElementRef<'_>,
    main_root: ElementRef<'_>,
    page_urls: PageUrls<'_>,
    include_subdomains: bool,
) -> Option<SectionLink> {
    let raw_href = anchor.value().attr("href")?;
    let trimmed = raw_href.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let lower_href = trimmed.to_ascii_lowercase();
    if lower_href.starts_with("mailto:")
        || lower_href.starts_with("tel:")
        || lower_href.starts_with("javascript:")
    {
        return None;
    }

    let resolved = page_urls.base_url.join(trimmed).ok()?;
    let target_url = normalize_url(&resolved)?;
    let is_internal = is_in_host_scope(page_urls.final_url, &resolved, include_subdomains);
    let anchor_text = collect_visible_text(anchor, true);
    let rel = clean_text(anchor.value().attr("rel").unwrap_or_default());

    let mut nofollow = false;
    let mut sponsored = false;
    let mut ugc = false;
    for token in rel.split_whitespace() {
        if token.eq_ignore_ascii_case("nofollow") {
            nofollow = true;
        } else if token.eq_ignore_ascii_case("sponsored") {
            sponsored = true;
        } else if token.eq_ignore_ascii_case("ugc") {
            ugc = true;
        }
    }

    let new_tab = anchor
        .value()
        .attr("target")
        .is_some_and(|t| t.trim().eq_ignore_ascii_case("_blank"));

    let context_snippet = extract_context_snippet(anchor, &anchor_text, main_root);

    Some(SectionLink {
        target_url,
        anchor_text,
        context_snippet,
        rel,
        is_internal,
        nofollow,
        sponsored,
        ugc,
        new_tab,
    })
}

fn extract_context_snippet(
    anchor: ElementRef<'_>,
    anchor_text: &str,
    main_root: ElementRef<'_>,
) -> String {
    let mut cur = anchor.parent();
    while let Some(node) = cur {
        let Some(elem) = ElementRef::wrap(node) else {
            break;
        };
        if elem.id() == main_root.id() || is_boilerplate_element(elem) {
            break;
        }
        if matches!(
            elem.value().name(),
            "p" | "li" | "td" | "th" | "blockquote" | "dd" | "figcaption"
        ) {
            let block_text = collect_visible_text(elem, true);
            if !block_text.is_empty() {
                return center_snippet(&block_text, anchor_text, MAX_CONTEXT_SNIPPET_CHARS);
            }
        }
        cur = node.parent();
    }

    truncate_preview(anchor_text, MAX_CONTEXT_SNIPPET_CHARS)
}

fn center_snippet(block_text: &str, anchor_text: &str, max_chars: usize) -> String {
    let mut char_bytes: Vec<usize> = block_text.char_indices().map(|(idx, _)| idx).collect();
    char_bytes.push(block_text.len());
    let total_chars = char_bytes.len() - 1;

    if total_chars <= max_chars {
        return block_text.to_owned();
    }

    let (anchor_start, anchor_end, center) = if !anchor_text.is_empty()
        && let Some(byte_pos) = block_text.find(anchor_text)
    {
        let start = block_text[..byte_pos].chars().count();
        let len = anchor_text.chars().count();
        let end = (start + len).min(total_chars);
        (start, end, start + len / 2)
    } else {
        (0, 0, 0)
    };

    let half_est = max_chars / 2;
    let est_start = if center <= half_est {
        0
    } else if center + half_est >= total_chars {
        total_chars.saturating_sub(max_chars)
    } else {
        center - half_est
    };
    let est_end = (est_start + max_chars).min(total_chars);

    let need_prefix = est_start > 0;
    let need_suffix = est_end < total_chars;
    let ellipsis_cost = usize::from(need_prefix) * 3 + usize::from(need_suffix) * 3;
    let budget = max_chars.saturating_sub(ellipsis_cost);

    let (mut start, mut end) = if !need_prefix {
        (0, budget.min(total_chars))
    } else if !need_suffix {
        (total_chars.saturating_sub(budget), total_chars)
    } else {
        let half = budget / 2;
        let s = center.saturating_sub(half);
        let e = (s + budget).min(total_chars);
        (e.saturating_sub(budget), e)
    };

    if need_prefix {
        let window = &block_text[char_bytes[start]..char_bytes[end]];
        if let Some(space_rel) = window.find(char::is_whitespace) {
            let skip_chars = window[..space_rel].chars().count() + 1;
            let candidate_start = start + skip_chars;
            if skip_chars <= 20
                && candidate_start < end
                && (anchor_end == 0 || candidate_start <= anchor_start)
            {
                start = candidate_start;
            }
        }
    }

    if need_suffix {
        let window = &block_text[char_bytes[start]..char_bytes[end]];
        if let Some(space_rel) = window.rfind(char::is_whitespace) {
            let kept_chars = window[..space_rel].chars().count();
            let trim_chars = (end - start).saturating_sub(kept_chars);
            let candidate_end = start + kept_chars;
            if trim_chars <= 20
                && candidate_end > start
                && (anchor_end == 0 || candidate_end >= anchor_end)
            {
                end = candidate_end;
            }
        }
    }

    let core = block_text[char_bytes[start]..char_bytes[end]].trim();
    match (need_prefix, need_suffix) {
        (true, true) => format!("...{core}..."),
        (true, false) => format!("...{core}"),
        (false, true) => format!("{core}..."),
        (false, false) => core.to_owned(),
    }
}

fn collect_visible_text(root: ElementRef<'_>, exclude_boilerplate: bool) -> String {
    let mut buf = String::new();
    collect_visible_text_rec(root, root, exclude_boilerplate, &mut buf);
    clean_text(&buf)
}

fn collect_visible_text_rec(
    el: ElementRef<'_>,
    root: ElementRef<'_>,
    exclude_boilerplate: bool,
    buf: &mut String,
) {
    if is_non_visible_element(el) {
        return;
    }
    if exclude_boilerplate && el.id() != root.id() && is_boilerplate_element(el) {
        return;
    }

    let is_block = is_block_boundary_tag(el.value().name());
    if is_block && !buf.is_empty() && !buf.ends_with(char::is_whitespace) {
        buf.push(' ');
    }

    for child in el.children() {
        match child.value() {
            Node::Text(text) => buf.push_str(text),
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    collect_visible_text_rec(child_el, root, exclude_boilerplate, buf);
                }
            }
            _ => {}
        }
    }

    if is_block && !buf.is_empty() && !buf.ends_with(char::is_whitespace) {
        buf.push(' ');
    }
}

fn is_non_visible_element(el: ElementRef<'_>) -> bool {
    let tag = el.value().name();
    if matches!(tag, "script" | "style" | "noscript" | "template" | "svg") {
        return true;
    }
    if el.value().attr("hidden").is_some() {
        return true;
    }
    el.value()
        .attr("aria-hidden")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
}

fn boilerplate_landmark_name(el: ElementRef<'_>) -> Option<&'static str> {
    match el.value().name() {
        "nav" => return Some("nav"),
        "header" => return Some("header"),
        "footer" => return Some("footer"),
        "aside" => return Some("aside"),
        _ => {}
    }

    if let Some(role) = el.value().attr("role") {
        for token in role.split_whitespace() {
            if token.eq_ignore_ascii_case("navigation") {
                return Some("nav");
            }
            if token.eq_ignore_ascii_case("banner") {
                return Some("header");
            }
            if token.eq_ignore_ascii_case("contentinfo") {
                return Some("footer");
            }
            if token.eq_ignore_ascii_case("complementary") {
                return Some("aside");
            }
        }
    }

    None
}

fn is_boilerplate_element(el: ElementRef<'_>) -> bool {
    boilerplate_landmark_name(el).is_some()
}

fn has_role(el: ElementRef<'_>, expected: &str) -> bool {
    el.value().attr("role").is_some_and(|role| {
        role.split_whitespace()
            .any(|token| token.eq_ignore_ascii_case(expected))
    })
}

fn heading_level(tag: &str) -> Option<u8> {
    match tag {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(3),
        "h4" => Some(4),
        "h5" => Some(5),
        "h6" => Some(6),
        _ => None,
    }
}

fn record_heading_count(counts: &mut HeadingCountBreakdown, level: u8) {
    counts.total = counts.total.saturating_add(1);
    match level {
        1 => counts.h1 = counts.h1.saturating_add(1),
        2 => counts.h2 = counts.h2.saturating_add(1),
        3 => counts.h3 = counts.h3.saturating_add(1),
        4 => counts.h4 = counts.h4.saturating_add(1),
        5 => counts.h5 = counts.h5.saturating_add(1),
        6 => counts.h6 = counts.h6.saturating_add(1),
        _ => {}
    }
}

fn is_block_boundary_tag(tag: &str) -> bool {
    matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "br"
            | "button"
            | "caption"
            | "dd"
            | "details"
            | "dialog"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hgroup"
            | "hr"
            | "label"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "option"
            | "p"
            | "pre"
            | "section"
            | "select"
            | "summary"
            | "table"
            | "tbody"
            | "td"
            | "textarea"
            | "tfoot"
            | "th"
            | "thead"
            | "tr"
            | "ul"
    )
}

fn is_question_heading(heading_text: &str) -> bool {
    let trimmed = heading_text.trim();
    if trimmed.ends_with('?') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    const QUESTION_PREFIXES: &[&str] = &[
        "how ", "what ", "why ", "when ", "where ", "which ", "who ", "can ", "does ", "do ",
        "is ", "are ", "should ",
    ];
    QUESTION_PREFIXES.iter().any(|p| lower.starts_with(p))
}

fn classify_chunk_fitness(word_count: u32) -> ChunkFitness {
    match word_count {
        0 => ChunkFitness::Empty,
        1..=119 => ChunkFitness::Compact,
        120..=280 => ChunkFitness::Ideal,
        _ => ChunkFitness::Dense,
    }
}

fn compute_section_sha256(level: u8, heading_text: &str, full_clean_body: &str) -> String {
    let normalized_heading_lowercase = clean_text(heading_text).to_lowercase();
    let payload = format!("h{level}:{normalized_heading_lowercase}\n{full_clean_body}");
    let mut hasher = Sha256::new();
    hasher.update(payload.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn clean_text(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let budget = max_chars.saturating_sub(3);
    let cutoff_byte = text
        .char_indices()
        .nth(budget)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    let mut slice = &text[..cutoff_byte];
    if let Some(last_space) = slice.rfind(char::is_whitespace)
        && slice[last_space..].chars().count() <= 40
        && last_space > 0
    {
        slice = &slice[..last_space];
    }
    format!("{}...", slice.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_url(raw: &str) -> Url {
        Url::parse(raw).expect("valid test url")
    }

    fn repeat_words(word: &str, count: usize) -> String {
        std::iter::repeat_n(word, count)
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn main_vs_chrome_word_split_and_chrome_headings_detection() {
        let html = r#"<!doctype html>
        <html>
          <head><title>Trail Shoe Guide</title></head>
          <body>
            <header>
              <h1>Site Brand Header</h1>
              <nav>
                <h2>Primary Navigation</h2>
                <a href="/shop">Shop</a>
                <a href="/blog">Blog</a>
                <a href="/about">About</a>
              </nav>
            </header>
            <div class="promo-strip">
              <h4>Flash Sale Banner</h4>
              <p>Free shipping today.</p>
            </div>
            <main>
              <h1>Waterproof Trail Runner Review</h1>
              <p>Built for wet alpine singletrack with reliable grip, breathable protection, durable lugs, responsive foam cushioning, and steady heel lockdown across long mountain miles.</p>
              <aside>
                <h3>Related Gear Sidebar</h3>
                <p>Check out socks and gaiters here.</p>
              </aside>
              <script>const ignoredScriptWords = "should never be counted at all";</script>
              <style>.hidden { display: none; }</style>
              <template><p>Template content must be ignored completely.</p></template>
              <svg><text>SVG labels must be ignored.</text></svg>
              <div hidden><p>Hidden attribute words must be ignored.</p></div>
              <div aria-hidden="true"><h2>Aria Hidden Heading</h2><p>Aria hidden text ignored.</p></div>
            </main>
            <footer>
              <h3>Subscribe to Newsletter</h3>
              <p>Copyright 2026 Trail Co.</p>
            </footer>
          </body>
        </html>"#;

        let url = test_url("https://example.test/reviews/trail-runner");
        let report = extract_dom_content(html, &url, false);

        assert_eq!(report.url, "https://example.test/reviews/trail-runner");
        assert!(report.has_source_html);
        assert_eq!(report.boundary_kind, ContentBoundaryKind::MainLandmark);

        // Main visible non-boilerplate words: 4 heading words + 23 body words = 27 words.
        assert_eq!(report.body_words, 27);
        assert!(report.total_words > report.body_words);
        assert_eq!(
            report.chrome_words,
            report.total_words.saturating_sub(report.body_words)
        );
        let expected_ratio = ((report.body_words as f32 / report.total_words as f32) * 100.0)
            .round() as u8;
        assert_eq!(report.signal_ratio_pct, expected_ratio);

        // Only the editorial H1 inside <main> (excluding nested <aside> and aria-hidden) counts.
        assert_eq!(report.headings_count.total, 1);
        assert_eq!(report.headings_count.h1, 1);
        assert_eq!(report.sections.len(), 1);
        assert_eq!(report.sections[0].heading_text, "Waterproof Trail Runner Review");
        assert_eq!(report.sections[0].word_count, 23);
        assert!(!report.sections[0].preview_text.contains("ignored"));
        assert!(!report.sections[0].preview_text.contains("socks"));

        // Chrome headings must capture header, nav, outside-main, nested aside, and footer headings,
        // while excluding aria-hidden headings.
        assert_eq!(
            report.chrome_headings,
            vec![
                ChromeHeading {
                    tag: "h1".into(),
                    text: "Site Brand Header".into(),
                    landmark: "header".into(),
                },
                ChromeHeading {
                    tag: "h2".into(),
                    text: "Primary Navigation".into(),
                    landmark: "nav".into(),
                },
                ChromeHeading {
                    tag: "h4".into(),
                    text: "Flash Sale Banner".into(),
                    landmark: "outside-main".into(),
                },
                ChromeHeading {
                    tag: "h3".into(),
                    text: "Related Gear Sidebar".into(),
                    landmark: "aside".into(),
                },
                ChromeHeading {
                    tag: "h3".into(),
                    text: "Subscribe to Newsletter".into(),
                    landmark: "footer".into(),
                },
            ]
        );
    }

    #[test]
    fn nested_heading_hierarchy_duplicate_h4s_and_intro_section() {
        let html = r#"<!doctype html>
        <html>
          <body>
            <main>
              <p>This opening lead paragraph appears before the first heading and contains more than ten words to trigger the intro section.</p>
              <h1>Complete Buying Guide</h1>
              <p>Overview text under the primary heading.</p>
              <div class="group">
                <h2>How Does Cushioning Work?</h2>
                <p>Midsole foam compresses on impact and rebounds smoothly.</p>
                <h3>What foam compounds last longest</h3>
                <p>Supercritical Pebax and nitrogen-infused EVA keep bounce past 500km.</p>
              </div>
              <h2>Technical Specifications</h2>
              <p>Weight and geometry measurements from our lab bench.</p>
              <h4>Details</h4>
              <p>First duplicate h4 body about heel stack height.</p>
              <h4>Details</h4>
              <p>Second duplicate h4 body about forefoot flexibility and rock plate.</p>
            </main>
          </body>
        </html>"#;

        let url = test_url("https://example.test/guide");
        let report = extract_dom_content(html, &url, false);

        assert_eq!(report.boundary_kind, ContentBoundaryKind::MainLandmark);
        assert_eq!(report.headings_count.total, 6);
        assert_eq!(report.headings_count.h1, 1);
        assert_eq!(report.headings_count.h2, 2);
        assert_eq!(report.headings_count.h3, 1);
        assert_eq!(report.headings_count.h4, 2);
        assert_eq!(report.sections.len(), 7);

        // Intro section (order 0, level 0)
        let intro = &report.sections[0];
        assert_eq!(intro.order, 0);
        assert_eq!(intro.level, 0);
        assert_eq!(intro.parent_order, None);
        assert_eq!(intro.heading_text, "Introduction (before first heading)");
        assert!(!intro.is_question_heading);
        assert!(intro.word_count >= 10);

        // H1 -> order 1, parent None
        assert_eq!(report.sections[1].order, 1);
        assert_eq!(report.sections[1].level, 1);
        assert_eq!(report.sections[1].parent_order, None);
        assert!(!report.sections[1].is_question_heading);

        // H2 -> order 2, parent Some(1), question via '?' and "how "
        assert_eq!(report.sections[2].order, 2);
        assert_eq!(report.sections[2].level, 2);
        assert_eq!(report.sections[2].parent_order, Some(1));
        assert!(report.sections[2].is_question_heading);

        // H3 -> order 3, parent Some(2), question via "what " without '?'
        assert_eq!(report.sections[3].order, 3);
        assert_eq!(report.sections[3].level, 3);
        assert_eq!(report.sections[3].parent_order, Some(2));
        assert!(report.sections[3].is_question_heading);

        // Second H2 -> order 4, pops H3 & H2, parent Some(1)
        assert_eq!(report.sections[4].order, 4);
        assert_eq!(report.sections[4].level, 2);
        assert_eq!(report.sections[4].parent_order, Some(1));
        assert!(!report.sections[4].is_question_heading);

        // Duplicate identical H4 #1 -> order 5, parent Some(4)
        let dup1 = &report.sections[5];
        assert_eq!(dup1.order, 5);
        assert_eq!(dup1.level, 4);
        assert_eq!(dup1.parent_order, Some(4));
        assert_eq!(dup1.heading_text, "Details");
        assert_eq!(
            dup1.preview_text,
            "First duplicate h4 body about heel stack height."
        );

        // Duplicate identical H4 #2 -> order 6, parent Some(4)
        let dup2 = &report.sections[6];
        assert_eq!(dup2.order, 6);
        assert_eq!(dup2.level, 4);
        assert_eq!(dup2.parent_order, Some(4));
        assert_eq!(dup2.heading_text, "Details");
        assert_eq!(
            dup2.preview_text,
            "Second duplicate h4 body about forefoot flexibility and rock plate."
        );
        assert_ne!(dup1.section_sha256, dup2.section_sha256);
    }

    #[test]
    fn short_intro_under_ten_words_is_omitted() {
        let html = r#"<html><body><main>
            <p>Updated May 2026.</p>
            <h1>Short Intro Page</h1>
            <p>Enough editorial copy inside main to easily exceed the twenty word landmark threshold for deterministic selection in tests.</p>
        </main></body></html>"#;

        let report = extract_dom_content(html, &test_url("https://example.test/p"), false);
        assert_eq!(report.sections.len(), 1);
        assert_eq!(report.sections[0].order, 1);
        assert_eq!(report.sections[0].level, 1);
    }

    #[test]
    fn per_section_links_elements_fitness_and_preview_truncation() {
        let long_before = repeat_words("alpha", 18);
        let long_after = repeat_words("omega", 18);
        let ideal_body = repeat_words("passage", 150);
        let dense_body = repeat_words("verbose", 300);

        let html = format!(
            r##"<!doctype html>
            <html>
              <body>
                <main>
                  <h1>Empty Header Section</h1>
                  <h2>Links and Structured Elements</h2>
                  <p>{long_before} <a href="/guides/fit#sizing" rel="NoFollow">sizing guide</a> {long_after}</p>
                  <ul>
                    <li>Read <a href="https://docs.example.test/api" rel="ugc" target="_blank">subdomain docs</a> first.</li>
                    <li>Partner <a href="https://partner.other/deal" rel="sponsored nofollow" target="_BLANK">special deal</a> link.</li>
                    <li>Ignored links: <a href="">empty</a> <a href="#top">hash</a> <a href="mailto:hi@example.test">mail</a> <a href="tel:+1234">phone</a> <a href="javascript:void(0)">js</a>.</li>
                  </ul>
                  <table><tr><th>Model</th><td>v4</td></tr></table>
                  <pre><code>fn run() {{ println!("hi"); }}</code></pre>
                  <p>Run <code>cargo test</code> before merging.</p>
                  <blockquote>Field tested across three wet mountain races.</blockquote>
                  <img src="/a.png" alt="Outsole tread pattern">
                  <img src="/b.png" alt="   ">
                  <img src="/c.png">
                  <h2>Ideal Passage Section</h2>
                  <p>{ideal_body}</p>
                  <h2>Dense Passage Section</h2>
                  <div>{dense_body}</div>
                </main>
              </body>
            </html>"##
        );

        let url = test_url("https://www.example.test/products/shoe");
        let report = extract_dom_content(&html, &url, true);

        assert_eq!(report.sections.len(), 4);

        // Section 1: Empty heading section
        assert_eq!(report.sections[0].word_count, 0);
        assert_eq!(report.sections[0].estimated_tokens, 0);
        assert_eq!(report.sections[0].chunk_fitness, ChunkFitness::Empty);
        assert_eq!(report.sections[0].lead_paragraph_words, 0);

        // Section 2: Compact with links & structured elements
        let s2 = &report.sections[1];
        assert_eq!(s2.chunk_fitness, ChunkFitness::Compact);
        assert_eq!(s2.lead_paragraph_words, 38); // 18 + 2 ("sizing guide") + 18
        assert_eq!(
            s2.estimated_tokens,
            ((s2.word_count as f32) * 1.33).ceil() as u32
        );
        assert_eq!(
            s2.elements,
            SectionElements {
                paragraphs: 2,
                lists: 1,
                list_items: 3,
                tables: 1,
                code_blocks: 2, // 1 for <pre><code>, 1 for standalone <code>
                blockquotes: 1,
                images: 3,
                images_missing_alt: 2,
            }
        );

        assert_eq!(s2.links.len(), 3);
        assert_eq!(s2.internal_link_count, 2); // relative + docs.example.test (include_subdomains=true)
        assert_eq!(s2.external_link_count, 1);

        let l0 = &s2.links[0];
        assert_eq!(l0.target_url, "https://www.example.test/guides/fit");
        assert_eq!(l0.anchor_text, "sizing guide");
        assert!(l0.is_internal);
        assert!(l0.nofollow);
        assert!(!l0.sponsored);
        assert!(!l0.ugc);
        assert!(!l0.new_tab);
        assert!(l0.context_snippet.contains("sizing guide"));
        assert!(l0.context_snippet.chars().count() <= 120);
        assert!(l0.context_snippet.starts_with("..."));
        assert!(l0.context_snippet.ends_with("..."));

        let l1 = &s2.links[1];
        assert_eq!(l1.target_url, "https://docs.example.test/api");
        assert!(l1.is_internal);
        assert!(l1.ugc);
        assert!(l1.new_tab);
        assert_eq!(l1.context_snippet, "Read subdomain docs first.");

        let l2 = &s2.links[2];
        assert_eq!(l2.target_url, "https://partner.other/deal");
        assert!(!l2.is_internal);
        assert!(l2.nofollow);
        assert!(l2.sponsored);
        assert!(l2.new_tab);

        // Section 3: Ideal chunk (120..=280 words)
        let s3 = &report.sections[2];
        assert_eq!(s3.word_count, 150);
        assert_eq!(s3.chunk_fitness, ChunkFitness::Ideal);

        // Section 4: Dense chunk (> 280 words), preview truncated <= 1200 chars, lead fallback to block chunk
        let s4 = &report.sections[3];
        assert_eq!(s4.word_count, 300);
        assert_eq!(s4.lead_paragraph_words, 300);
        assert_eq!(s4.chunk_fitness, ChunkFitness::Dense);
        assert!(s4.preview_text.ends_with("..."));
        assert!(s4.preview_text.chars().count() <= 1200);
    }

    #[test]
    fn boundary_priority_and_density_fallback_without_main_or_article() {
        let content_words = repeat_words("editorial", 40);

        // 1. Density fallback when <main>, <article>, and [role="main"] are absent.
        let density_html = format!(
            r#"<html><body>
              <div class="app-shell">
                <header><nav><a href="/">Home</a> <a href="/docs">Docs</a></nav></header>
                <aside><h3>Sidebar</h3><p>Related links here.</p></aside>
                <div class="post-content">
                  <h1>Density Isolated Post</h1>
                  <p>{content_words}</p>
                </div>
                <footer><h3>Footer Links</h3><p>Legal copy.</p></footer>
              </div>
            </body></html>"#
        );
        let url = test_url("https://example.test/post");
        let report = extract_dom_content(&density_html, &url, false);
        assert_eq!(report.boundary_kind, ContentBoundaryKind::DensityFallback);
        assert_eq!(report.body_words, 43); // 3 heading words + 40 paragraph words
        assert_eq!(report.sections.len(), 1);
        assert_eq!(report.sections[0].heading_text, "Density Isolated Post");
        assert_eq!(report.chrome_headings.len(), 2);

        // 2. RoleMain beats DensityFallback.
        let role_main_html = format!(
            r#"<html><body>
              <nav>Home About</nav>
              <div role="main"><h1>Role Main Title</h1><p>{content_words}</p></div>
            </body></html>"#
        );
        let role_report = extract_dom_content(&role_main_html, &url, false);
        assert_eq!(role_report.boundary_kind, ContentBoundaryKind::RoleMain);

        // 3. ArticleLandmark beats RoleMain and picks the largest <article>.
        let small_article = repeat_words("short", 22);
        let article_html = format!(
            r#"<html><body>
              <article><h2>Small Card</h2><p>{small_article}</p></article>
              <article><h1>Primary Article</h1><p>{content_words}</p></article>
              <div role="main"><p>{content_words}</p></div>
            </body></html>"#
        );
        let article_report = extract_dom_content(&article_html, &url, false);
        assert_eq!(
            article_report.boundary_kind,
            ContentBoundaryKind::ArticleLandmark
        );
        assert_eq!(article_report.sections[0].heading_text, "Primary Article");

        // 4. Tiny <main> (< 20 words) is skipped in favor of <article> (>= 20 words).
        let tiny_main_html = format!(
            r#"<html><body>
              <main><p>Too tiny here.</p></main>
              <article><h1>Fallback Article</h1><p>{content_words}</p></article>
            </body></html>"#
        );
        let tiny_main_report = extract_dom_content(&tiny_main_html, &url, false);
        assert_eq!(
            tiny_main_report.boundary_kind,
            ContentBoundaryKind::ArticleLandmark
        );

        // 5. Plain body without boilerplate or smaller container falls back to BodyFallback.
        let plain_html = format!(
            r#"<html><body>
              <div class="only-box"><h1>Plain Page</h1><p>{content_words}</p></div>
            </body></html>"#
        );
        let plain_report = extract_dom_content(&plain_html, &url, false);
        assert_eq!(plain_report.boundary_kind, ContentBoundaryKind::BodyFallback);
    }

    #[test]
    fn section_sha256_is_deterministic_and_detects_real_edits() {
        let long_tail = repeat_words("details", 260);
        let url = test_url("https://example.test/changelog");

        let html_v1 = format!(
            r#"<html><body>
              <nav><a href="/v1">Nav v1</a></nav>
              <main>
                <h2>  Release   Notes  </h2>
                <p>First   paragraph with   extra   spaces. {long_tail} tail-a.</p>
              </main>
            </body></html>"#
        );

        // Same content, normalized whitespace differences, and different chrome outside <main>.
        let html_v1_reformatted = format!(
            r#"<html><body>
              <nav><a href="/v2">Different Nav v2 Links Here</a></nav>
              <main>
                <h2>Release Notes</h2>
                <p>First paragraph with extra spaces. {long_tail} tail-a.</p>
              </main>
              <footer><p>Extra footer text added.</p></footer>
            </body></html>"#
        );

        // Content edited past the 1200-char preview cutoff must still change section_sha256.
        let html_v2_tail_edit = format!(
            r#"<html><body>
              <main>
                <h2>Release Notes</h2>
                <p>First paragraph with extra spaces. {long_tail} tail-b.</p>
              </main>
            </body></html>"#
        );

        // Heading level change must also change section_sha256.
        let html_v3_level_edit = format!(
            r#"<html><body>
              <main>
                <h3>Release Notes</h3>
                <p>First paragraph with extra spaces. {long_tail} tail-a.</p>
              </main>
            </body></html>"#
        );

        let r1 = extract_dom_content(&html_v1, &url, false);
        let r1_reformatted = extract_dom_content(&html_v1_reformatted, &url, false);
        let r2 = extract_dom_content(&html_v2_tail_edit, &url, false);
        let r3 = extract_dom_content(&html_v3_level_edit, &url, false);

        assert_eq!(r1.sections[0].section_sha256.len(), 64);
        assert_eq!(
            r1.sections[0].section_sha256,
            r1_reformatted.sections[0].section_sha256,
            "whitespace normalization and chrome changes must not perturb section hash"
        );
        assert_eq!(
            r1.sections[0].preview_text, r2.sections[0].preview_text,
            "preview is truncated before the tail edit"
        );
        assert_ne!(
            r1.sections[0].section_sha256, r2.sections[0].section_sha256,
            "edit beyond 1200-char preview must still change section_sha256"
        );
        assert_ne!(
            r1.sections[0].section_sha256, r3.sections[0].section_sha256,
            "heading level change must change section_sha256"
        );
    }

    #[test]
    fn unicode_preview_and_context_snippet_never_split_multibyte_chars() {
        let emoji_words = repeat_words("cafe\u{00e9}\u{1f680}", 220);
        let anchor = "r\u{00e9}sum\u{00e9} link";
        let html = format!(
            r#"<html><body><main>
              <h1>Unicode Test</h1>
              <p>{emoji_words} <a href="/intl">{anchor}</a> {emoji_words}</p>
            </main></body></html>"#
        );
        let report = extract_dom_content(&html, &test_url("https://example.test/u"), false);
        assert_eq!(report.sections.len(), 1);
        assert!(report.sections[0].preview_text.chars().count() <= 1200);
        assert!(report.sections[0].preview_text.ends_with("..."));
        assert_eq!(report.sections[0].links.len(), 1);
        assert!(report.sections[0].links[0].context_snippet.chars().count() <= 120);
    }

    #[test]
    fn non_ascii_image_sources_do_not_panic() {
        // Byte 5 of `/geräte.jpg` is inside `ä`. The old slice `[..5]` panicked here.
        assert_eq!(first_srcset_url("/geräte.jpg 1x"), Some("/geräte.jpg"));
        assert_eq!(first_srcset_url("/ger"), Some("/ger"));
        assert_eq!(first_srcset_url("日本語.webp 2x, b.webp"), Some("日本語.webp"));
        assert_eq!(
            first_srcset_url("DATA:image/png;base64,AA== 1x"),
            Some("DATA:image/png;base64,AA==")
        );

        let html = r#"<html><body><header><img srcset="/größe.png 1x"></header>
            <main><h1>Geräte</h1>
              <img srcset="/geräte.jpg 1x">
              <img srcset="日本語.webp 1x, b.webp 2x">
              <img src="data:ä">
              <img data-src="/ü.jpg" width="ä5px">
            </main></body></html>"#;
        let report = extract_dom_content(html, &test_url("https://example.test/"), false);
        let sources: Vec<&str> = report
            .missing_alt_images
            .iter()
            .map(|img| img.src.as_str())
            .collect();
        assert_eq!(
            sources,
            vec![
                "/ger%C3%A4te.jpg",
                "/%E6%97%A5%E6%9C%AC%E8%AA%9E.webp",
                "data:ä",
                "/%C3%BC.jpg",
                "/gr%C3%B6%C3%9Fe.png",
            ]
        );
    }

    #[test]
    fn missing_alt_images_captures_body_chrome_inline_data_and_dimensions() {
        let long_b64 = "A".repeat(120);
        let filler = repeat_words("editorial", 25);
        let html = format!(
            r#"<!doctype html>
            <html>
              <body>
                <header>
                  <img src="https://example.test/assets/logo.svg" width="140px" height="32">
                  <img src="/assets/ok-logo.svg" alt="Company Logo">
                  <nav>
                    <img data-src="/icons/menu-toggle.png" alt="   " width="24" height="24">
                  </nav>
                </header>
                <main>
                  <img src="/images/pre-heading-banner.jpg" width="960" height="240">
                  <h1>Waterproof Specs</h1>
                  <p>{filler}</p>
                  <img src="https://cdn.other.test/hero.webp" alt="Valid alt description">
                  <img srcset="https://cdn.other.test/tread-1x.webp 1x, https://cdn.other.test/tread-2x.webp 2x" width="640" height="480">
                  <h2>Inline Icons</h2>
                  <p>Some inline art and missing sources.</p>
                  <img src="data:image/png;base64,{long_b64}" width="48" height="48">
                  <img alt="">
                  <aside>
                    <img src="/ads/promo-card.png" width="300" height="250">
                  </aside>
                </main>
                <footer>
                  <img src="/footer/badge.png">
                </footer>
              </body>
            </html>"#
        );

        let url = test_url("https://example.test/products/trail-shoe");
        let report = extract_dom_content(&html, &url, false);

        // 4 body missing-alt images + 4 chrome missing-alt images = 8 total.
        assert_eq!(report.missing_alt_images.len(), 8);

        // Body images appear first in DOM order.
        let b0 = &report.missing_alt_images[0];
        assert_eq!(b0.src, "/images/pre-heading-banner.jpg");
        assert_eq!(b0.section_heading, None);
        assert!(!b0.in_chrome);
        assert_eq!(b0.width, Some(960));
        assert_eq!(b0.height, Some(240));

        let b1 = &report.missing_alt_images[1];
        assert_eq!(b1.src, "https://cdn.other.test/tread-1x.webp");
        assert_eq!(b1.section_heading.as_deref(), Some("Waterproof Specs"));
        assert!(!b1.in_chrome);
        assert_eq!(b1.width, Some(640));
        assert_eq!(b1.height, Some(480));

        let b2 = &report.missing_alt_images[2];
        assert_eq!(b2.src, "data:image/png... (inline)");
        assert!(!b2.src.contains(&long_b64));
        assert_eq!(b2.section_heading.as_deref(), Some("Inline Icons"));
        assert!(!b2.in_chrome);
        assert_eq!(b2.width, Some(48));
        assert_eq!(b2.height, Some(48));

        let b3 = &report.missing_alt_images[3];
        assert_eq!(b3.src, "(no src)");
        assert_eq!(b3.section_heading.as_deref(), Some("Inline Icons"));
        assert!(!b3.in_chrome);
        assert_eq!(b3.width, None);
        assert_eq!(b3.height, None);

        // Chrome images record landmark tags and in_chrome = true.
        let c0 = &report.missing_alt_images[4];
        assert_eq!(c0.src, "/assets/logo.svg");
        assert_eq!(c0.section_heading.as_deref(), Some("<header>"));
        assert!(c0.in_chrome);
        assert_eq!(c0.width, Some(140));
        assert_eq!(c0.height, Some(32));

        let c1 = &report.missing_alt_images[5];
        assert_eq!(c1.src, "/icons/menu-toggle.png");
        assert_eq!(c1.section_heading.as_deref(), Some("<nav>"));
        assert!(c1.in_chrome);
        assert_eq!(c1.width, Some(24));
        assert_eq!(c1.height, Some(24));

        let c2 = &report.missing_alt_images[6];
        assert_eq!(c2.src, "/ads/promo-card.png");
        assert_eq!(c2.section_heading.as_deref(), Some("<aside>"));
        assert!(c2.in_chrome);
        assert_eq!(c2.width, Some(300));
        assert_eq!(c2.height, Some(250));

        let c3 = &report.missing_alt_images[7];
        assert_eq!(c3.src, "/footer/badge.png");
        assert_eq!(c3.section_heading.as_deref(), Some("<footer>"));
        assert!(c3.in_chrome);
        assert_eq!(c3.width, None);
        assert_eq!(c3.height, None);

        // Verify the 40-image cap holds when a page has many missing-alt images.
        let many_imgs: String = (0..55)
            .map(|i| format!(r#"<img src="/gallery/photo-{i}.jpg">"#))
            .collect();
        let capped_html = format!(
            r#"<html><body><main><h1>Gallery</h1><p>{filler}</p>{many_imgs}</main></body></html>"#
        );
        let capped = extract_dom_content(&capped_html, &url, false);
        assert_eq!(capped.missing_alt_images.len(), 40);

        // Backward-compatible deserialization when missing_alt_images is absent from JSON.
        let mut val = serde_json::to_value(&report).expect("serialize");
        val.as_object_mut()
            .expect("json object")
            .remove("missing_alt_images");
        let parsed: ContentAnalysis = serde_json::from_value(val).expect("backward-compat deserialize");
        assert!(parsed.missing_alt_images.is_empty());
    }
}
