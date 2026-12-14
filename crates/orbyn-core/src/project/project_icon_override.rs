//! Re-exports pure project display metadata validation owned by `crate::util::primitives`.

#[allow(unused_imports)]
pub(crate) use crate::util::primitives::project_icon::{js_trim, read_stored, revision, validate};

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::{ProjectIconColor, ProjectIconOverride};
    #[test]
    fn typed_icons_preserve_server_text_and_exact_unicode_boundaries() {
        let color = ProjectIconColor::Blue;
        for value in ["ab", "e\u{301}", "𐐀𐐁", "क्‍ष", "a\u{200c}"] {
            assert!(
                validate(&ProjectIconOverride::Monogram {
                    text: value.into(),
                    color
                })
                .is_ok(),
                "{value}"
            );
        }
        for value in ["abc", "\u{301}A", "A-B", "💻", "\u{345}A"] {
            assert!(
                validate(&ProjectIconOverride::Monogram {
                    text: value.into(),
                    color
                })
                .is_err(),
                "{value}"
            );
        }
        let value = format!("a{}", "\u{301}".repeat(31));
        assert!(validate(&ProjectIconOverride::Monogram { text: value, color }).is_ok());
        let value = format!("a{}", "\u{301}".repeat(32));
        assert!(validate(&ProjectIconOverride::Monogram { text: value, color }).is_err());
        for value in ["ABC".into(), "💻".repeat(16)] {
            assert!(validate(&ProjectIconOverride::Emoji { emoji: value }).is_ok());
        }
        assert!(
            validate(&ProjectIconOverride::Emoji {
                emoji: "💻".repeat(17)
            })
            .is_err()
        );
        for name in ["future-icon", "arrow-down-0-1"] {
            assert!(
                validate(&ProjectIconOverride::Lucide {
                    name: name.into(),
                    color
                })
                .is_ok()
            );
        }
        for name in ["Foo", "a--b", "_icon", "-icon"] {
            assert!(
                validate(&ProjectIconOverride::Lucide {
                    name: name.into(),
                    color
                })
                .is_err()
            );
        }
        let icon = validate(&ProjectIconOverride::Monogram {
            text: "\u{feff} ab \u{feff}".into(),
            color,
        })
        .unwrap();
        assert_eq!(serde_json::to_value(icon).unwrap()["text"], "ab");
        assert!(
            read_stored(r#"{"kind":"future","payload":true}"#)
                .unwrap()
                .is_none()
        );
        assert!(read_stored(r#"{"kind":"emoji"}"#).is_err());
        for value in ["", "-1", "+1", "00", "9223372036854775808"] {
            assert!(revision(value).is_err());
        }
    }
}
