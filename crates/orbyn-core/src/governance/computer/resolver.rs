//! Cheapest-first semantic `@"target"` grounding resolver for Computer Use.
//!
//! Resolution order:
//! 1. Native Accessibility / UIA tree (~5 ms, zero model cost) scoring role,
//!    label/title/value overlap, fuzzy token similarity, and visual ordinals.
//! 2. Pluggable async [`VisionGrounder`] fallback when the AX tree yields no
//!    confident match (defaults to [`NoopVisionGrounder`]).

use std::cmp::Ordering;
use std::sync::Arc;

use async_trait::async_trait;
use orbyn_computer::normalize::is_secure_role;
use orbyn_computer::{AxElement, AxTreeSnapshot, DesktopDriver, NormalizedRect, ObserveOptions};
use serde::{Deserialize, Serialize};

use super::LocalBackend;
use super::native::map_error;
use crate::error::{CoreError, Result};

/// Minimum AX confidence score required before accepting an AX match without vision fallback.
pub const MIN_AX_CONFIDENCE: f32 = 0.55;
const ORDINAL_SCORE_BAND: f32 = 0.15;
const VISION_FALLBACK_CONFIDENCE: f32 = 0.70;
const VISUAL_ROW_BUCKET: f64 = 12.0;

/// Ordinal selector extracted from phrases like `"second result"` or `"last tab"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ordinal {
    Index(usize),
    Last,
}

/// Canonical UI control role category parsed from a semantic target description.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetRole {
    Button,
    Field,
    Link,
    Tab,
    Menu,
    Checkbox,
    Item,
}

/// Structured representation of a parsed semantic target description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedTarget {
    pub raw: String,
    pub cleaned: String,
    pub ordinal: Option<Ordinal>,
    pub role: Option<TargetRole>,
    pub label_tokens: Vec<String>,
    pub raw_label_tokens: Vec<String>,
}

/// Which grounding tier resolved a semantic UI target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroundingSource {
    AxTree,
    VisionFallback,
}

/// Normalized `0..=1000` window target resolved from AX or vision grounding.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResolvedUiTarget {
    pub window_id: u64,
    pub snapshot_id: Option<String>,
    pub element_id: Option<String>,
    pub role: Option<String>,
    pub label: Option<String>,
    pub center_x: f64,
    pub center_y: f64,
    pub bounds: Option<NormalizedRect>,
    pub confidence: f32,
    pub source: GroundingSource,
}

/// Async vision grounding fallback invoked only when the AX tree yields no confident match.
#[async_trait]
pub trait VisionGrounder: Send + Sync {
    async fn ground(
        &self,
        frame_jpeg: &[u8],
        target: &str,
    ) -> std::result::Result<Option<(u16, u16)>, CoreError>;

    /// Returns `true` when this grounder never performs work, allowing callers to skip screenshot capture.
    fn is_noop(&self) -> bool {
        false
    }
}

/// Default no-op vision grounder returning `Ok(None)` without incurring model cost.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopVisionGrounder;

#[async_trait]
impl VisionGrounder for NoopVisionGrounder {
    async fn ground(
        &self,
        _frame_jpeg: &[u8],
        _target: &str,
    ) -> std::result::Result<Option<(u16, u16)>, CoreError> {
        Ok(None)
    }

    fn is_noop(&self) -> bool {
        true
    }
}

impl LocalBackend {
    /// Plugs in a vision grounding fallback used when the AX tree yields no confident match.
    pub fn with_vision_grounder(mut self, grounder: Arc<dyn VisionGrounder>) -> Self {
        self.vision_grounder = grounder;
        self
    }
}

fn strip_semantic_wrapper(raw: &str) -> &str {
    let trimmed = raw.trim();
    let without_at = trimmed.strip_prefix('@').unwrap_or(trimmed).trim();
    for quote in ['"', '\''] {
        if let Some(inner) = without_at
            .strip_prefix(quote)
            .and_then(|s| s.strip_suffix(quote))
        {
            return inner.trim();
        }
    }
    without_at
}

