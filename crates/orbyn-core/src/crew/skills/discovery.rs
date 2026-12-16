//! Resolve exact skill mentions against the enabled profile provided for this turn.
//! Never cache names across turns or derive instructions from catalog descriptions.

use super::{negated_clause, words};
use crate::tools::local_skills::valid_name;

pub(crate) fn requested_skills(text: &str, enabled: &[String]) -> Vec<String> {
    let mut requested = Vec::new();
    for clause in text.split(['.', '!', '?', '\n', ';']) {
        let terms: Vec<_> = words(clause).collect();
        if negated_clause(&terms) {
            continue;
        }
        for token in clause.split(|c: char| !c.is_ascii_alphanumeric() && !"-_$".contains(c)) {
            let name = token.strip_prefix('$').unwrap_or(token);
            // Generic single words such as "how" need the explicit sigil.
            if (name != token || name.contains('-'))
                && valid_name(name)
                && enabled.iter().any(|skill| skill == name)
                && !requested.iter().any(|prior| prior == name)
            {
                requested.push(name.to_owned());
            }
        }
    }
    requested
}

#[cfg(test)]
mod tests {
    use super::requested_skills;

    #[test]
    fn resolves_new_skills_without_recompiling_and_drops_removed_names() {
        let text = "use $future-check and future-check; avoid $retired-skill";
        let mut enabled: Vec<_> = (0..60).map(|i| format!("skill-{i}")).collect();
        enabled.push("retired-skill".into());
        assert!(requested_skills(text, &enabled).is_empty());
        enabled.push("future-check".into());
        assert_eq!(requested_skills(text, &enabled), ["future-check"]);
        enabled.pop();
        assert!(requested_skills(text, &enabled).is_empty());
    }

    #[test]
    fn requires_exact_allowed_names_and_ignores_generic_words() {
        let enabled = ["how", "new-skill", "two words"].map(String::from);
        assert!(requested_skills("how $new-skill-extra $two words", &enabled).is_empty());
        assert_eq!(
            requested_skills("$how new-skill", &enabled),
            ["how", "new-skill"]
        );
    }
}
