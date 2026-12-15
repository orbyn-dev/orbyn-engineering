//! The `accessibility_audit` check kind (decision D5, 29 Nov 2026): our own small probe set, injected
//! as data into the desktop host's loaded page. No axe-core and no third-party script is downloaded,
//! bundled or injected. The probe returns plain DOM facts, and this module decides the bar: a serious
//! violation fails, a moderate one is a note unless the key raises the bar with `params.impact`.
//!
//! The rules are deliberately few and deterministic: document language and title, image alt
//! attributes, names for form controls, buttons and links, the heading order, duplicate ids and a
//! positive tabindex. Colour contrast needs rendered colours, so it is not checked and the report
//! says so.

use std::time::{Duration, Instant};

use orbyn_contracts::{AuditImpact, CheckOutcome, PageParams};
use serde::Deserialize;

use crate::crew::browser::{HostFailure, PageHost, PageRequest, VIEWPORT, unobserved};
use crate::crew::checks::{Ran, ran};

/// The most violations one host answer may put in the record; the rest are dropped, never read.
const MAX_VIOLATIONS: usize = 50;
/// The most characters one selector may keep.
const MAX_SELECTOR: usize = 200;
/// What every audit report says it does not cover.
pub(in crate::crew) const LIMIT: &str = "Colour contrast is not checked.";

/// The probe script the host evaluates in the loaded page. It is data the check owns and returns a
/// plain `{ "violations": [{ rule, impact, selector, count }] }` object; selectors name the element
/// by tag and id or class and never carry page text.
pub(in crate::crew) const PROBE: &str = r##"(() => {
  const violations = [];
  const text = (value) => (value || "").replace(/\s+/g, " ").trim();
  const selector = (element) => {
    if (!element) return "document";
    const tag = (element.tagName || "element").toLowerCase();
    const id = element.getAttribute ? element.getAttribute("id") : "";
    if (id) return tag + "#" + id;
    const classes = element.classList ? Array.from(element.classList) : [];
    if (classes.length > 0) return tag + "." + classes[0];
    return tag;
  };
  const add = (rule, impact, element, count) => {
    violations.push({ rule: rule, impact: impact, selector: selector(element), count: count });
  };
  const aria = (element) => {
    if (text(element.getAttribute("aria-label")) !== "") return true;
    const ids = (element.getAttribute("aria-labelledby") || "").split(/\s+/).filter(Boolean);
    return ids.some((id) => {
      const named = document.getElementById(id);
      return named !== null && text(named.textContent) !== "";
    });
  };
  const labelled = (element) => {
    const labels = element.labels ? Array.from(element.labels) : [];
    if (labels.some((label) => text(label.textContent) !== "")) return true;
    return aria(element);
  };
  const named = (element) => {
    if (text(element.textContent) !== "") return true;
    if (aria(element)) return true;
    if (element.tagName.toLowerCase() === "input" && text(element.getAttribute("value")) !== "") return true;
    return Array.from(element.querySelectorAll("img[alt]")).some((image) => text(image.getAttribute("alt")) !== "");
  };

  if (text(document.documentElement.getAttribute("lang")) === "") {
    add("document-lang", "serious", document.documentElement, 1);
  }
  if (text(document.title) === "") {
    add("document-title", "serious", document.head || document.documentElement, 1);
  }

  const images = Array.from(document.querySelectorAll("img")).filter((image) => !image.hasAttribute("alt"));
  if (images.length > 0) add("img-alt", "serious", images[0], images.length);

  const controls = Array.from(document.querySelectorAll("input, select, textarea")).filter((control) => {
    const type = (control.getAttribute("type") || "").toLowerCase();
    return !(control.tagName.toLowerCase() === "input" && ["hidden", "submit", "button"].includes(type));
  });
  const unnamedControls = controls.filter((control) => !labelled(control));
  if (unnamedControls.length > 0) add("form-control-name", "serious", unnamedControls[0], unnamedControls.length);

  const buttons = Array.from(document.querySelectorAll("button, input, a[href]")).filter((element) => {
    if (element.tagName.toLowerCase() !== "input") return true;
    const type = (element.getAttribute("type") || "").toLowerCase();
    return ["button", "submit", "reset"].includes(type);
  });
  const unnamedButtons = buttons.filter((element) => !named(element));
  const unnamedLinks = unnamedButtons.filter((element) => element.tagName.toLowerCase() === "a");
  if (unnamedLinks.length > 0) add("link-name", "serious", unnamedLinks[0], unnamedLinks.length);
  const unnamedInputButtons = unnamedButtons.filter((element) => element.tagName.toLowerCase() !== "a");
  if (unnamedInputButtons.length > 0) add("button-name", "serious", unnamedInputButtons[0], unnamedInputButtons.length);

  const headings = Array.from(document.querySelectorAll("h1, h2, h3, h4, h5, h6"));
  const firstLevel = headings.filter((heading) => heading.tagName.toLowerCase() === "h1");
  if (firstLevel.length > 1) add("heading-one", "moderate", firstLevel[1], firstLevel.length);
  let previous = 0;
  headings.forEach((heading) => {
    const level = Number(heading.tagName.substring(1));
    if (previous > 0 && level > previous + 1) add("heading-order", "moderate", heading, 1);
    previous = level;
  });

  const seen = new Map();
  const duplicates = [];
  document.querySelectorAll("[id]").forEach((element) => {
    const id = element.getAttribute("id");
    if (!id) return;
    if (seen.has(id)) {
      if (seen.get(id) === 1) duplicates.push(element);
      seen.set(id, seen.get(id) + 1);
    } else {
      seen.set(id, 1);
    }
  });
  if (duplicates.length > 0) {
    let repeated = 0;
    seen.forEach((count) => { if (count > 1) repeated += 1; });
    add("duplicate-id", "moderate", duplicates[0], repeated);
  }

  const positive = Array.from(document.querySelectorAll("[tabindex]")).filter((element) => {
    const value = Number.parseInt(element.getAttribute("tabindex"), 10);
    return Number.isFinite(value) && value > 0;
  });
  if (positive.length > 0) add("positive-tabindex", "moderate", positive[0], positive.length);

  return { violations: violations };
})()"##;