fn tokenize_alnum(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_ordinal(token: &str) -> Option<Ordinal> {
    match token {
        "first" | "1st" => Some(Ordinal::Index(0)),
        "second" | "2nd" => Some(Ordinal::Index(1)),
        "third" | "3rd" => Some(Ordinal::Index(2)),
        "fourth" | "4th" => Some(Ordinal::Index(3)),
        "fifth" | "5th" => Some(Ordinal::Index(4)),
        "sixth" | "6th" => Some(Ordinal::Index(5)),
        "seventh" | "7th" => Some(Ordinal::Index(6)),
        "eighth" | "8th" => Some(Ordinal::Index(7)),
        "ninth" | "9th" => Some(Ordinal::Index(8)),
        "tenth" | "10th" => Some(Ordinal::Index(9)),
        "last" => Some(Ordinal::Last),
        _ => None,
    }
}

fn parse_role_keyword(token: &str) -> Option<TargetRole> {
    match token {
        "button" | "btn" => Some(TargetRole::Button),
        "field" | "box" | "input" | "textbox" | "textarea" | "textfield" | "searchbox" => {
            Some(TargetRole::Field)
        }
        "link" | "hyperlink" => Some(TargetRole::Link),
        "tab" => Some(TargetRole::Tab),
        "menu" | "menuitem" | "dropdown" | "popup" => Some(TargetRole::Menu),
        "checkbox" | "check" | "toggle" | "switch" | "radio" => Some(TargetRole::Checkbox),
        "result" | "item" | "row" | "option" => Some(TargetRole::Item),
        _ => None,
    }
}

/// Parses a semantic target description such as `@"Search button"`, `"second result"`,
/// `"email field"`, or `"Settings tab"`.
pub fn parse_semantic_target(raw: &str) -> Option<ParsedTarget> {
    let cleaned = strip_semantic_wrapper(raw);
    if cleaned.is_empty() {
        return None;
    }
    let tokens = tokenize_alnum(cleaned);
    if tokens.is_empty() {
        return None;
    }

    let mut ordinal = None;
    let mut role = None;
    let mut raw_label_tokens = Vec::new();
    let mut label_tokens = Vec::new();

    for (idx, token) in tokens.iter().enumerate() {
        if matches!(token.as_str(), "the" | "a" | "an") && idx == 0 && tokens.len() > 1 {
            continue;
        }
        if ordinal.is_none()
            && let Some(ord) = parse_ordinal(token)
        {
            ordinal = Some(ord);
            continue;
        }
        raw_label_tokens.push(token.clone());
        if let Some(parsed_role) = parse_role_keyword(token) {
            role = Some(parsed_role);
        } else {
            label_tokens.push(token.clone());
        }
    }

    Some(ParsedTarget {
        raw: raw.to_owned(),
        cleaned: cleaned.to_owned(),
        ordinal,
        role,
        label_tokens,
        raw_label_tokens,
    })
}

fn is_secure_element(el: &AxElement) -> bool {
    el.is_secure || is_secure_role(&el.role) || el.subrole.as_deref().is_some_and(is_secure_role)
}

fn is_visible_bounds(b: NormalizedRect) -> bool {
    b.x.is_finite()
        && b.y.is_finite()
        && b.width.is_finite()
        && b.height.is_finite()
        && b.width > 0.0
        && b.height > 0.0
        && (b.x + b.width).min(1000.0) > b.x.max(0.0)
        && (b.y + b.height).min(1000.0) > b.y.max(0.0)
}

const BUTTON_ROLES: &str = "axbutton button axpopupbutton axmenubutton splitbutton";
const FIELD_ROLES: &str = "axtextfield axtextarea axsearchfield axcombobox edit document combobox textfield textarea searchfield input";
const LINK_ROLES: &str = "axlink hyperlink link";
const TAB_ROLES: &str = "axtab tabitem tab";
const MENU_ROLES: &str = "axmenu axmenuitem axmenubaritem axpopupbutton menu menuitem";
const CHECKBOX_ROLES: &str = "axcheckbox checkbox axradiobutton radiobutton axswitch switch";
const ITEM_ROLES: &str = "axlink hyperlink axrow axcell axmenuitem axbutton button menuitem listitem dataitem treeitem axgroup";

fn has_role(roles: &str, role: &str) -> bool {
    roles.split(' ').any(|entry| entry == role)
}

fn role_matches(el: &AxElement, target_role: TargetRole) -> bool {
    let role = el.role.to_ascii_lowercase();
    let r = role.as_str();
    let subrole = el
        .subrole
        .as_deref()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match target_role {
        TargetRole::Button => has_role(BUTTON_ROLES, r),
        TargetRole::Field => has_role(FIELD_ROLES, r) || subrole == "axsearchfield",
        TargetRole::Link => has_role(LINK_ROLES, r),
        TargetRole::Tab => {
            has_role(TAB_ROLES, r) || (r == "axradiobutton" && subrole == "axtabbutton")
        }
        TargetRole::Menu => has_role(MENU_ROLES, r),
        TargetRole::Checkbox => has_role(CHECKBOX_ROLES, r),
        TargetRole::Item => has_role(ITEM_ROLES, r),
    }
}

fn is_interactive(el: &AxElement) -> bool {
    const ROLES: &[TargetRole] = &[
        TargetRole::Button,
        TargetRole::Field,
        TargetRole::Link,
        TargetRole::Tab,
        TargetRole::Menu,
        TargetRole::Checkbox,
    ];
    !el.actions.is_empty() || ROLES.iter().any(|&role| role_matches(el, role))
}

fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    if a_chars.is_empty() {
        return b_chars.len();
    }
    if b_chars.is_empty() {
        return a_chars.len();
    }
    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0; b_chars.len() + 1];
    for (i, &ca) in a_chars.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b_chars.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_chars.len()]
}

