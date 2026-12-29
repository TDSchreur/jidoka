//! Pauses and idle gaps of a run, derived from the pause markers and activity in the session logs it claims.

use crate::{
    run::Run,
    usage::{agent_logs::LogSession, session_attribution::FUTURE_SLACK_MS},
};
use serde::{Deserialize, Serialize};

/// What made a run stop working for a while.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PauseKind {
    UsageLimit,
    Compaction,
    AgentStopped,
}

impl PauseKind {
    pub(crate) const ALL: [Self; 3] = [Self::UsageLimit, Self::Compaction, Self::AgentStopped];

    /// The pause kind whose blocking reason this is: `None` for a reason the agent gave.
    pub(crate) fn from_reason(reason: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.reason() == reason)
    }

    /// The name `run find` and `run inspect` give this kind.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::UsageLimit => "usage_limit",
            Self::Compaction => "compaction",
            Self::AgentStopped => "agent_stopped",
        }
    }

    /// The blocking reason set while this pause lasts.
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::UsageLimit => "Usage limit reached",
            Self::Compaction => "Context compaction in progress",
            Self::AgentStopped => "Agent stopped; it may need you",
        }
    }
}

/// A marker in the agent's log that work stopped, and when the next activity followed it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Pause {
    pub(crate) kind: PauseKind,
    /// Milliseconds since the Unix epoch.
    pub(crate) at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) resumed_at: Option<u64>,
}

/// A stretch with no activity in the agent's log that no pause explains.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct IdleGap {
    pub(crate) from: u64,
    pub(crate) to: u64,
}

/// Activity further apart than this is an idle gap.
pub(crate) const IDLE_GAP_MS: u64 = 10 * 60 * 1000;
/// Most pauses and most idle gaps one run keeps (the cap applies to each list), so a long or made-up log
/// cannot grow the record. Pauses keep the newest, dropping the oldest; idle gaps keep the longest, in
/// time order.
const MAX_PAUSES: usize = 50;