/// Runs one `accessibility_audit`: the host loads the page and evaluates [`PROBE`], then the plain
/// answer is judged here. A host that cannot answer, or answers with a shape this version does not
/// know, is an error and never a pass.
pub(in crate::crew) async fn audit(
    params: &PageParams,
    page: &PageHost,
    deadline: Instant,
    description: String,
    started: Instant,
) -> Ran {
    let allowed = deadline.saturating_duration_since(Instant::now());
    if allowed.is_zero() {
        return unobserved(
            description,
            "The task's time budget ran out before this check could run.",
            started,
        );
    }
    let request = PageRequest {
        url: params.url.as_str().to_owned(),
        viewport: VIEWPORT,
        screenshot: false,
        allowed,
        settle: Duration::ZERO,
        metrics: false,
        probe: Some(PROBE.to_owned()),
    };
    let report = match tokio::time::timeout(allowed, page.host.page(request)).await {
        Ok(Ok(report)) => report,
        Ok(Err(HostFailure(why))) => {
            return unobserved(description, "The browser could not load the page.", started)
                .with_log(why);
        }
        Err(_) => {
            return unobserved(
                description,
                "The browser ran out of time and was stopped.",
                started,
            );
        }
    };
    if !(200..300).contains(&report.status) {
        let mut result = ran(
            CheckOutcome::Fail,
            description,
            format!(
                "GET {} answered {}.\n{LIMIT}",
                params.url.as_str(),
                report.status
            ),
            started,
        );
        result.names.push(format!("status: {}", report.status));
        result.reason = Some(format!("The page answered {}.", report.status));
        return result;
    }
    let Some(answer) = report.probe else {
        return unobserved(
            description,
            "The browser did not answer the page probe.",
            started,
        );
    };
    let violations = match parse(&answer) {
        Ok(violations) => violations,
        Err(why) => {
            return unobserved(
                description,
                "The browser's page probe answer was not readable.",
                started,
            )
            .with_log(why);
        }
    };
    judge(violations, bar(params.impact), description, started)
}

/// The bar this key asks for. The default is `serious`; only `moderate` is stricter. Every other
/// value keeps `serious`, so a key can never lower the bar.
fn bar(impact: Option<AuditImpact>) -> Impact {
    if matches!(impact, Some(AuditImpact::Moderate)) {
        Impact::Moderate
    } else {
        Impact::Serious
    }
}