fn token_similarity(query: &str, candidate: &str) -> f32 {
    if query == candidate {
        return 1.0;
    }
    if query.len() >= 3
        && candidate.len() >= 3
        && (candidate.starts_with(query) || query.starts_with(candidate))
    {
        return 0.85;
    }
    if query.len() >= 4
        && candidate.len() >= 4
        && (candidate.contains(query) || query.contains(candidate))
    {
        return 0.72;
    }
    let max_len = query.len().max(candidate.len());
    let min_len = query.len().min(candidate.len());
    if max_len >= 4 && min_len >= 3 {
        let dist = levenshtein_distance(query, candidate);
        let max_dist = if max_len >= 7 { 2 } else { 1 };
        if dist <= max_dist {
            return (1.0 - (dist as f32 / max_len as f32)).max(0.65);
        }
    }
    0.0
}

fn score_text_against_tokens(field: &str, query_tokens: &[String]) -> f32 {
    let field_tokens = tokenize_alnum(field);
    if field_tokens.is_empty() || query_tokens.is_empty() {
        return 0.0;
    }
    let field_joined = field_tokens.join(" ");
    let query_joined = query_tokens.join(" ");
    if field_joined == query_joined {
        return 1.0;
    }
    if query_joined.len() >= 3 && field_joined.len() >= 3 {
        if field_joined.starts_with(&query_joined) {
            return 0.90;
        }
        if field_joined.contains(&query_joined) {
            return 0.82;
        }
    }
    let total: f32 = query_tokens
        .iter()
        .map(|qt| {
            field_tokens
                .iter()
                .map(|ft| token_similarity(qt, ft))
                .fold(0.0f32, f32::max)
        })
        .sum();
    let recall = total / query_tokens.len() as f32;
    if recall < 0.5 {
        return 0.0;
    }
    let precision = (query_tokens.len() as f32 / field_tokens.len().max(1) as f32).min(1.0);
    (recall * 0.75 + precision * 0.15).min(0.85)
}

fn element_text_score(el: &AxElement, query_tokens: &[String]) -> f32 {
    let mut best = 0.0f32;
    if let Some(ref title) = el.title {
        best = best.max(score_text_against_tokens(title, query_tokens));
    }
    if let Some(ref label) = el.label {
        best = best.max(score_text_against_tokens(label, query_tokens));
    }
    if !is_secure_element(el)
        && let Some(ref value) = el.value
    {
        best = best.max(score_text_against_tokens(value, query_tokens) * 0.92);
    }
    best
}

struct ScoredCandidate<'a> {
    element: &'a AxElement,
    center_x: f64,
    center_y: f64,
    bounds: NormalizedRect,
    score: f32,
}

fn visual_order(a: &ScoredCandidate<'_>, b: &ScoredCandidate<'_>) -> Ordering {
    let row_a = (a.center_y / VISUAL_ROW_BUCKET).round() as i64;
    let row_b = (b.center_y / VISUAL_ROW_BUCKET).round() as i64;
    row_a
        .cmp(&row_b)
        .then_with(|| {
            a.center_x
                .partial_cmp(&b.center_x)
                .unwrap_or(Ordering::Equal)
        })
        .then_with(|| a.element.depth.cmp(&b.element.depth))
}

fn collect_candidates<'a>(
    elements: &'a [AxElement],
    query_tokens: &[String],
    role_hint: Option<TargetRole>,
) -> Vec<ScoredCandidate<'a>> {
    let mut out = Vec::new();
    for el in elements {
        if !el.enabled || is_secure_element(el) {
            continue;
        }
        let Some(bounds) = el.bounds.filter(|&b| is_visible_bounds(b)) else {
            continue;
        };
        let score = if query_tokens.is_empty() {
            match role_hint {
                Some(role) if role_matches(el, role) => 0.75,
                _ => 0.0,
            }
        } else {
            let text_score = element_text_score(el, query_tokens);
            if text_score <= 0.0 {
                0.0
            } else {
                let adj = match role_hint {
                    Some(role) if role_matches(el, role) => 0.22,
                    Some(_) => -0.25,
                    None if is_interactive(el) => 0.05,
                    None => 0.0,
                };
                (text_score + adj).clamp(0.0, 1.0)
            }
        };
        if score >= MIN_AX_CONFIDENCE {
            out.push(ScoredCandidate {
                element: el,
                center_x: (bounds.x + bounds.width * 0.5).clamp(0.0, 1000.0),
                center_y: (bounds.y + bounds.height * 0.5).clamp(0.0, 1000.0),
                bounds,
                score,
            });
        }
    }
    out
}

