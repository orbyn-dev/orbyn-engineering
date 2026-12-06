//! The both-Shift and modifier-pair shortcuts (K49): the plain part. A global shortcut plugin cannot see a modifier-only
//! press, so these gestures need a native key tap with its own grant. That tap is not built (it is under the security
//! review); this module is the decision it will feed, with no OS call, so the rules are tested on every OS.
//!
//! A gesture fires when exactly its modifiers are held together, no other key or mouse button is pressed meanwhile, and
//! one of them is released within `MAX_HOLD_MS` of the first press. Firing on release keeps a held Shift from capturing.

use serde::{Deserialize, Serialize};

/// The longest a gesture may be held and still count as a tap.
pub const MAX_HOLD_MS: u64 = 800;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modifier {
    Command,
    Control,
    Alt,
    Shift,
}

/// A physical modifier key, so "both Shift keys" can tell the left from the right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    ShiftLeft,
    ShiftRight,
    ControlLeft,
    ControlRight,
    AltLeft,
    AltRight,
    CommandLeft,
    CommandRight,
}

impl Key {
    fn modifier(self) -> Modifier {
        match self {
            Key::ShiftLeft | Key::ShiftRight => Modifier::Shift,
            Key::ControlLeft | Key::ControlRight => Modifier::Control,
            Key::AltLeft | Key::AltRight => Modifier::Alt,
            Key::CommandLeft | Key::CommandRight => Modifier::Command,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Gesture {
    // Struct variant rather than unit variant: serde's internally tagged enum ignores unknown
    // fields on unit variants even when `deny_unknown_fields` is set.
    BothShiftKeys {},
    ModifierPair { first: Modifier, second: Modifier },
}

const SAME_MODIFIER: &str = "a modifier pair needs two different modifiers";

impl Gesture {
    /// A pair of two different modifiers, in one fixed order so `{a, b}` and `{b, a}` are the same gesture.
    pub fn normalized(self) -> Result<Self, &'static str> {
        match self {
            Gesture::BothShiftKeys {} => Ok(self),
            Gesture::ModifierPair { first, second } if first == second => Err(SAME_MODIFIER),
            Gesture::ModifierPair { first, second } => Ok(Gesture::ModifierPair {
                first: first.min(second),
                second: first.max(second),
            }),
        }
    }

    /// The gesture as the person reads it, for a message such as "Another app uses ...".
    pub fn text(self) -> String {
        match self {
            Gesture::BothShiftKeys {} => "Both Shift keys".to_owned(),
            Gesture::ModifierPair { first, second } => {
                let (a, b) = (first.min(second), first.max(second));
                format!("{}+{}", modifier_name(a), modifier_name(b))
            }
        }
    }

    fn matches(self, held: &[Key]) -> bool {
        match self {
            Gesture::BothShiftKeys {} => {
                held.len() == 2 && held.contains(&Key::ShiftLeft) && held.contains(&Key::ShiftRight)
            }
            Gesture::ModifierPair { first, second } => {
                !held.is_empty()
                    && held
                        .iter()
                        .all(|key| key.modifier() == first || key.modifier() == second)
                    && held.iter().any(|key| key.modifier() == first)
                    && held.iter().any(|key| key.modifier() == second)
            }
        }
    }
}

fn modifier_name(modifier: Modifier) -> &'static str {
    match (modifier, cfg!(target_os = "macos")) {
        (Modifier::Command, true) => "Cmd",
        (Modifier::Command, false) => "Win",
        (Modifier::Control, _) => "Ctrl",
        (Modifier::Alt, true) => "Option",
        (Modifier::Alt, false) => "Alt",
        (Modifier::Shift, _) => "Shift",
    }
}

/// What the key tap reports, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Down(Key),
    Up(Key),
    /// Any non-modifier key, or a mouse button: the modifiers were a chord or a click modifier, not a tap.
    Other,
}

pub struct Detector {
    gesture: Gesture,
    held: Vec<Key>,
    started_ms: u64,
    spoiled: bool,
}