/// The pauses and the idle gaps of `target` in the sessions it claims, inside its active time. A gap that a
/// pause explains is not also an idle gap, and the time the run was done before a Rework is neither.
///
/// A pause describes the run, not one session: the next activity in any claimed session ends it, because the
/// run is moving again. So a run continued in a new session after a usage limit does not stay blocked.
pub(crate) fn derive_pauses(
    target: &Run,
    sessions: &[LogSession],
    now: u64,
) -> (Vec<Pause>, Vec<IdleGap>) {
    let latest = now.saturating_add(FUTURE_SLACK_MS);
    let inside = |at: &u64| *at <= latest && target.active_at(*at);
    let claimed = sessions.iter().filter(|session| session.belongs_to(target));
    let mut markers: Vec<(PauseKind, u64)> = Vec::new();
    let mut activity: Vec<u64> = Vec::new();
    for session in claimed {
        markers.extend(session.pauses.iter().filter(|(_, at)| inside(at)));
        activity.extend(session.activity.iter().filter(|at| inside(at)));
    }
    markers.sort_by_key(|(_, at)| *at);
    activity.sort_unstable();
    activity.dedup();
    let mut pauses: Vec<Pause> = Vec::new();
    for (kind, at) in markers {
        // Activity after a stretch the run was done does not end a pause from before it.
        let resumed_at = activity
            .iter()
            .copied()
            .find(|ts| *ts > at)
            .filter(|ts| !target.done_between(at, *ts));
        // A repeat of a marker that nothing separates from the last one is the same pause; a done span between
        // them separates them too.
        if pauses.last().is_some_and(|last| {
            last.kind == kind && last.resumed_at == resumed_at && !target.done_between(last.at, at)
        }) {
            continue;
        }
        pauses.push(Pause {
            kind,
            at,
            resumed_at,
        });
    }
    let mut idle: Vec<IdleGap> = activity
        .windows(2)
        .filter(|pair| pair[1] - pair[0] > IDLE_GAP_MS && !target.done_between(pair[0], pair[1]))
        .map(|pair| IdleGap {
            from: pair[0],
            to: pair[1],
        })
        .filter(|gap| !pauses.iter().any(|p| (gap.from..=gap.to).contains(&p.at)))
        .collect();
    if idle.len() > MAX_PAUSES {
        // Keep the longest ones.
        idle.sort_by_key(|gap| std::cmp::Reverse(gap.to - gap.from));
        idle.truncate(MAX_PAUSES);
        idle.sort_by_key(|gap| gap.from);
    }
    pauses.drain(..pauses.len().saturating_sub(MAX_PAUSES));
    (pauses, idle)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: u64 = 60_000;
    /// 2026-11-05T10:00:00Z.
    const T0: u64 = 1_793_872_800_000;

    fn at(minutes: u64) -> u64 {
        T0 + minutes * MINUTE
    }

    #[test]
    fn a_pause_kind_has_the_same_name_in_json_and_text() {
        for kind in PauseKind::ALL {
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.name());
        }
    }

    #[test]
    fn the_time_a_run_was_done_before_a_rework_is_neither_a_pause_nor_an_idle_gap() {
        // Done from minute 30 until a Rework from done at minute 90.
        let run: Run = serde_json::from_value(serde_json::json!({
            "id": "1", "title": "t", "gates": [], "project": "/p", "stage": "build", "status": "running",
            "timeline": [
                {"at": at(0), "stage": "finish", "rework": null, "ticket": null},
                {"at": at(90), "stage": "build", "rework": 1, "ticket": null}
            ],
            "rework_history": [{"number": 1, "at": at(90), "from": "finish", "to": "build", "done_at": at(30),
                "findings": [{"id": "F1", "classification": "wording"}], "classification": "wording"}],
        }))
        .unwrap();
        let session = LogSession {
            id: "s".into(),
            has_subagent_logs: false,
            claims: std::collections::HashSet::from([run.id.clone()]),
            responses: Vec::new(),
            pauses: vec![
                (PauseKind::AgentStopped, at(29)),
                (PauseKind::UsageLimit, at(60)),
            ],
            activity: vec![at(1), at(28), at(60), at(91), at(92), at(110)],
            attention: Vec::new(),
            skills: Vec::new(),
        };

        let (pauses, idle) = derive_pauses(&run, &[session], at(120));

        // The stop before done is not resumed by work after the Rework, and nothing while done counts.
        let stopped = Pause {
            kind: PauseKind::AgentStopped,
            at: at(29),
            resumed_at: None,
        };
        assert_eq!(pauses, [stopped]);
        // 28 to 91 spans the done time, so only the gaps on either side of it are idle.
        let gap = |from, to| IdleGap {
            from: at(from),
            to: at(to),
        };
        assert_eq!(idle, [gap(1, 28), gap(92, 110)]);
    }

    #[test]
    fn a_pause_after_a_rework_from_done_is_kept_beside_an_unresumed_one_before_it() {
        // Done from minute 30 until a Rework from done at minute 90.
        let run: Run = serde_json::from_value(serde_json::json!({
            "id": "1", "title": "t", "gates": [], "project": "/p", "stage": "build", "status": "running",
            "timeline": [
                {"at": at(0), "stage": "finish", "rework": null, "ticket": null},
                {"at": at(90), "stage": "build", "rework": 1, "ticket": null}
            ],
            "rework_history": [{"number": 1, "at": at(90), "from": "finish", "to": "build", "done_at": at(30),
                "findings": [{"id": "F1", "classification": "wording"}], "classification": "wording"}],
        }))
        .unwrap();
        let session = LogSession {
            id: "s".into(),
            has_subagent_logs: false,
            claims: std::collections::HashSet::from([run.id.clone()]),
            responses: Vec::new(),
            pauses: vec![
                (PauseKind::UsageLimit, at(29)),
                (PauseKind::UsageLimit, at(100)),
            ],
            activity: vec![at(28), at(91), at(92)],
            attention: Vec::new(),
            skills: Vec::new(),
        };

        let (pauses, _) = derive_pauses(&run, &[session], at(120));

        // Neither is resumed, but the done time separates them, so the current usage limit is not hidden.
        let limit = |minute| Pause {
            kind: PauseKind::UsageLimit,
            at: at(minute),
            resumed_at: None,
        };
        assert_eq!(pauses, [limit(29), limit(100)]);
    }

    /// The pauses of a run with two sessions: one hits a usage limit at minute 10, the other is active at
    /// `other_activity`.
    fn pauses_with_another_session_active_at(other_activity: u64) -> Vec<Pause> {
        let run: Run = serde_json::from_value(serde_json::json!({
            "id": "1", "title": "t", "gates": [], "project": "/p", "stage": "build", "status": "running",
            "timeline": [{"at": at(0), "stage": "build", "rework": null, "ticket": null}],
        }))
        .unwrap();
        let session = |id: &str, pauses, activity| LogSession {
            id: id.into(),
            has_subagent_logs: false,
            claims: std::collections::HashSet::from([run.id.clone()]),
            responses: Vec::new(),
            pauses,
            activity,
            attention: Vec::new(),
            skills: Vec::new(),
        };
        let limited = session(
            "limited",
            vec![(PauseKind::UsageLimit, at(10))],
            vec![at(9)],
        );
        let other = session("other", Vec::new(), vec![other_activity]);
        derive_pauses(&run, &[limited, other], at(20)).0
    }

    #[test]
    fn later_activity_in_another_session_of_the_run_ends_a_pause() {
        let resumed = Pause {
            kind: PauseKind::UsageLimit,
            at: at(10),
            resumed_at: Some(at(12)),
        };
        assert_eq!(pauses_with_another_session_active_at(at(12)), [resumed]);
    }

    #[test]
    fn earlier_activity_in_another_session_of_the_run_does_not_end_a_pause() {
        let unresumed = Pause {
            kind: PauseKind::UsageLimit,
            at: at(10),
            resumed_at: None,
        };
        assert_eq!(pauses_with_another_session_active_at(at(8)), [unresumed]);
    }
}
