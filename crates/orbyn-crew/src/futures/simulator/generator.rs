use super::model::{ProfileVersion, SimOperation::*, SimScenario};

const CHOICES: [&str; 5] = ["alpha", "beta", "gamma", "delta", "epsilon"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntheticHistoryGenerator {
    seed: u64,
    max_steps: usize,
}

impl SyntheticHistoryGenerator {
    pub fn new(seed: u64, max_steps: usize) -> Self {
        Self {
            seed,
            max_steps: max_steps.clamp(1, 64),
        }
    }

    pub fn generate(&self) -> SimScenario {
        let mut rng = self.seed ^ 0x9e37_79b9_7f4a_7c15;
        let (v1, v2) = (ProfileVersion::v1(), ProfileVersion::v2());
        let (mut generation, mut clock_ms) = (1_u64, 0_u64);
        let mut ops = vec![SeedProfile {
            version: v1,
            choice: pick(&mut rng),
        }];
        while ops.len() < self.max_steps {
            let (tag, c) = (next_u64(&mut rng) % 9, pick(&mut rng));
            let op = match tag {
                0 => Upgrade { to_version: v2 },
                1 => SaveChoice {
                    choice: c,
                    generation: generation.saturating_add(1),
                },
                2 => InterruptWrite { pending_choice: c },
                3 => AdvanceClock { delta_ms: 25 },
                4 => DelayedRead {
                    read_at_ms: clock_ms.saturating_sub(25),
                    stale_choice: c,
                },
                5 => ConcurrentWrite {
                    choice_a: c,
                    choice_b: pick(&mut rng),
                },
                6 => OfflineEdit { choice: c },
                7 => Reconnect,
                _ if ops.len() % 2 == 0 => AccumulateHistory { entries: 16 },
                _ => Reopen { as_version: v1 },
            };
            if matches!(op, SaveChoice { .. } | ConcurrentWrite { .. } | Reconnect) {
                generation = generation.saturating_add(1);
            }
            if let AdvanceClock { delta_ms } = op {
                clock_ms = clock_ms.saturating_add(delta_ms);
            }
            ops.push(op);
        }
        SimScenario {
            name: format!("syn-{}", self.seed),
            seed: self.seed,
            operations: ops,
        }
    }
}

fn pick(s: &mut u64) -> String {
    CHOICES[(next_u64(s) % CHOICES.len() as u64) as usize].to_owned()
}

fn next_u64(s: &mut u64) -> u64 {
    *s = s.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let z = (*s ^ (*s >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}