/// A violation this version knows how to read, with the impact the rule carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Impact {
    Moderate,
    Serious,
}

impl Impact {
    fn as_str(self) -> &'static str {
        match self {
            Self::Moderate => "moderate",
            Self::Serious => "serious",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    DocumentLang,
    DocumentTitle,
    ImageAlt,
    ControlName,
    ButtonName,
    LinkName,
    HeadingOne,
    HeadingOrder,
    DuplicateId,
    PositiveTabindex,
}

impl Rule {
    /// The rule id a report names, and the one the probe writes.
    fn id(self) -> &'static str {
        match self {
            Self::DocumentLang => "document-lang",
            Self::DocumentTitle => "document-title",
            Self::ImageAlt => "img-alt",
            Self::ControlName => "form-control-name",
            Self::ButtonName => "button-name",
            Self::LinkName => "link-name",
            Self::HeadingOne => "heading-one",
            Self::HeadingOrder => "heading-order",
            Self::DuplicateId => "duplicate-id",
            Self::PositiveTabindex => "positive-tabindex",
        }
    }

    fn impact(self) -> Impact {
        match self {
            Self::DocumentLang
            | Self::DocumentTitle
            | Self::ImageAlt
            | Self::ControlName
            | Self::ButtonName
            | Self::LinkName => Impact::Serious,
            Self::HeadingOne | Self::HeadingOrder | Self::DuplicateId | Self::PositiveTabindex => {
                Impact::Moderate
            }
        }
    }

    /// Reads a rule id, including the names the first probe drafts used, so an older host answer is
    /// still understood; an id this version does not know is a malformed answer.
    fn from_id(id: &str) -> Option<Self> {
        match id {
            "document-lang" | "document-language" | "document-has-lang" | "html-has-lang"
            | "html-lang" => Some(Self::DocumentLang),
            "document-title" | "page-title" | "title" => Some(Self::DocumentTitle),
            "img-alt" | "image-alt" | "image-alt-text" => Some(Self::ImageAlt),
            "control-name" | "form-control-name" | "form-label" | "label" => {
                Some(Self::ControlName)
            }
            "button-name" | "button-label" => Some(Self::ButtonName),
            "link-name" | "link-label" => Some(Self::LinkName),
            "heading-one" | "page-has-heading-one" | "h1" | "h1-count" => Some(Self::HeadingOne),
            "heading-order" | "heading-level" | "heading-skip" => Some(Self::HeadingOrder),
            "duplicate-id" | "duplicate-id-aria" | "duplicate-id-value" | "duplicate-ids" => {
                Some(Self::DuplicateId)
            }
            "tabindex" | "positive-tabindex" | "tabindex-positive" | "no-positive-tabindex" => {
                Some(Self::PositiveTabindex)
            }
            _ => None,
        }
    }
}

