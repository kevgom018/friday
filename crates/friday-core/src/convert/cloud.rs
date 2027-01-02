//! The cloud copy, between the wire format and the domain model. Ids, tokens and epochs stay inside,
//! except for what the user saw, which clients only hand back.

use friday_application::cloud::{CloudProgress, CloudView, Compared, Comparison, Found, Unsent};
use friday_domain::cloud::{CloudState, Counts, Room, Why, in_words, word};
use friday_protocol::{
    Cloud, CloudCompared, CloudCount, CloudFound, CloudRoom, CloudState as WireState, CloudStatus, CloudSummary,
    CloudUnsent, CloudWhy, DaemonMessage,
};

fn state(state: CloudState) -> WireState {
    match state {
        CloudState::Off => WireState::Off,
        CloudState::On => WireState::On,
        CloudState::Asks => WireState::Asks,
        CloudState::Taken => WireState::Taken,
    }
}

fn why(why: Why) -> CloudWhy {
    match why {
        Why::Restored => CloudWhy::Restored,
        Why::Found => CloudWhy::Found,
        Why::SetBack => CloudWhy::SetBack,
        Why::Claimed => CloudWhy::Claimed,
        Why::Cloned => CloudWhy::Cloned,
    }
}

fn room(room: Room) -> CloudRoom {
    match room {
        Room::Plenty => CloudRoom::Plenty,
        Room::Filling => CloudRoom::Filling,
        Room::NearlyFull => CloudRoom::NearlyFull,
        Room::Full => CloudRoom::Full,
    }
}

pub fn reply(view: CloudView) -> DaemonMessage {
    let progress = view.progress;
    let room = room(progress.room());
    let record = progress.record;
    DaemonMessage::Cloud {
        cloud: Cloud {
            state: state(record.state),
            why: record.why.map(why),
            since: record.since.map(|at| at.to_string()),
            is_whole: record.is_whole,
            waiting: progress.waiting,
            arrived_at: record.arrived_at.map(|at| at.to_string()),
            problem: record.problem.map(|problem| problem.message),
            bytes: record.bytes,
            space: progress.space,
            room,
            has_connection: view.has_connection,
            has_passphrase: view.has_passphrase,
            set_aside: record.set_aside,
        },
    }
}

pub fn status(progress: CloudProgress) -> CloudStatus {
    CloudStatus {
        state: state(progress.record.state),
        waiting: progress.waiting,
        arrived_at: progress.record.arrived_at.map(|at| at.to_string()),
        room: room(progress.room()),
        problem: progress.record.problem.map(|problem| problem.message),
    }
}

/// A device gets one line, and only if the copy is behind or another computer has taken over. What's
/// wrong is for the computer, where it can be changed.
pub fn status_for_device(progress: CloudProgress) -> Option<CloudStatus> {
    let is_behind =
        progress.record.state == CloudState::On && progress.waiting > 0 && progress.record.problem.is_some();
    let is_taken = progress.record.state == CloudState::Taken;
    (is_behind || is_taken).then(|| CloudStatus {
        problem: None,
        room: CloudRoom::Plenty,
        ..status(progress)
    })
}

fn counts(counts: &Counts) -> Vec<CloudCount> {
    let counts = counts.iter().map(|(kind, count)| (kind, *count));
    let words = in_words(counts, |sum, count| *sum += count);
    let words = words.into_iter().map(|(what, count)| CloudCount {
        what: what.into(),
        count,
    });
    words.collect()
}

pub fn unsent(items: Vec<Unsent>) -> DaemonMessage {
    let items = items.into_iter().map(|item| CloudUnsent {
        what: word(&item.kind).into(),
        label: item.label,
        is_deleted: item.is_deleted,
        count: item.count,
    });
    DaemonMessage::Unsent { items: items.collect() }
}

pub fn checked(comparison: &Comparison) -> DaemonMessage {
    let kinds = comparison.iter().map(|(kind, compared)| (kind, *compared));
    let add = |sum: &mut Compared, more: Compared| {
        sum.same += more.same;
        sum.different += more.different;
        sum.only_here += more.only_here;
        sum.only_there += more.only_there;
        sum.waiting += more.waiting;
    };
    let items = in_words(kinds, add).into_iter().map(|(what, compared)| CloudCompared {
        what: what.into(),
        same: compared.same,
        different: compared.different,
        only_here: compared.only_here,
        only_there: compared.only_there,
        waiting: compared.waiting,
    });
    DaemonMessage::CloudChecked { items: items.collect() }
}

pub fn found(found: Found) -> DaemonMessage {
    DaemonMessage::CloudFound {
        found: CloudFound {
            there: found.there.map(|there| CloudSummary {
                changed_at: there.changed_at.map(|at| at.to_string()),
                counts: there.counts.as_ref().map(counts),
                bytes: there.bytes,
            }),
            here: counts(&found.here),
            seen: found.seen.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use friday_domain::cloud::{CloudRecord, Problem, ProblemKind};

    use super::*;

    fn progress(state: CloudState, waiting: u64, problem: Option<&str>) -> CloudProgress {
        CloudProgress {
            record: CloudRecord {
                state,
                problem: problem.map(|message| Problem::new(ProblemKind::Refused, message)),
                bytes: Some(499_000_000),
                why: None,
                since: None,
                identity: None,
                is_whole: true,
                number: 1,
                arrived_at: None,
                looked_at: None,
                set_aside: None,
            },
            waiting,
            space: 500_000_000,
        }
    }

    #[test]
    fn a_phone_only_hears_that_the_copy_is_behind_or_taken_over() {
        let quiet = [
            progress(CloudState::Off, 0, None),
            progress(CloudState::On, 3, None),
            progress(CloudState::On, 0, Some("refused")),
            progress(CloudState::Asks, 0, None),
        ];
        assert!(quiet.into_iter().all(|progress| status_for_device(progress).is_none()));
        let behind = status_for_device(progress(CloudState::On, 3, Some("the sign-in was refused"))).unwrap();
        assert_eq!(
            (behind.waiting, behind.problem, behind.room),
            (3, None, CloudRoom::Plenty)
        );
        assert!(status_for_device(progress(CloudState::Taken, 0, None)).is_some());
    }
}
