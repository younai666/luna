use jiff::civil::Date;

const SLEEP_AT: f64 = 0.22;
const FADE_AT: f64 = 0.60;
const STRENGTH_FLOOR: f64 = 0.05;
const ACCESS_COOLDOWN_MS: i64 = 20 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Active,
    Faded,
    Dormant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct State {
    pub strength: f64,
    pub evidence: u32,
    pub accessed_at: i64,
}

#[derive(Clone, Copy)]
pub(super) enum Event {
    Access { at: i64 },
    Evidence { separation_days: u32 },
    Decay { active_days: u32 },
    Freeze,
    Revive { at: i64 },
}

impl State {
    #[cfg(test)]
    pub const NEW: Self = Self {
        strength: 1.0,
        evidence: 1,
        accessed_at: 0,
    };

    pub fn phase(self) -> Phase {
        if self.strength < SLEEP_AT {
            Phase::Dormant
        } else if self.strength < FADE_AT {
            Phase::Faded
        } else {
            Phase::Active
        }
    }

    pub fn cooled(self, at: i64) -> bool {
        self.accessed_at == 0 || at.saturating_sub(self.accessed_at) >= ACCESS_COOLDOWN_MS
    }

    pub fn apply(self, event: Event) -> Self {
        match event {
            Event::Decay { active_days } => {
                let half_life = 12.0 + 2.0 * f64::from(self.evidence.saturating_sub(1).min(8));
                let state = Self {
                    strength: (self.strength * (-(active_days as f64) / half_life).exp2())
                        .max(STRENGTH_FLOOR),
                    ..self
                };
                if state.phase() == Phase::Dormant {
                    state.apply(Event::Freeze)
                } else {
                    state
                }
            }
            Event::Freeze => Self {
                strength: self.strength.min(SLEEP_AT - 0.001),
                ..self
            },
            Event::Access { at } if self.cooled(at) && self.phase() != Phase::Dormant => Self {
                strength: (self.strength + 0.045).min(1.0),
                accessed_at: at,
                ..self
            },
            Event::Revive { at } if self.cooled(at) && self.phase() == Phase::Dormant => Self {
                strength: 0.66,
                accessed_at: at,
                ..self
            },
            Event::Evidence { separation_days } => {
                let spacing = f64::from(separation_days.min(14)) / 14.0;
                Self {
                    strength: (self.strength.max(0.50) + 0.12 + 0.16 * spacing).min(1.0),
                    evidence: self.evidence + 1,
                    ..self
                }
            }
            Event::Access { .. } | Event::Revive { .. } => self,
        }
    }
}

pub(super) fn spacing(older: &str, newer: &str) -> u32 {
    super::calendar::day(older)
        .zip(super::calendar::day(newer))
        .map_or(0, |(older, newer): (Date, Date)| {
            (older.duration_until(newer).as_hours() / 24).max(0) as u32
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_models_active_days_spaced_evidence_and_revival() {
        let seven_days = State::NEW.apply(Event::Decay { active_days: 7 });
        assert_eq!(seven_days.phase(), Phase::Active);
        assert_eq!(
            seven_days.apply(Event::Decay { active_days: 0 }),
            seven_days
        );
        let faded = seven_days.apply(Event::Decay { active_days: 7 });
        assert_eq!(faded.phase(), Phase::Faded);
        let accessed = faded.apply(Event::Access { at: 100 });
        assert!((accessed.strength - faded.strength - 0.045).abs() < 1e-6);
        assert_eq!(accessed.apply(Event::Access { at: 999 }), accessed);
        let slept = accessed.apply(Event::Decay { active_days: 40 });
        assert_eq!(slept.phase(), Phase::Dormant);
        assert!(slept.strength > 0.0);
        assert_eq!(slept.apply(Event::Access { at: 2_000_000 }), slept);
        assert_eq!(
            slept.apply(Event::Revive { at: 2_000_000 }).phase(),
            Phase::Active
        );
        let same_day = slept.apply(Event::Evidence { separation_days: 0 });
        let spaced = slept.apply(Event::Evidence {
            separation_days: 14,
        });
        assert_eq!(spaced.evidence, 2);
        assert!(spaced.strength > same_day.strength);
    }
}