/// What the host returns, in the shape the probe writes. Unknown fields, unknown rules and a count
/// of zero are malformed rather than ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProbeAnswer {
    violations: Vec<ProbeViolation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProbeViolation {
    rule: String,
    /// The probe sends it. When present it must agree with the rule's own impact; it can never
    /// lower it.
    #[serde(default)]
    impact: Option<AuditImpact>,
    selector: String,
    count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Violation {
    rule: Rule,
    selector: String,
    count: u64,
}

impl Violation {
    fn line(&self) -> String {
        format!(
            "{} ({}) at {} ({} occurrence(s))",
            self.rule.id(),
            self.rule.impact().as_str(),
            self.selector,
            self.count
        )
    }

    fn name(&self) -> String {
        format!("{}: {}", self.rule.id(), self.selector)
    }
}

/// Reads the host's plain answer. A string carrying JSON is accepted too, so a host that serialises
/// its own result is not forced to parse it. At most [`MAX_VIOLATIONS`] entries are kept and every
/// selector is cut to [`MAX_SELECTOR`] characters.
fn parse(value: &serde_json::Value) -> Result<Vec<Violation>, String> {
    let value = match value {
        serde_json::Value::String(text) => serde_json::from_str(text)
            .map_err(|_| "The page probe answer was not JSON.".to_owned())?,
        other => other.clone(),
    };
    let answer: ProbeAnswer = serde_json::from_value(value)
        .map_err(|_| "The page probe answer did not match its shape.".to_owned())?;
    let mut violations = Vec::new();
    for raw in answer.violations.into_iter().take(MAX_VIOLATIONS) {
        if raw.count == 0 {
            return Err("The page probe answer carried a zero count.".to_owned());
        }
        let rule = Rule::from_id(&raw.rule)
            .ok_or_else(|| "The page probe answer named an unknown rule.".to_owned())?;
        if let Some(claimed) = raw.impact {
            let claimed = match claimed {
                AuditImpact::Moderate => Impact::Moderate,
                AuditImpact::Serious => Impact::Serious,
                AuditImpact::Minor | AuditImpact::Critical => {
                    return Err(
                        "The page probe answer carried an impact this rule cannot have.".to_owned(),
                    );
                }
            };
            if claimed != rule.impact() {
                return Err("The page probe answer disagreed with the rule's impact.".to_owned());
            }
        }
        violations.push(Violation {
            rule,
            selector: short_selector(&raw.selector),
            count: raw.count,
        });
    }
    Ok(violations)
}

/// A selector is a short name for an element, never page text. Control characters are dropped and
/// the path is cut at [`MAX_SELECTOR`] characters; an empty one still names the element's kind.
fn short_selector(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_SELECTOR)
        .collect();
    let kept = kept.trim();
    if kept.is_empty() {
        "element".to_owned()
    } else {
        kept.to_owned()
    }
}

/// The counts the probe observed: one per violation entry, by the impact of its fixed rule, and the distinct rule ids from
/// the runner's own table (never a string the page supplied).
fn page_detail<'a>(found: impl Iterator<Item = &'a Violation>) -> orbyn_contracts::PageDetail {
    let (mut violations, mut moderate, mut serious) = (0_u32, 0_u32, 0_u32);
    let mut rules: Vec<String> = Vec::new();
    for violation in found {
        violations = violations.saturating_add(1);
        match violation.rule.impact() {
            Impact::Moderate => moderate = moderate.saturating_add(1),
            Impact::Serious => serious = serious.saturating_add(1),
        }
        let id = violation.rule.id();
        if !rules.iter().any(|seen| seen == id) {
            rules.push(id.to_owned());
        }
    }
    orbyn_contracts::PageDetail::Accessibility {
        violations,
        minor: 0,
        moderate,
        serious,
        critical: 0,
        rules,
        truncated: false,
    }
}