fn to_resolved_target(
    snapshot: &AxTreeSnapshot,
    candidate: &ScoredCandidate<'_>,
) -> ResolvedUiTarget {
    let el = candidate.element;
    let label = el
        .title
        .clone()
        .or_else(|| el.label.clone())
        .or_else(|| (!is_secure_element(el)).then(|| el.value.clone()).flatten());
    ResolvedUiTarget {
        window_id: snapshot.window_id,
        snapshot_id: Some(snapshot.snapshot_id.clone()),
        element_id: Some(el.element_id.clone()),
        role: Some(el.role.clone()),
        label,
        center_x: candidate.center_x,
        center_y: candidate.center_y,
        bounds: Some(candidate.bounds),
        confidence: candidate.score,
        source: GroundingSource::AxTree,
    }
}

/// Step 1 (AX / UIA tree, ~5 ms, zero model cost): resolves a semantic target against an AX snapshot.
pub fn resolve_in_ax_tree(snapshot: &AxTreeSnapshot, target: &str) -> Option<ResolvedUiTarget> {
    let parsed = parse_semantic_target(target)?;
    let mut candidates = if parsed.label_tokens.is_empty() && parsed.role == Some(TargetRole::Item)
    {
        let literal = collect_candidates(&snapshot.elements, &parsed.raw_label_tokens, None);
        if !literal.is_empty() {
            literal
        } else {
            collect_candidates(&snapshot.elements, &[], parsed.role)
        }
    } else {
        collect_candidates(&snapshot.elements, &parsed.label_tokens, parsed.role)
    };
    if candidates.is_empty() {
        return None;
    }
    match parsed.ordinal {
        None => {
            candidates.sort_by(|a, b| {
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(Ordering::Equal)
                    .then_with(|| visual_order(a, b))
            });
            candidates
                .first()
                .map(|hit| to_resolved_target(snapshot, hit))
        }
        Some(ordinal) => {
            let best_score = candidates.iter().map(|c| c.score).fold(0.0f32, f32::max);
            let min_keep = (best_score - ORDINAL_SCORE_BAND).max(MIN_AX_CONFIDENCE);
            candidates.retain(|c| c.score >= min_keep);
            candidates.sort_by(visual_order);
            let picked = match ordinal {
                Ordinal::Index(idx) => candidates.get(idx),
                Ordinal::Last => candidates.last(),
            }?;
            Some(to_resolved_target(snapshot, picked))
        }
    }
}

/// Resolves a semantic target in `window_id`, trying the zero-cost AX tree first and
/// falling back to `vision` only when AX yields no confident match.
pub async fn resolve_target_in_window(
    driver: &dyn DesktopDriver,
    vision: &dyn VisionGrounder,
    window_id: u64,
    target: &str,
) -> Result<Option<ResolvedUiTarget>> {
    let cleaned = strip_semantic_wrapper(target);
    if cleaned.is_empty() {
        return Err(CoreError::Invalid(
            "Semantic target description must not be empty.".into(),
        ));
    }

    let ax_obs = driver
        .observe_window(
            window_id,
            ObserveOptions {
                include_screenshot: false,
                include_ocr: false,
                ..ObserveOptions::default()
            },
        )
        .await
        .map_err(map_error)?;
    if let Some(hit) = resolve_in_ax_tree(&ax_obs.snapshot, target) {
        return Ok(Some(hit));
    }

    if vision.is_noop() {
        return Ok(None);
    }
    let shot_obs = driver
        .observe_window(
            window_id,
            ObserveOptions {
                max_elements: 0,
                max_depth: 0,
                include_screenshot: true,
                include_ocr: false,
            },
        )
        .await
        .map_err(map_error)?;
    let Some(shot) = shot_obs.screenshot else {
        return Ok(None);
    };
    let Some((x, y)) = vision.ground(&shot.png_bytes, cleaned).await? else {
        return Ok(None);
    };
    if x > 1000 || y > 1000 {
        return Err(CoreError::Invalid(format!(
            "Vision grounder returned out-of-range normalized coordinates ({x}, {y}); expected 0..=1000."
        )));
    }
    Ok(Some(ResolvedUiTarget {
        window_id,
        snapshot_id: None,
        element_id: None,
        role: None,
        label: Some(cleaned.to_owned()),
        center_x: f64::from(x),
        center_y: f64::from(y),
        bounds: None,
        confidence: VISION_FALLBACK_CONFIDENCE,
        source: GroundingSource::VisionFallback,
    }))
}

#[cfg(test)]
#[path = "tests/resolver_tests.rs"]
mod tests;