impl Detector {
    pub fn new(gesture: Gesture) -> Result<Self, &'static str> {
        Ok(Self {
            gesture: gesture.normalized()?,
            held: Vec::new(),
            started_ms: 0,
            spoiled: false,
        })
    }

    /// Forget everything held, for when the tap stops or the app loses the keyboard and releases would be missed.
    pub fn reset(&mut self) {
        self.held.clear();
        self.spoiled = false;
    }

    /// Feeds one input at `at_ms` (a monotonic clock). Answers true once, when the gesture completes.
    pub fn feed(&mut self, input: Input, at_ms: u64) -> bool {
        match input {
            Input::Down(key) => {
                if self.held.is_empty() {
                    self.started_ms = at_ms;
                    self.spoiled = false;
                }
                if !self.held.contains(&key) {
                    self.held.push(key);
                }
                false
            }
            Input::Other => {
                self.spoiled = true;
                false
            }
            Input::Up(key) => {
                let complete = !self.spoiled
                    && self.gesture.matches(&self.held)
                    && at_ms.saturating_sub(self.started_ms) <= MAX_HOLD_MS;
                self.held.retain(|held| *held != key);
                if complete {
                    // The rest of this press must not fire a second time when its other key comes up.
                    self.spoiled = true;
                }
                if self.held.is_empty() {
                    self.spoiled = false;
                }
                complete
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Input::{Down, Other, Up};
    use Key::*;

    fn run(gesture: Gesture, inputs: &[(Input, u64)]) -> usize {
        let mut detector = Detector::new(gesture).unwrap();
        inputs
            .iter()
            .filter(|(input, at)| detector.feed(*input, *at))
            .count()
    }

    fn pair(first: Modifier, second: Modifier) -> Gesture {
        Gesture::ModifierPair { first, second }
    }

    #[test]
    fn both_shift_keys_fire_once_on_release() {
        let inputs = [
            (Down(ShiftLeft), 0),
            (Down(ShiftRight), 50),
            (Up(ShiftLeft), 120),
            (Up(ShiftRight), 140),
        ];
        assert_eq!(run(Gesture::BothShiftKeys {}, &inputs), 1);
        let mut detector = Detector::new(Gesture::BothShiftKeys {}).unwrap();
        assert!(!detector.feed(Down(ShiftLeft), 0));
        assert!(!detector.feed(Down(ShiftRight), 10));
        assert!(
            detector.feed(Up(ShiftRight), 20),
            "fires on the first release, not while held"
        );
    }

    #[test]
    fn one_shift_key_is_never_the_gesture() {
        assert_eq!(
            run(
                Gesture::BothShiftKeys {},
                &[(Down(ShiftLeft), 0), (Up(ShiftLeft), 50)]
            ),
            0
        );
        assert_eq!(
            run(
                Gesture::BothShiftKeys {},
                &[
                    (Down(ShiftLeft), 0),
                    (Down(ShiftLeft), 30),
                    (Up(ShiftLeft), 50)
                ]
            ),
            0
        );
    }

    #[test]
    fn a_key_or_click_in_between_spoils_the_tap() {
        let typed = [
            (Down(ShiftLeft), 0),
            (Down(ShiftRight), 10),
            (Other, 20),
            (Up(ShiftLeft), 60),
            (Up(ShiftRight), 70),
        ];
        assert_eq!(run(Gesture::BothShiftKeys {}, &typed), 0);
        let again = [
            (Down(ShiftLeft), 0),
            (Other, 5),
            (Up(ShiftLeft), 10),
            (Down(ShiftLeft), 100),
            (Down(ShiftRight), 110),
            (Up(ShiftRight), 150),
            (Up(ShiftLeft), 160),
        ];
        assert_eq!(
            run(Gesture::BothShiftKeys {}, &again),
            1,
            "the next clean tap still works"
        );
    }

    #[test]
    fn a_long_hold_or_a_third_modifier_is_not_a_tap() {
        let slow = [
            (Down(ShiftLeft), 0),
            (Down(ShiftRight), 100),
            (Up(ShiftRight), MAX_HOLD_MS + 1),
        ];
        assert_eq!(run(Gesture::BothShiftKeys {}, &slow), 0);
        let on_time = [
            (Down(ShiftLeft), 0),
            (Down(ShiftRight), 100),
            (Up(ShiftRight), MAX_HOLD_MS),
        ];
        assert_eq!(run(Gesture::BothShiftKeys {}, &on_time), 1);
        let third = [
            (Down(ShiftLeft), 0),
            (Down(CommandLeft), 5),
            (Down(ShiftRight), 10),
            (Up(ShiftRight), 40),
        ];
        assert_eq!(run(Gesture::BothShiftKeys {}, &third), 0);
    }

    #[test]
    fn a_modifier_pair_takes_either_side_and_either_order() {
        let gesture = pair(Modifier::Command, Modifier::Alt);
        assert_eq!(
            run(
                gesture,
                &[
                    (Down(AltRight), 0),
                    (Down(CommandLeft), 30),
                    (Up(CommandLeft), 90),
                    (Up(AltRight), 95)
                ]
            ),
            1
        );
        assert_eq!(
            run(
                gesture,
                &[
                    (Down(CommandRight), 0),
                    (Down(AltLeft), 30),
                    (Up(AltLeft), 90)
                ]
            ),
            1
        );
        assert_eq!(
            run(gesture, &[(Down(CommandLeft), 0), (Up(CommandLeft), 30)]),
            0,
            "one modifier is not a pair"
        );
        assert_eq!(
            run(
                gesture,
                &[
                    (Down(CommandLeft), 0),
                    (Down(ControlLeft), 10),
                    (Up(ControlLeft), 40)
                ]
            ),
            0,
            "the wrong pair"
        );
        assert_eq!(
            run(
                gesture,
                &[
                    (Down(CommandLeft), 0),
                    (Down(AltLeft), 10),
                    (Down(ShiftLeft), 20),
                    (Up(ShiftLeft), 40)
                ]
            ),
            0,
            "a third modifier"
        );
    }

    #[test]
    fn a_pair_with_both_sides_of_one_modifier_fires_once() {
        let gesture = pair(Modifier::Shift, Modifier::Control);
        let inputs = [
            (Down(ShiftLeft), 0),
            (Down(ShiftRight), 5),
            (Down(ControlRight), 10),
            (Up(ShiftLeft), 60),
            (Up(ShiftRight), 65),
            (Up(ControlRight), 70),
        ];
        assert_eq!(run(gesture, &inputs), 1);
    }

    #[test]
    fn reset_forgets_what_is_held() {
        let mut detector = Detector::new(Gesture::BothShiftKeys {}).unwrap();
        detector.feed(Down(ShiftLeft), 0);
        detector.feed(Down(ShiftRight), 5);
        detector.reset();
        assert!(!detector.feed(Up(ShiftRight), 10));
    }

    #[test]
    fn a_pair_needs_two_different_modifiers_and_has_one_order() {
        assert!(Detector::new(pair(Modifier::Shift, Modifier::Shift)).is_err());
        assert_eq!(
            pair(Modifier::Shift, Modifier::Command).normalized(),
            pair(Modifier::Command, Modifier::Shift).normalized()
        );
        assert_eq!(Gesture::BothShiftKeys {}.text(), "Both Shift keys");
        assert_eq!(
            pair(Modifier::Shift, Modifier::Control).text(),
            "Ctrl+Shift"
        );
    }

    #[test]
    fn the_wire_shape_is_the_contract_and_refuses_the_rest() {
        let both: Gesture = serde_json::from_str(r#"{"kind":"both-shift-keys"}"#).unwrap();
        assert_eq!(both, Gesture::BothShiftKeys {});
        assert_eq!(
            serde_json::to_string(&both).unwrap(),
            r#"{"kind":"both-shift-keys"}"#
        );
        let pair_json = r#"{"kind":"modifier-pair","first":"command","second":"alt"}"#;
        let parsed: Gesture = serde_json::from_str(pair_json).unwrap();
        assert_eq!(parsed, pair(Modifier::Command, Modifier::Alt));
        assert_eq!(serde_json::to_string(&parsed).unwrap(), pair_json);
        for bad in [
            r#"{"kind":"modifier-pair","first":"command"}"#,
            r#"{"kind":"modifier-pair","first":"fn","second":"alt"}"#,
            r#"{"kind":"both-shift-keys","extra":1}"#,
            r#"{"kind":"chord"}"#,
        ] {
            assert!(serde_json::from_str::<Gesture>(bad).is_err(), "{bad}");
        }
    }
}