/// Turns the parsed violations into one result: serious violations fail; moderate ones are notes
/// unless the key asked for the moderate bar.
fn judge(violations: Vec<Violation>, bar: Impact, description: String, started: Instant) -> Ran {
    let mut failing = Vec::new();
    let mut notes = Vec::new();
    for violation in violations {
        if violation.rule.impact() >= bar {
            failing.push(violation);
        } else {
            notes.push(violation);
        }
    }
    let mut log = if failing.is_empty() && notes.is_empty() {
        "No accessibility violations found by the probe set.\n".to_owned()
    } else {
        format!(
            "{} violation(s) found: {} at or above the {} bar, {} noted.\n",
            failing.len() + notes.len(),
            failing.len(),
            bar.as_str(),
            notes.len()
        )
    };
    for violation in &failing {
        log.push_str("fail: ");
        log.push_str(&violation.line());
        log.push('\n');
    }
    for violation in &notes {
        log.push_str("note: ");
        log.push_str(&violation.line());
        log.push('\n');
    }
    log.push_str(LIMIT);
    let detail = page_detail(failing.iter().chain(notes.iter()));
    if failing.is_empty() {
        let mut result = ran(CheckOutcome::Pass, description, log, started);
        result.page = Some(detail);
        return result;
    }
    let mut result = ran(CheckOutcome::Fail, description, log, started);
    result.page = Some(detail);
    result.names = failing.iter().map(Violation::name).collect();
    result.reason = Some(format!(
        "{} accessibility violation(s) at or above the {} bar.",
        failing.len(),
        bar.as_str()
    ));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_good_answer_is_plain_data_and_the_script_is_our_own() {
        let violations = parse(&json!({ "violations": [] })).unwrap();
        assert!(violations.is_empty());
        assert!(PROBE.contains("document.title"));
        assert!(!PROBE.contains("axe"));
        // The script returns plain data, not a ready-made sentence.
        assert!(PROBE.contains("return { violations: violations };"));
    }

    #[test]
    fn every_rule_maps_to_its_impact_and_an_unknown_rule_or_zero_count_is_malformed() {
        for (id, impact) in [
            ("document-lang", Impact::Serious),
            ("document-title", Impact::Serious),
            ("img-alt", Impact::Serious),
            ("control-name", Impact::Serious),
            ("button-name", Impact::Serious),
            ("link-name", Impact::Serious),
            ("heading-one", Impact::Moderate),
            ("heading-order", Impact::Moderate),
            ("duplicate-id", Impact::Moderate),
            ("tabindex", Impact::Moderate),
        ] {
            let rule = Rule::from_id(id).unwrap();
            assert_eq!(rule.impact(), impact, "{id}");
        }
        assert!(Rule::from_id("made-up").is_none());
        assert!(
            parse(&json!({
                "violations": [{ "rule": "made-up", "selector": "html", "count": 1 }]
            }))
            .is_err()
        );
        assert!(
            parse(&json!({
                "violations": [{ "rule": "document-lang", "selector": "html", "count": 0 }]
            }))
            .is_err()
        );
        assert!(parse(&json!({ "violations": "not a list" })).is_err());
        assert!(parse(&json!({
            "violations": [{ "rule": "document-lang", "selector": "html", "count": 1, "extra": 1 }]
        }))
        .is_err());
    }

    #[test]
    fn the_caps_keep_fifty_violations_and_two_hundred_selector_characters() {
        let many: Vec<serde_json::Value> = (0..MAX_VIOLATIONS + 5)
            .map(|n| json!({ "rule": "img-alt", "selector": format!("img.{n}"), "count": 1 }))
            .collect();
        let kept = parse(&json!({ "violations": many })).unwrap();
        assert_eq!(kept.len(), MAX_VIOLATIONS);
        assert_eq!(kept.last().map(|v| v.selector.as_str()), Some("img.49"));

        let long = "a".repeat(MAX_SELECTOR + 50);
        let kept = parse(&json!({
            "violations": [{ "rule": "img-alt", "selector": long, "count": 1 }]
        }))
        .unwrap();
        assert_eq!(kept[0].selector.chars().count(), MAX_SELECTOR);
    }

    #[test]
    fn a_string_answer_and_the_other_rule_spellings_are_read() {
        let text = serde_json::to_string(&json!({
            "violations": [{ "rule": "html-has-lang", "selector": "html", "count": 1 }]
        }))
        .unwrap();
        let kept = parse(&serde_json::Value::String(text)).unwrap();
        assert_eq!(kept[0].rule, Rule::DocumentLang);
        assert_eq!(kept[0].rule.id(), "document-lang");
    }

    #[test]
    fn a_missing_impact_field_is_read_and_a_provided_one_cannot_lower_the_rule() {
        let kept = parse(&json!({
            "violations": [{ "rule": "img-alt", "selector": "img.hero", "count": 2 }]
        }))
        .unwrap();
        assert_eq!(kept[0].rule.impact(), Impact::Serious);
        // The probe's own agreement is read; a claim that contradicts the rule is malformed.
        assert!(parse(&json!({
            "violations": [{ "rule": "img-alt", "impact": "serious", "selector": "img.hero", "count": 2 }]
        }))
        .is_ok());
        assert!(parse(&json!({
            "violations": [{ "rule": "img-alt", "impact": "moderate", "selector": "img.hero", "count": 2 }]
        }))
        .is_err());
        assert!(parse(&json!({
            "violations": [{ "rule": "img-alt", "impact": "minor", "selector": "img.hero", "count": 2 }]
        }))
        .is_err());
    }

    #[test]
    fn only_moderate_raises_the_bar() {
        assert_eq!(bar(None), Impact::Serious);
        assert_eq!(bar(Some(AuditImpact::Minor)), Impact::Serious);
        assert_eq!(bar(Some(AuditImpact::Serious)), Impact::Serious);
        assert_eq!(bar(Some(AuditImpact::Critical)), Impact::Serious);
        assert_eq!(bar(Some(AuditImpact::Moderate)), Impact::Moderate);
    }
}
