//! Milestones on the way to a goal (docs/decisions/0035-milestones-and-material.md). A model says
//! which, and about how many weeks each takes. The dates are worked out here.

use std::collections::BTreeSet;

use anyhow::{Result, bail};
use chrono::{Days, NaiveDate};

use super::TargetDate;
use crate::shared::Title;

const MOST_MILESTONES: usize = 12;
/// What one can take.
const WEEKS: std::ops::RangeInclusive<u32> = 1..=26;
/// Without a date for the goal, they're spread over a year at most.
const LONGEST_DAYS: u64 = 52 * 7;

/// One as the model gave it, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stage {
    pub title: String,
    pub weeks: u32,
}

/// One that Friday suggests. It becomes a goal of its own if the user keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Milestone {
    pub title: Title,
    pub target_date: TargetDate,
}

impl Milestone {
    /// Spreads the stages from today to the goal's date, each getting its share of the time.
    /// `there` is what the goal has already.
    pub fn plan(stages: &[Stage], there: &[Title], today: NaiveDate, target: Option<TargetDate>) -> Result<Vec<Self>> {
        let mut seen: BTreeSet<String> = there.iter().map(|title| title.as_str().to_lowercase()).collect();
        let mut kept = Vec::new();
        for stage in stages {
            let Some(title) = Title::one_line(&stage.title) else {
                continue;
            };
            if seen.insert(title.as_str().to_lowercase()) {
                kept.push((title, stage.weeks.clamp(*WEEKS.start(), *WEEKS.end())));
            }
        }
        if kept.is_empty() {
            bail!("there's no usable milestone in this");
        }
        kept.truncate(MOST_MILESTONES);
        let weeks: u32 = kept.iter().map(|(_, weeks)| weeks).sum();
        let days = match target {
            Some(target) => match u64::try_from((target.day() - today).num_days()) {
                Ok(days) if days > 0 => days,
                _ => bail!("this goal's date has passed; give it another one first"),
            },
            None => u64::from(weeks * 7).min(LONGEST_DAYS),
        };
        let mut passed = 0;
        let milestone = |(title, share): (Title, u32)| {
            passed += share;
            let day = (days * u64::from(passed)).div_ceil(u64::from(weeks));
            Self {
                title,
                target_date: TargetDate(today + Days::new(day)),
            }
        };
        Ok(kept.into_iter().map(milestone).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(title: &str, weeks: u32) -> Stage {
        Stage {
            title: title.into(),
            weeks,
        }
    }

    fn dates(stages: &[Stage], target: Option<&str>) -> Vec<String> {
        let today = "2027-01-01".parse().unwrap();
        let target = target.map(|date| TargetDate::parse(date).unwrap());
        let there = [Title::new("Buy shoes").unwrap()];
        let planned = Milestone::plan(stages, &there, today, target).unwrap();
        planned.iter().map(|it| it.target_date.to_string()).collect()
    }

    #[test]
    fn milestones_share_the_time_there_is() {
        let stages = [
            stage("Run 2 km", 2),
            stage("buy  shoes", 1),
            stage("Run 5 km", 6),
            stage("", 3),
        ];
        assert_eq!(dates(&stages, None), ["2027-01-15", "2027-02-26"]);
        assert_eq!(dates(&stages, Some("2027-01-05")), ["2027-01-02", "2027-01-05"]);
        assert_eq!(dates(&stages, Some("2027-12-27")), ["2027-04-01", "2027-12-27"]);
        // Nonsense stays within a year.
        let far: Vec<_> = (0..40).map(|n| stage(&format!("Stage {n}"), u32::MAX)).collect();
        let far = dates(&far, None);
        assert_eq!((far.len(), far[11].as_str()), (12, "2027-12-31"));
    }

    #[test]
    fn a_goal_whose_date_has_passed_has_no_milestones() {
        let today = "2027-01-01".parse().unwrap();
        let passed = TargetDate::parse("2027-01-01").ok();
        assert!(Milestone::plan(&[stage("Run", 1)], &[], today, passed).is_err());
        assert!(Milestone::plan(&[], &[], today, None).is_err());
    }
}
